//! Mantiene el índice al día.
//!
//! Un hilo coordinador recorre las carpetas y atiende los cambios del disco.
//! Lo que encuentra lo deja apuntado como pendiente en el propio índice, y de
//! ahí lo recogen los hilos lectores y los de OCR.

mod mounts;
mod pace;
mod rules;
mod scan;
mod watch;
mod work;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use anyhow::Result;

use crate::config::Config;
use crate::extract::pdf::Helper;
use crate::ocr::{Availability, OcrEngine};
use crate::store::{Counts, Key, State, Store};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub counts: Counts,
    pub scanning: bool,
    /// Archivo que se está leyendo.
    pub current: Option<String>,
    pub ocr: Availability,
    pub ocr_enabled: bool,
    pub ocr_paused: bool,
    /// El OCR espera a que los demás programas dejen de usar tanto el equipo.
    pub ocr_waiting: bool,
    /// El sistema no deja vigilar más carpetas (límite de inotify).
    pub watch_limited: bool,
    /// Carpetas configuradas que ahora mismo no existen.
    pub missing: Vec<PathBuf>,
    /// Lo que no se deja leer, dentro de las que sí existen.
    pub unreadable: Vec<PathBuf>,
}

#[derive(Default)]
struct Live {
    scanning: bool,
    current: Option<String>,
    ocr: Availability,
    ocr_waiting: bool,
    watch_limited: bool,
    missing: Vec<PathBuf>,
    unreadable: Vec<PathBuf>,
}

pub(crate) enum Task {
    /// Recorrerlo todo con la configuración vigente.
    Scan,
    Changes(Vec<notify_debouncer_full::DebouncedEvent>),
}

pub(crate) struct Shared {
    pub store: Store,
    pub helper: Helper,
    pub engine: Arc<dyn OcrEngine>,
    config: RwLock<Arc<Config>>,
    live: Mutex<Live>,
    on_change: Box<dyn Fn() + Send + Sync>,
    /// Sube con cada configuración nueva: el recorrido en curso se abandona.
    epoch: AtomicU64,
    stop: AtomicBool,
    paused: AtomicBool,
    probe: AtomicBool,
    probing: Mutex<()>,
    busy: Mutex<Vec<Key>>,
    pace: pace::Pace,
    wake: (Mutex<u64>, Condvar),
}

impl Shared {
    pub fn config(&self) -> Arc<Config> {
        self.config.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn changed(&self) {
        (self.on_change)();
    }

    /// Avisa a los hilos dormidos de que hay algo que mirar.
    pub fn wake_workers(&self) {
        *lock(&self.wake.0) += 1;
        self.wake.1.notify_all();
    }

    fn wake_count(&self) -> u64 {
        *lock(&self.wake.0)
    }

    /// Duerme hasta que el contador se mueva respecto a `seen`.
    fn sleep_until_woken(&self, seen: u64) {
        let guard = lock(&self.wake.0);
        let _guard = self
            .wake
            .1
            .wait_timeout_while(guard, Duration::from_secs(300), |now| {
                *now == seen && !self.stopping()
            })
            .unwrap_or_else(|p| p.into_inner());
    }

    /// Descansa sin nada entre manos; solo lo interrumpe el cierre.
    fn rest(&self, time: Duration) {
        self.pace.watch(time, |time| {
            let guard = lock(&self.wake.0);
            let _guard = self
                .wake
                .1
                .wait_timeout_while(guard, time, |_| !self.stopping())
                .unwrap_or_else(|p| p.into_inner());
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// Punto de entrada: arranca los hilos y los para al soltarlo.
pub struct Engine {
    shared: Arc<Shared>,
    tasks: Sender<Task>,
}

impl Engine {
    /// `on_change` se llama desde cualquier hilo y a menudo: conviene
    /// limitarse a mandar un aviso.
    pub fn start(
        store: Store,
        config: Config,
        helper: Helper,
        engine: Arc<dyn OcrEngine>,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Result<Engine> {
        store.quarantine_crashers()?;
        let ocr_workers = config.ocr_workers.clamp(1, 4);
        // Quien pide más de un lector de imágenes prefiere acabar antes.
        let gentle = ocr_workers == 1 && !cfg!(test);
        let shared = Arc::new(Shared {
            store,
            helper,
            engine,
            config: RwLock::new(Arc::new(config)),
            live: Mutex::default(),
            on_change: Box::new(on_change),
            epoch: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            probe: AtomicBool::new(true),
            probing: Mutex::new(()),
            busy: Mutex::default(),
            pace: pace::Pace::new(gentle),
            wake: Default::default(),
        });

        let (tasks, inbox) = mpsc::channel();
        let feedback = tasks.clone();
        spawn("lupa-indice", {
            let shared = shared.clone();
            move || {
                lower_priority();
                scan::Coordinator::new(shared, feedback).run(inbox)
            }
        })?;

        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        // Pocos y con poca prioridad: indexar no corre prisa y no debe notarse
        // en lo que se esté haciendo con el equipo.
        let text_workers = if gentle { 1 } else { (cores / 4).clamp(1, 2) };
        for _ in 0..text_workers {
            let shared = shared.clone();
            spawn("lupa-texto", move || {
                lower_priority();
                work::run(&shared, State::PendingText);
            })?;
        }
        for _ in 0..ocr_workers {
            let shared = shared.clone();
            spawn("lupa-ocr", move || {
                lower_priority();
                work::run(&shared, State::PendingOcr);
            })?;
        }

        tasks.send(Task::Scan)?;
        Ok(Engine { shared, tasks })
    }

    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    pub fn status(&self) -> Status {
        let counts = self.shared.store.counts().unwrap_or_default();
        let config = self.shared.config();
        let live = self.shared.live();
        Status {
            counts,
            scanning: live.scanning,
            current: live.current.clone(),
            ocr: live.ocr.clone(),
            ocr_enabled: config.ocr,
            ocr_paused: self.shared.paused.load(Ordering::Relaxed),
            ocr_waiting: live.ocr_waiting,
            watch_limited: live.watch_limited,
            missing: live.missing.clone(),
            unreadable: live.unreadable.clone(),
        }
    }

    pub fn set_config(&self, config: Config) {
        let enable = config.ocr && !self.shared.config().ocr;
        let config = Arc::new(config);
        let rescan = {
            let old = self.shared.config();
            // El idioma o los colores no cambian nada del índice.
            old.folders != config.folders
                || old.excluded_dirs != config.excluded_dirs
                || old.excluded_extensions != config.excluded_extensions
                || old.include_hidden != config.include_hidden
                || old.respect_gitignore != config.respect_gitignore
        };
        *self.shared.config.write().unwrap_or_else(|p| p.into_inner()) = config;
        if enable {
            self.detect_ocr();
        }
        if rescan {
            self.rescan();
        }
        self.shared.wake_workers();
        self.shared.changed();
    }

    pub fn detect_ocr(&self) {
        self.shared.probe.store(true, Ordering::Release);
        self.shared.wake_workers();
    }

    pub fn rescan(&self) {
        self.shared.epoch.fetch_add(1, Ordering::Relaxed);
        let _ = self.tasks.send(Task::Scan);
    }

    /// Reintenta lo que falló y vuelve a recorrer las carpetas.
    pub fn refresh(&self) {
        self.detect_ocr();
        if let Err(err) = self.shared.store.retry_failed() {
            tracing::warn!("no se pudo reintentar lo fallido: {err:#}");
        }
        self.shared.wake_workers();
        self.rescan();
    }

    /// Tira el índice y lo rehace desde cero.
    pub fn rebuild(&self) -> Result<()> {
        self.shared.store.clear()?;
        self.rescan();
        self.shared.changed();
        Ok(())
    }

    pub fn set_ocr_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
        self.shared.wake_workers();
        self.shared.changed();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.wake_workers();
        // No se espera a los hilos: un PDF puede tardar y al salir no hay por
        // qué hacer esperar a nadie. Lo que quede a medias vuelve a la cola.
        let busy = lock(&self.shared.busy).clone();
        let _ = self.shared.store.release(&busy);
        self.shared.store.optimize();
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        // Documentos muy anidados consumen mucha pila.
        .stack_size(16 * 1024 * 1024)
        .spawn(body)
        .map(drop)
}

#[cfg(target_os = "linux")]
fn lower_priority() {
    // SAFETY: sin punteros. En Linux solo afecta al hilo que la llama.
    unsafe {
        libc::nice(15);
    }
}

#[cfg(windows)]
fn lower_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
    };
    // SAFETY: el identificador del propio hilo siempre es válido.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn lower_priority() {}

#[cfg(test)]
mod tests;
