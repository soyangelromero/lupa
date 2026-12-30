//! Coordinador: recorre carpetas y traduce los avisos del disco en cambios del
//! índice.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use ignore::WalkBuilder;
use notify::EventKind;
use notify::event::{ModifyKind, RenameMode};

use super::rules::{Rules, scope};
use super::watch::Watch;
use super::{Shared, Task, lock, mounts};
use crate::config::Config;
use crate::kind::{Reader, classify};
use crate::paths;
use crate::store::{Key, Known, NewFile, State};

/// Archivos por transacción: de uno en uno sería lentísimo, y todos a la vez
/// no enseñaría nada hasta el final.
const BATCH: usize = 300;

pub(super) struct Coordinator {
    shared: Arc<Shared>,
    tasks: Sender<Task>,
    watch: Option<Watch>,
    /// Lo que no se pudo mirar en el último intento. Lo que hubiera ahí dentro
    /// se conserva.
    unreadable: Vec<PathBuf>,
}

/// Lo que comparten un recorrido o una tanda de avisos.
struct Pass {
    config: Arc<Config>,
    roots: Vec<PathBuf>,
    rules: HashMap<PathBuf, Arc<Mutex<Rules>>>,
    /// Carpetas ya repasadas porque cambiaron sus reglas.
    reconciled: HashSet<PathBuf>,
}

impl Pass {
    fn new(config: Arc<Config>) -> Pass {
        let roots = config.roots();
        Pass { config, roots, rules: HashMap::new(), reconciled: HashSet::new() }
    }

    fn root_of(&self, path: &Path) -> Option<PathBuf> {
        self.roots.iter().find(|root| path.starts_with(root)).cloned()
    }

    fn rules(&mut self, root: &Path) -> Arc<Mutex<Rules>> {
        self.rules
            .entry(root.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(Rules::new(self.config.clone(), root))))
            .clone()
    }

    fn skips(&mut self, root: &Path, path: &Path, is_dir: bool) -> bool {
        lock(&self.rules(root)).skips(path, is_dir)
    }
}

/// Qué cuenta un aviso sobre la ruta que trae.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Hint {
    /// Apareció, desapareció o cambió de nombre: si es una carpeta, hay que
    /// recorrerla.
    moved: bool,
    /// Se escribió en él, aunque el tamaño y la fecha digan lo contrario.
    written: bool,
}

impl Hint {
    fn of(kind: &EventKind) -> Hint {
        Hint {
            // En Windows, tocar un archivo también «modifica» su carpeta.
            // Recorrerla entera cada vez sería absurdo.
            moved: !matches!(
                kind,
                EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_))
            ),
            // El `Any` de Windows no distingue escribir de cambiar un permiso.
            written: matches!(
                kind,
                EventKind::Create(_)
                    | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Name(RenameMode::To))
            ),
        }
    }
}

impl Coordinator {
    pub fn new(shared: Arc<Shared>, tasks: Sender<Task>) -> Self {
        Self { shared, tasks, watch: None, unreadable: Vec::new() }
    }

    pub fn run(mut self, inbox: Receiver<Task>) {
        while let Ok(task) = inbox.recv() {
            if self.shared.stopping() {
                return;
            }
            let result = match task {
                Task::Scan => self.scan_all(),
                Task::Changes(events) => self.apply(events),
            };
            if let Err(err) = result {
                tracing::warn!("indexando: {err:#}");
            }
            self.shared.live().unreadable.clone_from(&self.unreadable);
            self.shared.wake_workers();
            self.shared.changed();
        }
    }

    fn scan_all(&mut self) -> Result<()> {
        let mut pass = Pass::new(self.shared.config());
        let roots = pass.roots.clone();
        self.shared.live().scanning = true;
        self.shared.changed();

        // Se empieza a vigilar antes de recorrer: lo que cambie mientras tanto
        // llegará como aviso.
        self.watch = Watch::new(self.tasks.clone())
            .inspect_err(|err| tracing::warn!("sin vigilancia de cambios: {err:#}"))
            .ok();
        self.unreadable.clear();

        let mut result = self.shared.store.retain_roots(&roots).map(drop);
        let mut missing = Vec::new();
        for root in &roots {
            if !root.is_dir() || is_unmounted(root) {
                // Puede ser un disco sin conectar: lo indexado se conserva.
                missing.push(root.clone());
                continue;
            }
            result = result.and(self.scan(&mut pass, root, root));
        }

        let mut live = self.shared.live();
        live.scanning = false;
        live.missing = missing;
        live.watch_limited = self.watch.as_ref().is_some_and(|w| w.limited);
        result
    }

    /// Pone al día `folder`, que está dentro de la raíz `root`.
    fn scan(&mut self, pass: &mut Pass, root: &Path, folder: &Path) -> Result<()> {
        let epoch = self.shared.epoch.load(Ordering::Relaxed);
        let mut known = self.shared.store.known_under(folder)?;
        let mut batch = Vec::with_capacity(BATCH);
        let mut times: Vec<(Key, i64)> = Vec::new();
        let mut blocked: Vec<PathBuf> = Vec::new();
        self.unreadable.retain(|path| !path.starts_with(folder));

        for entry in walker(pass.rules(root), folder) {
            if self.shared.stopping() || self.shared.epoch.load(Ordering::Relaxed) != epoch {
                return Ok(());
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::debug!("recorriendo {}: {err}", folder.display());
                    if !err.io_error().is_some_and(is_gone) {
                        blocked.push(failed_path(&err).unwrap_or(folder).to_owned());
                    }
                    continue;
                }
            };
            let Some(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if let Some(watch) = &mut self.watch {
                    watch.add(entry.path(), entry.path() == root);
                    // Lo que hay dentro de `.git` no se recorre, pero ahí
                    // también se guardan reglas.
                    let info = entry.path().join(".git/info");
                    if pass.config.respect_gitignore && info.is_dir() {
                        watch.add(&info, false);
                    }
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(err) => {
                    if !err.io_error().is_some_and(is_gone) {
                        blocked.push(entry.into_path());
                    }
                    continue;
                }
            };
            let Some(file) = describe(&pass.config, root, entry.path(), &meta) else { continue };
            if let Some(old) = known.remove(&file.path)
                && is_same(&old, &file)
            {
                if old.nanos.is_none() {
                    times.push((old.key, file.nanos));
                }
                continue;
            }
            batch.push(file);
            if batch.len() == BATCH {
                self.save(&mut batch)?;
            }
        }
        self.save(&mut batch)?;
        if !times.is_empty() {
            self.shared.store.complete_times(&times)?;
        }

        // Si la raíz se ha ido a mitad, lo que falte no es que se haya borrado.
        if known.is_empty() || !root.is_dir() {
            self.unreadable.extend(blocked);
            return Ok(());
        }
        // Lo que quede en `known` ya no está en el disco, salvo lo que no se ha
        // podido mirar.
        let mut kept = mounts::unmounted();
        kept.extend(blocked.iter().cloned());
        self.unreadable.extend(blocked);
        let gone: Vec<Key> = known
            .into_iter()
            .filter(|(path, _)| {
                let path = paths::from_text(path);
                !kept.iter().any(|kept| path.starts_with(kept))
            })
            .map(|(_, known)| known.key)
            .collect();
        self.shared.store.delete(&gone)
    }

    fn save(&self, batch: &mut Vec<NewFile>) -> Result<()> {
        if !batch.is_empty() {
            self.shared.store.upsert(batch)?;
            batch.clear();
            self.shared.wake_workers();
            self.shared.changed();
        }
        Ok(())
    }

    fn apply(&mut self, events: Vec<notify_debouncer_full::DebouncedEvent>) -> Result<()> {
        let mut pass = Pass::new(self.shared.config());
        let mut seen: HashSet<(PathBuf, Hint)> = HashSet::new();
        for event in events {
            if self.shared.stopping() {
                return Ok(());
            }
            if event.need_rescan() {
                // Hubo más cambios de los que caben en la cola del sistema y
                // alguno se ha perdido.
                let _ = self.tasks.send(Task::Scan);
            }
            if let (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to]) =
                (&event.kind, &event.paths[..])
            {
                self.rename(&mut pass, from, to)?;
                continue;
            }
            if matches!(event.kind, EventKind::Access(_)) {
                continue;
            }
            let hint = Hint::of(&event.kind);
            for path in &event.paths {
                if seen.insert((path.clone(), hint)) {
                    self.refresh(&mut pass, path, hint)?;
                }
            }
        }
        Ok(())
    }

    fn refresh(&mut self, pass: &mut Pass, path: &Path, hint: Hint) -> Result<()> {
        let Some(root) = pass.root_of(path) else { return Ok(()) };
        if pass.config.respect_gitignore
            && let Some(folder) = scope(path)
            // `.git` cambia sin parar; solo importa si aparece o desaparece.
            && (hint.moved || !path.ends_with(".git"))
        {
            self.reconcile(pass, &root, folder)?;
        }
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(err) if is_gone(&err) => {
                // Si lo que falta es la raíz, será un disco desconectado.
                if path != root {
                    if let Some(watch) = &mut self.watch {
                        watch.remove(path);
                    }
                    self.shared.store.delete_path(path)?;
                }
                return Ok(());
            }
            Err(err) => {
                tracing::debug!("{}: {err}", path.display());
                if !self.unreadable.iter().any(|u| u == path) {
                    self.unreadable.push(path.to_owned());
                }
                return Ok(());
            }
        };
        if pass.skips(&root, path, meta.is_dir()) {
            return Ok(());
        }
        if meta.is_dir() {
            // Un cambio de permisos puede haber abierto lo que estaba cerrado.
            let reopened = self.unreadable.iter().any(|u| u.starts_with(path));
            return if hint.moved || reopened { self.scan(pass, &root, path) } else { Ok(()) };
        }
        if meta.is_file()
            && let Some(file) = describe(&pass.config, &root, path, &meta)
        {
            let known = self.shared.store.known(&file.path)?;
            let fresh = known.is_some_and(|k| is_same(&k, &file) && (!hint.written || k.untouched));
            if !fresh {
                self.save(&mut vec![file])?;
            }
        }
        Ok(())
    }

    /// Han cambiado las reglas de `folder`: puede sobrar algo de lo indexado o
    /// faltar algo que antes se saltaba.
    fn reconcile(&mut self, pass: &mut Pass, root: &Path, folder: &Path) -> Result<()> {
        if !folder.starts_with(root)
            || !folder.is_dir()
            || pass.skips(root, folder, true)
            || !pass.reconciled.insert(folder.to_owned())
        {
            return Ok(());
        }
        self.scan(pass, root, folder)
    }

    /// Cambios de nombre y traslados: se conserva el texto ya leído.
    fn rename(&mut self, pass: &mut Pass, from: &Path, to: &Path) -> Result<()> {
        let mut known = false;
        if let Some(root) = pass.root_of(to)
            && let Ok(meta) = std::fs::symlink_metadata(to)
            && !pass.skips(&root, to, meta.is_dir())
        {
            let moved: Vec<(PathBuf, PathBuf)> = if meta.is_dir() {
                self.shared
                    .store
                    .known_under(from)?
                    .into_keys()
                    .filter_map(|old| {
                        let old = paths::from_text(&old);
                        let new = to.join(old.strip_prefix(from).ok()?);
                        Some((old, new))
                    })
                    .collect()
            } else {
                vec![(from.to_owned(), to.to_owned())]
            };
            for (old, new) in moved {
                // Con otra extensión hay que leerlo de otra manera.
                if old.extension() == new.extension()
                    && let Ok(meta) = std::fs::symlink_metadata(&new)
                    && let Some(file) = describe(&pass.config, &root, &new, &meta)
                {
                    known |= self.shared.store.rename(&old, &file)?;
                }
            }
        }
        // Si lo que ha llegado no se conocía, sustituye a lo que hubiera ahí.
        self.refresh(pass, from, Hint { moved: true, written: false })?;
        self.refresh(pass, to, Hint { moved: true, written: !known })
    }
}

/// Que algo no esté es distinto de que no se deje mirar.
fn is_gone(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn failed_path(err: &ignore::Error) -> Option<&Path> {
    match err {
        ignore::Error::WithPath { path, .. } => Some(path),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
            failed_path(err)
        }
        _ => None,
    }
}

fn is_unmounted(root: &Path) -> bool {
    mounts::unmounted().iter().any(|point| point == root)
        && std::fs::read_dir(root).is_ok_and(|mut entries| entries.next().is_none())
}

fn is_same(known: &Known, file: &NewFile) -> bool {
    known.size == file.size
        && known.mtime == file.mtime
        && known.nanos.is_none_or(|nanos| nanos == file.nanos)
}

/// Ficha de un archivo, o `None` si está excluido.
fn describe(config: &Config, root: &Path, path: &Path, meta: &Metadata) -> Option<NewFile> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if config.is_excluded_file(&name, &ext) {
        return None;
    }
    let (kind, reader) = classify(&ext);
    let dir = path.parent()?;
    let base = root.parent().unwrap_or(root);
    let mtime =
        meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    Some(NewFile {
        path: paths::to_text(path),
        place: dir.strip_prefix(base).unwrap_or(dir).to_string_lossy().into_owned(),
        dir: dir.to_string_lossy().into_owned(),
        name,
        ext,
        kind,
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        mtime: mtime.as_secs() as i64,
        nanos: mtime.subsec_nanos().into(),
        state: match reader {
            Reader::None => State::NameOnly,
            Reader::Ocr => State::PendingOcr,
            _ => State::PendingText,
        },
    })
}

fn walker(rules: Arc<Mutex<Rules>>, folder: &Path) -> ignore::Walk {
    // Del recorrido solo se usa el paseo: lo que se salta lo deciden las mismas
    // reglas que siguen los avisos.
    WalkBuilder::new(folder)
        .standard_filters(false)
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            entry.depth() == 0 || !lock(&rules).skips(entry.path(), is_dir)
        })
        .build()
}
