//! La ventana. Al cerrarla termina también el proceso, salvo que se haya pedido
//! seguir en segundo plano; entonces se destruye y se crea otra al llamarla, así
//! que en reposo no gasta casi nada.

mod clip;
mod preview;
mod results;
mod settings;
mod style;
mod typing;
mod welcome;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{column, container, image, operation, row, scrollable, text_input};
use iced::{Element, Font, Length, Size, Subscription, Task, theme, window};
use lupa_core::config::{Appearance, Config, Language};
use lupa_core::extract::pdf;
use lupa_core::kind::{Reader, classify};
use lupa_core::preview::Preview;
use lupa_core::search::{Hit, Results};
use lupa_core::{Engine, Kind, Query, Status, Store, ocr, paths, search};

use crate::i18n::{Lang, Strings};
use crate::ipc::{self, Command};
use crate::platform;
use crate::theme::{Palette, omarchy_dir};

const WINDOW: Size = Size::new(1060.0, 680.0);
/// Lo que se deja libre en una pantalla pequeña: barras del escritorio y un
/// poco de aire.
const MARGIN: Size = Size::new(16.0, 48.0);
const SMALLEST: Size = Size::new(480.0, 320.0);
/// En Linux se abre con tamaño fijo y se suelta en cuanto está en pantalla: así
/// los gestores de ventanas en mosaico la dejan flotar en el centro sin que haya
/// que configurar nada, y después se puede agrandar o encoger.
const BORN_RESIZABLE: bool = cfg!(windows);
const MAX_RESULTS: usize = 100;

const UI_FONT: Font = Font::with_name("Inter");
const SEMIBOLD: Font = Font { weight: iced::font::Weight::Semibold, ..UI_FONT };
const MEDIUM: Font = Font { weight: iced::font::Weight::Medium, ..UI_FONT };

fn mono() -> Font {
    Font::with_name(platform::monospace_font())
}

/// Avisos que llegan de otros hilos.
#[derive(Debug, Clone)]
enum External {
    Command(Command),
    IndexChanged,
    ThemeChanged,
}

struct Mailbox {
    sender: UnboundedSender<External>,
    receiver: Mutex<Option<UnboundedReceiver<External>>>,
}

static MAILBOX: OnceLock<Mailbox> = OnceLock::new();
/// Hay un aviso de cambios sin atender; mientras tanto no se mandan más.
static INDEX_NOTICE: AtomicBool = AtomicBool::new(false);

fn post(event: External) {
    if let Some(mailbox) = MAILBOX.get() {
        let _ = mailbox.sender.unbounded_send(event);
    }
}

/// Hay que tener el puesto de instancia única: aquí se escribe en el índice.
pub fn run(visible: bool, text: Option<String>) -> Result<()> {
    let (sender, receiver) = unbounded();
    let _ = MAILBOX.set(Mailbox { sender, receiver: Mutex::new(Some(receiver)) });
    ipc::listen(|command| post(External::Command(command)))?;

    let mut config = Config::load(&paths::config_file());
    // Quien arranca con la sesión no puede cerrarse con la ventana.
    config.keep_running |= platform::autostart();
    let stay = config.keep_running || !visible;
    let lang = Lang::resolve(config.language);
    // Sin índice la ventana se abre igual: es donde se puede contar qué pasa.
    let mut first_time = false;
    let engine = Store::open(&paths::index_file()).and_then(|store| {
        first_time = !Config::exists(&paths::config_file()) && store.counts()?.files == 0;
        if first_time {
            // Primero se pregunta: hasta entonces, ni mirar.
            config.folders.clear();
        }
        Engine::start(
            store,
            config.clone(),
            std::env::current_exe().ok(),
            ocr::system_engine(),
            || {
                if !INDEX_NOTICE.swap(true, Ordering::Relaxed) {
                    post(External::IndexChanged);
                }
            },
        )
    });
    if let Err(err) = &engine {
        tracing::error!("índice: {err:#}");
    }
    // En Linux solo pone el icono de la bandeja, y sin segundo plano sobra.
    let resident = stay || platform::OWNS_SHORTCUT;
    let shortcut_works = !resident || become_resident(&config, lang);
    let _theme_watch = watch_theme();

    let boot = Mutex::new(Some((engine, config, text)));
    iced::daemon(
        move || {
            let (engine, config, text) = boot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
                .expect("la interfaz arranca una sola vez");
            let mut app = App::new(engine, config, shortcut_works, text);
            app.stay = stay;
            app.resident = resident;
            if first_time {
                app.screen = Screen::Welcome;
                app.choices = welcome::choices();
            }
            let mode = iced::system::theme().map(Message::SystemMode);
            let window = if visible { app.show(None) } else { Task::none() };
            (app, Task::batch([mode, window]))
        },
        App::update,
        App::view,
    )
    .title("Lupa")
    .theme(|app: &App, _| app.palette.to_iced())
    .subscription(App::subscription)
    .font(include_bytes!("../../assets/fonts/Inter-Regular.ttf").as_slice())
    .font(include_bytes!("../../assets/fonts/Inter-Medium.ttf").as_slice())
    .font(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf").as_slice())
    .default_font(UI_FONT)
    .run()?;
    Ok(())
}

/// Pone el icono de la bandeja y el atajo. Devuelve si el atajo funciona.
fn become_resident(config: &Config, lang: Lang) -> bool {
    platform::start(
        Arc::new(|command| post(External::Command(command))),
        lang.strings().into(),
        &config.shortcut,
    )
}

/// Omarchy cambia el tema sustituyendo archivos dentro de esta carpeta.
fn watch_theme() -> Option<notify::RecommendedWatcher> {
    use notify::Watcher;
    let mut watcher = notify::recommended_watcher(|event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !matches!(e.kind, notify::EventKind::Access(_))) {
            post(External::ThemeChanged);
        }
    })
    .ok()?;
    watcher.watch(&omarchy_dir()?, notify::RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// Solo la primera vez, para elegir las carpetas.
    Welcome,
    Search,
    Settings,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Documents,
    Sheets,
    Slides,
    Images,
    Code,
    Other,
}

impl Filter {
    const ALL: [Filter; 7] = [
        Filter::All,
        Filter::Documents,
        Filter::Sheets,
        Filter::Slides,
        Filter::Images,
        Filter::Code,
        Filter::Other,
    ];

    fn kinds(self) -> &'static [Kind] {
        match self {
            Filter::All => &[],
            Filter::Documents => &[Kind::Document],
            Filter::Sheets => &[Kind::Sheet],
            Filter::Slides => &[Kind::Slides],
            Filter::Images => &[Kind::Image],
            Filter::Code => &[Kind::Code],
            Filter::Other => &[Kind::Media, Kind::Archive, Kind::Other],
        }
    }

    fn label(self, s: &Strings) -> &'static str {
        match self {
            Filter::All => s.all,
            Filter::Documents => s.documents,
            Filter::Sheets => s.sheets,
            Filter::Slides => s.slides,
            Filter::Images => s.images,
            Filter::Code => s.code,
            Filter::Other => s.other,
        }
    }

    fn step(self, by: isize) -> Filter {
        let at = Self::ALL.iter().position(|f| *f == self).unwrap_or(0) as isize;
        Self::ALL[(at + by).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// Vista previa ya cargada de un resultado.
#[derive(Debug, Clone)]
struct Loaded {
    text: Preview,
    picture: Option<image::Handle>,
    exists: bool,
}

/// Cómo se reparte la ventana según lo que mida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Resultados a la izquierda y vista previa a la derecha.
    Wide,
    /// Una encima de otra.
    Tall,
    /// Solo los resultados: con el teclado se hace todo lo demás.
    Small,
}

impl Shape {
    fn of(size: Size) -> Shape {
        match size {
            Size { width: 760.0.., .. } => Shape::Wide,
            Size { height: 600.0.., .. } => Shape::Tall,
            _ => Shape::Small,
        }
    }
}

struct App {
    engine: Option<Engine>,
    /// Por qué no hay motor, si no lo hay.
    problem: Option<anyhow::Error>,
    config: Config,
    lang: Lang,
    palette: Palette,
    system_mode: theme::Mode,

    window: Option<window::Id>,
    size: Size,
    /// La medida con la que se abre.
    asked: Size,
    screen: Screen,
    input: String,
    filter: Filter,

    results: Results,
    searched: bool,
    /// Numera las búsquedas: una respuesta atrasada no pisa a la última.
    search_seq: u64,
    /// Cómo estaba el índice al lanzar la última búsqueda.
    searched_revision: u64,
    selected: usize,
    scroll: f32,
    list_height: f32,

    preview: Option<(i64, Loaded)>,
    preview_seq: u64,

    status: Status,
    notice: Option<(&'static str, u64)>,
    notice_seq: u64,
    picking_folder: bool,
    /// Lo que se ofrece en la bienvenida.
    choices: Vec<welcome::Choice>,
    /// Cerrar la ventana no cierra Lupa.
    stay: bool,
    /// Ya tiene icono en la bandeja y, donde toca, atajo.
    resident: bool,
    /// Archivos que se están abriendo: hasta que acaben no se puede salir.
    launching: usize,

    excluded_input: String,
    shortcut_input: String,
    /// Lo escrito en los ajustes vale.
    shortcut_ok: bool,
    /// Hay un atajo registrado, sea o no el escrito.
    shortcut_works: bool,
    autostart: bool,
}

#[derive(Debug, Clone)]
enum Message {
    External(External),
    IndexSettled,
    SystemMode(theme::Mode),

    Opened(window::Id),
    Closed(window::Id),
    Resized(window::Id, Size),
    /// Preguntar cuánto mide la pantalla; el número, los intentos que quedan.
    Fit(window::Id, u8),
    Monitor(window::Id, u8, Option<Size>),
    ReleaseMemory,
    Launched,
    Unfocused(window::Id),
    Key(Action),
    Drag,
    DragEdge(window::Direction),

    Input(String),
    SetFilter(Filter),
    Found(u64, Arc<Results>),
    Scrolled(scrollable::Viewport),
    Select(usize),
    LoadPreview(u64),
    PreviewReady(u64, i64, Box<Loaded>),

    Open,
    Reveal,
    CopyPath,
    CopyText,
    CopyCommand,
    ClearNotice(u64),

    Go(Screen),
    ToggleOcrPause,
    AddFolder,
    FolderPicked(Option<PathBuf>),
    RemoveFolder(PathBuf),
    Choose(usize, bool),
    Begin,
    SetOcr(bool),
    DetectOcr,
    SetHidden(bool),
    SetGitignore(bool),
    ExcludedInput(String),
    SaveExcluded,
    SetLanguage(Language),
    SetAppearance(Appearance),
    SetAutostart(bool),
    SetHideOnBlur(bool),
    SetKeepRunning(bool),
    ShortcutInput(String),
    SaveShortcut,
    Refresh,
    Rebuild,
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Move(isize),
    First,
    Last,
    Open,
    Reveal,
    CopyPath,
    Filter(isize),
    Back,
    Settings,
    Help,
    Close,
    Quit,
}

fn search_id() -> iced::widget::Id {
    iced::widget::Id::new("busqueda")
}

fn list_id() -> iced::widget::Id {
    iced::widget::Id::new("resultados")
}

fn preview_id() -> iced::widget::Id {
    iced::widget::Id::new("vista")
}

/// Los ajustes o la ayuda.
fn page_id() -> iced::widget::Id {
    iced::widget::Id::new("pagina")
}

impl App {
    fn new(
        engine: Result<Engine>,
        config: Config,
        shortcut_works: bool,
        text: Option<String>,
    ) -> App {
        let (engine, problem) = match engine {
            Ok(engine) => (Some(engine), None),
            Err(err) => (None, Some(err)),
        };
        let size = remembered(&config);
        App {
            lang: Lang::resolve(config.language),
            palette: Palette::resolve(config.appearance, theme::Mode::None),
            system_mode: theme::Mode::None,
            window: None,
            size,
            asked: size,
            screen: Screen::Search,
            input: text.unwrap_or_default(),
            filter: Filter::All,
            results: Results::default(),
            searched: false,
            search_seq: 0,
            searched_revision: 0,
            selected: 0,
            scroll: 0.0,
            list_height: 500.0,
            preview: None,
            preview_seq: 0,
            status: engine.as_ref().map(Engine::status).unwrap_or_default(),
            notice: None,
            notice_seq: 0,
            picking_folder: false,
            choices: Vec::new(),
            stay: true,
            resident: true,
            launching: 0,
            excluded_input: config.excluded_dirs.join(", "),
            shortcut_input: config.shortcut.clone(),
            shortcut_ok: shortcut_works,
            shortcut_works,
            autostart: platform::autostart(),
            engine,
            problem,
            config,
        }
    }

    fn s(&self) -> &'static Strings {
        self.lang.strings()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run(|| {
                let receiver = MAILBOX
                    .get()
                    .and_then(|m| m.receiver.lock().unwrap_or_else(|p| p.into_inner()).take());
                futures::stream::iter(receiver).flatten().map(Message::External)
            }),
            iced::event::listen_with(translate),
            window::close_events().map(Message::Closed),
            iced::system::theme_changes().map(Message::SystemMode),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::External(External::Command(command)) => return self.command(command),
            Message::External(External::IndexChanged) => {
                // Mientras se indexa llegan cientos por segundo, y repintar sin
                // parar también cuesta: con mucho por leer se va más despacio.
                let left = self.status.counts.pending_text + self.status.counts.pending_ocr;
                let pause = if left > 50 { 1500 } else { 350 };
                return after(Duration::from_millis(pause), Message::IndexSettled);
            }
            Message::IndexSettled => {
                INDEX_NOTICE.store(false, Ordering::Relaxed);
                if self.window.is_none() {
                    return Task::none();
                }
                self.refresh_status();
                // No basta con los recuentos: un cambio de nombre no los mueve.
                if self.screen == Screen::Search && self.revision() != self.searched_revision {
                    return self.search();
                }
            }
            Message::External(External::ThemeChanged) => self.reload_theme(),
            Message::SystemMode(mode) => {
                self.system_mode = mode;
                self.reload_theme();
            }

            Message::Opened(id) => {
                // Con el tamaño fijo, winit iguala también el mínimo y el máximo.
                let free = if BORN_RESIZABLE {
                    Task::none()
                } else {
                    Task::batch([
                        window::set_resizable(id, true),
                        window::set_min_size(id, Some(SMALLEST)),
                        window::set_max_size(id, None),
                    ])
                };
                return Task::batch([
                    free,
                    window::gain_focus(id),
                    operation::focus(search_id()),
                    operation::select_all(search_id()),
                    self.fit(),
                ]);
            }
            Message::Resized(id, size) => {
                if self.window == Some(id) {
                    self.size = size;
                }
            }
            Message::Monitor(id, _, Some(monitor)) if self.window == Some(id) => {
                if BORN_RESIZABLE {
                    let size = fitting(self.size, monitor);
                    if size != self.size {
                        return window::resize(id, size);
                    }
                    return Task::none();
                }
                let size = fitting(remembered(&self.config), monitor);
                let asked = std::mem::replace(&mut self.asked, size);
                // Lo que mida lo decide el gestor de ventanas; solo se corrige
                // si no cabe y no es ya lo que se pidió.
                let too_big = self.size.width > monitor.width || self.size.height > monitor.height;
                if too_big && asked != size {
                    // Se abre otra vez: en Wayland, `window::resize` no avisa a
                    // iced del cambio y el contenido queda aplastado.
                    return Task::batch([window::close(id), self.open_window()]);
                }
            }
            // Wayland no dice en qué pantalla está hasta haberla dibujado.
            Message::Monitor(id, tries @ 1.., None) if self.window == Some(id) => {
                return after(Duration::from_millis(50), Message::Fit(id, tries - 1));
            }
            Message::Monitor(..) => {}
            Message::Fit(id, tries) => {
                if self.window == Some(id) {
                    return window::monitor_size(id)
                        .map(move |size| Message::Monitor(id, tries, size));
                }
            }
            Message::Closed(id) => {
                if self.window == Some(id) {
                    self.forget_window();
                }
                if self.may_leave() {
                    return self.quit();
                }
                // Un poco después, cuando ya se han soltado la ventana y sus
                // imágenes.
                return after(Duration::from_millis(500), Message::ReleaseMemory);
            }
            Message::ReleaseMemory => {
                if self.window.is_none() {
                    platform::release_memory();
                }
            }
            Message::Launched => {
                self.launching -= 1;
                if self.may_leave() {
                    return self.quit();
                }
            }
            Message::Unfocused(id) => {
                if self.window == Some(id) && self.config.hide_on_blur && !self.picking_folder {
                    return self.hide();
                }
            }
            Message::Drag => {
                if let Some(id) = self.window {
                    return window::drag(id);
                }
            }
            Message::DragEdge(direction) => {
                if let Some(id) = self.window {
                    return window::drag_resize(id, direction);
                }
            }
            Message::Key(action) => return self.key(action),

            Message::Input(text) => {
                self.input = text;
                self.selected = 0;
                self.scroll = 0.0;
                return Task::batch([self.search(), self.scroll_to(0.0)]);
            }
            Message::SetFilter(filter) => {
                self.filter = filter;
                self.selected = 0;
                return Task::batch([
                    self.search(),
                    self.scroll_to(0.0),
                    operation::focus(search_id()),
                ]);
            }
            Message::Found(seq, results) => {
                if seq != self.search_seq {
                    return Task::none();
                }
                // Si la lista se refresca sola, la selección sigue en su
                // archivo aunque cambie de sitio.
                let current = self.hit().map(|h| h.id).filter(|_| self.selected > 0);
                self.results = Arc::unwrap_or_clone(results);
                self.searched = true;
                self.selected = current
                    .and_then(|id| self.results.hits.iter().position(|h| h.id == id))
                    .unwrap_or(0);
                return self.request_preview();
            }
            Message::Scrolled(viewport) => {
                self.scroll = viewport.absolute_offset().y;
                self.list_height = viewport.bounds().height;
            }
            Message::Select(index) => {
                let again = index == self.selected;
                self.selected = index;
                // Un segundo clic en lo ya elegido lo abre.
                if again && self.preview.is_some() {
                    return self.open();
                }
                return Task::batch([self.request_preview(), operation::focus(search_id())]);
            }
            Message::LoadPreview(seq) => {
                if seq == self.preview_seq
                    && let (Some(hit), Some(engine)) = (self.hit().cloned(), &self.engine)
                {
                    let (store, query) = (engine.store().clone(), self.results.query.clone());
                    let id = hit.id;
                    return blocking(
                        move || load_preview(&store, &hit, &query),
                        move |loaded| Message::PreviewReady(seq, id, Box::new(loaded)),
                    );
                }
            }
            Message::PreviewReady(seq, id, loaded) => {
                if seq == self.preview_seq {
                    let same = self.preview.as_ref().is_some_and(|(old, _)| *old == id);
                    self.preview = Some((id, *loaded));
                    if !same {
                        return operation::snap_to(preview_id(), scrollable::RelativeOffset::START);
                    }
                }
            }

            Message::Open => return self.open(),
            Message::Reveal => return self.reveal(),
            Message::CopyPath => {
                if let Some(path) = self.hit().map(|h| paths::shown(&h.path)) {
                    return self.copy(path);
                }
            }
            Message::CopyText => {
                if let (Some(hit), Some(engine)) = (self.hit(), &self.engine)
                    && let Ok(body) = engine.store().body(hit.id)
                {
                    return self.copy(body.replace('\u{c}', "\n\n"));
                }
            }
            Message::CopyCommand => return self.copy(toggle_command()),
            Message::ClearNotice(seq) => {
                self.notice.take_if(|(_, current)| *current == seq);
            }

            Message::Go(screen) => return self.go(screen),
            Message::ToggleOcrPause => {
                if let Some(engine) = &self.engine {
                    engine.set_ocr_paused(!self.status.ocr_paused);
                }
                self.refresh_status();
            }
            Message::AddFolder => {
                self.picking_folder = true;
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .pick_folder()
                            .await
                            .map(|folder| folder.path().to_owned())
                    },
                    Message::FolderPicked,
                );
            }
            Message::FolderPicked(folder) => {
                self.picking_folder = false;
                if self.screen == Screen::Welcome {
                    if let Some(folder) = folder {
                        welcome::add(&mut self.choices, folder);
                        return operation::snap_to(page_id(), scrollable::RelativeOffset::END);
                    }
                } else if let Some(folder) = folder
                    && !self.config.folders.contains(&folder)
                {
                    self.config.folders.push(folder);
                    self.apply_config();
                }
            }
            Message::Choose(index, on) => {
                if let Some((_, chosen)) = self.choices.get_mut(index) {
                    *chosen = on;
                }
            }
            Message::Begin => return self.begin(),
            Message::RemoveFolder(folder) => {
                self.config.folders.retain(|f| *f != folder);
                self.apply_config();
            }
            Message::SetOcr(on) => {
                self.config.ocr = on;
                self.apply_config();
            }
            Message::SetHidden(on) => {
                self.config.include_hidden = on;
                self.apply_config();
            }
            Message::SetGitignore(on) => {
                self.config.respect_gitignore = on;
                self.apply_config();
            }
            Message::ExcludedInput(text) => self.excluded_input = text,
            Message::SaveExcluded => {
                self.config.excluded_dirs = self
                    .excluded_input
                    .split(',')
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty())
                    .collect();
                self.apply_config();
            }
            Message::SetLanguage(language) => {
                self.config.language = language;
                self.lang = Lang::resolve(language);
                platform::set_tray_labels(self.s().into());
                self.apply_config();
            }
            Message::SetAppearance(appearance) => {
                self.config.appearance = appearance;
                self.reload_theme();
                self.apply_config();
            }
            Message::SetAutostart(on) => {
                if let Err(err) = platform::set_autostart(on) {
                    tracing::warn!("arranque con la sesión: {err:#}");
                }
                self.autostart = platform::autostart();
                if self.autostart {
                    return self.update(Message::SetKeepRunning(true));
                }
            }
            Message::SetKeepRunning(on) => {
                self.config.keep_running = on;
                self.stay = on;
                self.apply_config();
                if on && !self.resident {
                    self.resident = true;
                    // Aparte: hablar con la bandeja puede tardar, y aquí no hay
                    // atajo del que saber si funciona.
                    let (config, lang) = (self.config.clone(), self.lang);
                    std::thread::spawn(move || become_resident(&config, lang));
                }
                // Arrancar con la sesión solo tiene sentido si se queda.
                if !on && self.autostart {
                    return self.update(Message::SetAutostart(false));
                }
            }
            Message::SetHideOnBlur(on) => {
                self.config.hide_on_blur = on;
                self.apply_config();
            }
            Message::ShortcutInput(text) => {
                self.shortcut_input = text;
                self.shortcut_ok = true;
            }
            Message::SaveShortcut => {
                self.shortcut_ok = platform::set_shortcut(self.shortcut_input.trim());
                if self.shortcut_ok {
                    self.shortcut_works = true;
                    self.config.shortcut = self.shortcut_input.trim().to_owned();
                    self.apply_config();
                }
            }
            Message::DetectOcr => {
                if let Some(engine) = &self.engine {
                    engine.detect_ocr();
                }
            }
            Message::Refresh => {
                if let Some(engine) = &self.engine {
                    engine.refresh();
                }
            }
            Message::Rebuild => {
                if let Some(engine) = &self.engine
                    && let Err(err) = engine.rebuild()
                {
                    tracing::warn!("no se pudo rehacer el índice: {err:#}");
                }
                self.refresh_status();
            }
        }
        Task::none()
    }

    fn command(&mut self, command: Command) -> Task<Message> {
        match command {
            Command::Ping => Task::none(),
            Command::Toggle if self.window.is_some() => self.hide(),
            Command::Toggle => self.show(None),
            Command::Show(text) => self.show(text),
            Command::Hide => self.hide(),
            Command::Rescan => {
                if let Some(engine) = &self.engine {
                    engine.refresh();
                }
                Task::none()
            }
            Command::Quit => self.quit(),
        }
    }

    fn key(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Close => return self.hide(),
            Action::Quit => return self.quit(),
            Action::Open if self.screen == Screen::Welcome => return self.begin(),
            Action::Back if self.screen == Screen::Welcome => return self.hide(),
            Action::Settings => return self.go(Screen::Settings),
            Action::Help => return self.go(Screen::Help),
            Action::Back if self.screen != Screen::Search => return self.go(Screen::Search),
            Action::Back if !self.input.is_empty() => {
                return self.update(Message::Input(String::new()));
            }
            Action::Back => return self.hide(),
            // En los ajustes y la ayuda, las mismas teclas desplazan la página.
            Action::Move(by) if self.screen != Screen::Search => {
                let offset = scrollable::AbsoluteOffset { x: 0.0, y: by as f32 * 45.0 };
                return operation::scroll_by(page_id(), offset);
            }
            _ if self.screen != Screen::Search => return Task::none(),
            _ => {}
        }
        match action {
            Action::Move(by) => self.select(self.selected.saturating_add_signed(by)),
            Action::First => self.select(0),
            Action::Last => self.select(usize::MAX),
            Action::Open => self.open(),
            Action::Reveal => self.reveal(),
            Action::CopyPath => self.update(Message::CopyPath),
            Action::Filter(by) => self.update(Message::SetFilter(self.filter.step(by))),
            _ => Task::none(),
        }
    }

    fn go(&mut self, screen: Screen) -> Task<Message> {
        // Sin carpetas elegidas no hay nada más que hacer.
        if self.screen == Screen::Welcome {
            return Task::none();
        }
        // La misma tecla que abre los ajustes los cierra.
        self.screen = if self.screen == screen { Screen::Search } else { screen };
        self.refresh_status();
        // La pantalla pudo cambiar con la ventana abierta.
        if self.screen == Screen::Search {
            Task::batch([self.fit(), self.search(), operation::focus(search_id())])
        } else {
            self.fit()
        }
    }

    /// Pregunta cuánto mide la pantalla, para que la ventana quepa. Antes de
    /// abrirla no se puede saber.
    fn fit(&self) -> Task<Message> {
        self.window.map_or_else(Task::none, |id| Task::done(Message::Fit(id, 10)))
    }

    fn revision(&self) -> u64 {
        self.engine.as_ref().map_or(0, |engine| engine.store().revision())
    }

    fn show(&mut self, text: Option<String>) -> Task<Message> {
        if let Some(text) = text {
            self.input = text;
            self.filter = Filter::All;
            self.selected = 0;
        }
        if self.screen != Screen::Welcome {
            self.screen = Screen::Search;
        }
        if let Some(id) = self.window {
            return Task::batch([
                self.fit(),
                self.search(),
                window::gain_focus(id),
                operation::focus(search_id()),
            ]);
        }
        self.reload_theme();
        self.refresh_status();
        Task::batch([self.open_window(), self.search()])
    }

    fn open_window(&mut self) -> Task<Message> {
        self.size = self.asked;
        let (id, open) = window::open(window_settings(self.asked));
        self.window = Some(id);
        open.map(Message::Opened)
    }

    fn hide(&mut self) -> Task<Message> {
        match self.window {
            Some(id) => {
                self.forget_window();
                window::close(id)
            }
            None => Task::none(),
        }
    }

    /// Suelta todo lo que solo hace falta con la ventana abierta.
    fn forget_window(&mut self) {
        self.remember_size();
        self.window = None;
        self.preview = None;
        self.preview_seq += 1;
        self.search_seq += 1;
        self.results = Results::default();
        self.searched = false;
        self.selected = 0;
        self.scroll = 0.0;
        self.notice = None;
    }

    /// La próxima vez se abre como la dejó el usuario.
    fn remember_size(&mut self) {
        let now = self.size;
        let changed = (now.width - self.asked.width).abs() >= 1.0
            || (now.height - self.asked.height).abs() >= 1.0;
        // En la bienvenida aún no hay ajustes que guardar.
        if !changed || self.window.is_none() || self.screen == Screen::Welcome {
            return;
        }
        self.asked = now;
        self.config.window = Some([now.width.round() as u32, now.height.round() as u32]);
        if let Err(err) = self.config.save(&paths::config_file()) {
            tracing::warn!("no se pudo guardar el tamaño de la ventana: {err:#}");
        }
    }

    /// Ya no hay ventana ni nada a medias, y nadie pidió seguir.
    fn may_leave(&self) -> bool {
        !self.stay && self.window.is_none() && self.launching == 0
    }

    fn quit(&mut self) -> Task<Message> {
        self.remember_size();
        platform::keep_clipboard();
        // Al soltar el motor se devuelve a la cola lo que estuviera a medias.
        self.engine = None;
        iced::exit()
    }

    fn reload_theme(&mut self) {
        self.palette = Palette::resolve(self.config.appearance, self.system_mode);
    }

    fn refresh_status(&mut self) {
        if let Some(engine) = &self.engine {
            self.status = engine.status();
        }
    }

    fn apply_config(&mut self) {
        if let Err(err) = self.config.save(&paths::config_file()) {
            tracing::warn!("no se pudieron guardar los ajustes: {err:#}");
        }
        if let Some(engine) = &self.engine {
            engine.set_config(self.config.clone());
        }
        self.refresh_status();
    }

    fn hit(&self) -> Option<&Hit> {
        self.results.hits.get(self.selected)
    }

    fn search(&mut self) -> Task<Message> {
        self.searched_revision = self.revision();
        let Some(engine) = &self.engine else { return Task::none() };
        self.search_seq += 1;
        let seq = self.search_seq;
        let store = engine.store().clone();
        let mut query = Query::parse(&self.input);
        if query.kinds.is_empty() {
            query.kinds = self.filter.kinds().to_vec();
        }
        blocking(
            move || {
                search::search(&store, &query, MAX_RESULTS).unwrap_or_else(|err| {
                    tracing::warn!("búsqueda: {err:#}");
                    Results::default()
                })
            },
            move |results| Message::Found(seq, Arc::new(results)),
        )
    }

    fn select(&mut self, index: usize) -> Task<Message> {
        if self.results.hits.is_empty() {
            return Task::none();
        }
        self.selected = index.min(self.results.hits.len() - 1);
        let top = results::HEADER + self.selected as f32 * results::ROW;
        let scroll = if top < self.scroll {
            // Con el primero se enseña también lo que haya encima.
            self.scroll_to(if self.selected == 0 { 0.0 } else { top })
        } else if top + results::ROW > self.scroll + self.list_height {
            self.scroll_to(top + results::ROW - self.list_height)
        } else {
            Task::none()
        };
        Task::batch([scroll, self.request_preview()])
    }

    fn scroll_to(&mut self, y: f32) -> Task<Message> {
        self.scroll = y;
        operation::scroll_to(list_id(), scrollable::AbsoluteOffset { x: 0.0, y })
    }

    /// Espera un instante: al pasar rápido por la lista no se carga cada
    /// archivo por el camino.
    fn request_preview(&mut self) -> Task<Message> {
        self.preview_seq += 1;
        match self.hit() {
            Some(_) => after(Duration::from_millis(45), Message::LoadPreview(self.preview_seq)),
            None => {
                self.preview = None;
                Task::none()
            }
        }
    }

    fn open(&mut self) -> Task<Message> {
        self.launch(platform::open)
    }

    fn reveal(&mut self) -> Task<Message> {
        self.launch(platform::reveal)
    }

    fn launch(&mut self, action: fn(&Path) -> Result<()>) -> Task<Message> {
        let (Some(hit), Some(engine)) = (self.hit().cloned(), &self.engine) else {
            return Task::none();
        };
        let file = hit.file();
        if !file.exists() {
            return self.notify(self.s().gone);
        }
        let store = engine.store().clone();
        // En otro hilo: con el disco ocupado no debe congelarse la ventana.
        let work = move || {
            if let Err(err) = action(&file) {
                tracing::warn!("{}: {err:#}", file.display());
            }
            let _ = store.record_open(&hit.path, jiff::Timestamp::now().as_second());
        };
        self.launching += 1;
        Task::batch([blocking(work, |()| Message::Launched), self.hide()])
    }

    fn copy(&mut self, text: String) -> Task<Message> {
        match platform::copy(text) {
            Ok(()) => self.notify(self.s().copied),
            Err(err) => {
                tracing::warn!("portapapeles: {err:#}");
                Task::none()
            }
        }
    }

    fn notify(&mut self, text: &'static str) -> Task<Message> {
        self.notice_seq += 1;
        self.notice = Some((text, self.notice_seq));
        after(Duration::from_secs(2), Message::ClearNotice(self.notice_seq))
    }

    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let p = self.palette;
        let body = match self.screen {
            Screen::Welcome => column![self.welcome_page()],
            Screen::Search => column![
                self.search_bar(),
                self.filters(),
                style::line(p),
                self.results_and_preview(),
                style::line(p),
                self.footer(),
            ],
            Screen::Settings => column![self.settings_page()],
            Screen::Help => column![self.help_page()],
        };
        let body = style::with_edges(body.into());
        // El fondo lo pone el tema. Pintarlo aquí otra vez haría lenta la ventana:
        // sin GPU, un rectángulo de ese tamaño cuesta más que todo lo demás.
        if draws_own_border() { style::framed(p, body) } else { body }
    }
}

impl App {
    fn shape(&self) -> Shape {
        Shape::of(self.size)
    }

    fn list_width(&self) -> f32 {
        match self.shape() {
            Shape::Wide => (self.size.width * 0.42).min(430.0),
            _ => self.size.width,
        }
    }

    fn results_and_preview(&self) -> Element<'_, Message> {
        let p = self.palette;
        match self.shape() {
            Shape::Wide => row![
                container(self.result_list()).width(self.list_width()),
                style::column_line(p),
                container(self.preview_pane()).width(Length::Fill),
            ]
            .height(Length::Fill)
            .into(),
            Shape::Tall => column![
                container(self.result_list()).height(Length::FillPortion(2)),
                style::line(p),
                container(self.preview_pane()).height(Length::FillPortion(3)),
            ]
            .height(Length::Fill)
            .into(),
            Shape::Small => container(self.result_list()).height(Length::Fill).into(),
        }
    }
}

/// Hyprland y Windows ya ponen borde a las ventanas.
fn draws_own_border() -> bool {
    !cfg!(windows) && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none()
}

pub(crate) fn toggle_command() -> String {
    // Con la ruta entera si no está en el PATH.
    let exe = std::env::current_exe().unwrap_or_default();
    let in_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("lupa") == exe));
    if in_path { "lupa toggle".into() } else { format!("{} toggle", exe.display()) }
}

/// `size`, recortado a lo que cabe en la pantalla.
fn fitting(size: Size, monitor: Size) -> Size {
    let cut = |side: f32, screen: f32, margin: f32| {
        if screen > margin { side.min(screen - margin) } else { side }
    };
    Size::new(
        cut(size.width, monitor.width, MARGIN.width),
        cut(size.height, monitor.height, MARGIN.height),
    )
}

/// Lo que medía la ventana la última vez.
fn remembered(config: &Config) -> Size {
    config.window.map_or(WINDOW, |[width, height]| {
        Size::new((width as f32).max(SMALLEST.width), (height as f32).max(SMALLEST.height))
    })
}

fn window_settings(size: Size) -> window::Settings {
    let icon = ::image::load_from_memory(include_bytes!("../../assets/icon-128.png"))
        .ok()
        .map(::image::DynamicImage::into_rgba8)
        .and_then(|icon| {
            let (width, height) = icon.dimensions();
            window::icon::from_rgba(icon.into_raw(), width, height).ok()
        });
    #[allow(unused_mut)]
    let mut settings = window::Settings {
        size,
        min_size: BORN_RESIZABLE.then_some(SMALLEST),
        position: window::Position::Centered,
        resizable: BORN_RESIZABLE,
        decorations: false,
        icon,
        ..Default::default()
    };
    #[cfg(target_os = "linux")]
    {
        settings.platform_specific.application_id = "lupa".into();
    }
    #[cfg(windows)]
    {
        settings.platform_specific.undecorated_shadow = true;
        settings.platform_specific.corner_preference =
            window::settings::platform::CornerPreference::Round;
    }
    settings
}

fn translate(event: iced::Event, _status: iced::event::Status, id: window::Id) -> Option<Message> {
    match event {
        iced::Event::Window(window::Event::Unfocused) => Some(Message::Unfocused(id)),
        iced::Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => {
            Some(Message::Resized(id, size))
        }
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            shortcut(&key, modifiers).map(Message::Key)
        }
        _ => None,
    }
}

fn shortcut(key: &Key, mods: Modifiers) -> Option<Action> {
    let ctrl = mods.command();
    Some(match key.as_ref() {
        Key::Named(Named::ArrowDown) => Action::Move(1),
        Key::Named(Named::ArrowUp) => Action::Move(-1),
        Key::Named(Named::PageDown) => Action::Move(7),
        Key::Named(Named::PageUp) => Action::Move(-7),
        Key::Named(Named::Home) if ctrl => Action::First,
        Key::Named(Named::End) if ctrl => Action::Last,
        Key::Named(Named::Enter) if ctrl => Action::Reveal,
        Key::Named(Named::Enter) => Action::Open,
        Key::Named(Named::Escape) => Action::Back,
        Key::Named(Named::Tab) => Action::Filter(if mods.shift() { -1 } else { 1 }),
        Key::Named(Named::F1) => Action::Help,
        Key::Character(c) if ctrl => match (c.to_lowercase().as_str(), mods.shift()) {
            ("c", true) => Action::CopyPath,
            (",", _) => Action::Settings,
            ("n" | "j", false) => Action::Move(1),
            ("p" | "k", false) => Action::Move(-1),
            ("w", _) => Action::Close,
            ("q", _) => Action::Quit,
            _ => return None,
        },
        _ => return None,
    })
}

fn after(delay: Duration, message: Message) -> Task<Message> {
    Task::perform(tokio::time::sleep(delay), move |()| message.clone())
}

fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) -> Message + Send + 'static,
) -> Task<Message> {
    Task::future(tokio::task::spawn_blocking(work)).then({
        let mut done = Some(done);
        move |result| match (result, done.take()) {
            (Ok(value), Some(done)) => Task::done(done(value)),
            _ => Task::none(),
        }
    })
}

fn load_preview(store: &Store, hit: &Hit, query: &Query) -> Loaded {
    let text = lupa_core::preview::load(store, hit.id, query).unwrap_or_default();
    let file = hit.file();
    let path = file.as_path();
    let picture = match classify(&hit.ext).1 {
        Reader::Ocr => ocr::open_image(path).ok(),
        Reader::Pdf => {
            let helper = std::env::current_exe().ok();
            pdf::render(&helper, path, text.first_page, 900).ok()
        }
        _ => None,
    }
    .map(|picture| {
        // Al tamaño en que se va a ver, para no guardar una foto de 40 Mpx.
        let picture = if picture.width() > 1200 || picture.height() > 1200 {
            picture.thumbnail(1200, 1200)
        } else {
            picture
        };
        let rgba = picture.to_rgba8();
        image::Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
    });
    Loaded { text, picture, exists: path.exists() }
}

impl App {
    fn search_bar(&self) -> Element<'_, Message> {
        let p = self.palette;
        let input = text_input(self.s().placeholder, &self.input)
            .id(search_id())
            .on_input(Message::Input)
            .size(21)
            .padding(0)
            .style(move |_, _| style::bare_input(p));
        let bar =
            row![style::lens(p, 22.0), typing::typing(input)].spacing(14).align_y(iced::Center);
        // La barra hace de asa para mover la ventana.
        iced::widget::mouse_area(container(bar).padding([18, 20]).width(Length::Fill))
            .on_press(Message::Drag)
            .into()
    }

    fn filters(&self) -> Element<'_, Message> {
        let p = self.palette;
        let tabs = Filter::ALL.map(|filter| {
            style::tab(p, filter.label(self.s()), filter == self.filter)
                .on_press(Message::SetFilter(filter))
                .into()
        });
        container(row(tabs).spacing(2).wrap()).padding(iced::Padding::from([0, 12])).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_the_screen() {
        assert_eq!(fitting(WINDOW, Size::new(1920.0, 1080.0)), WINDOW);
        assert_eq!(fitting(WINDOW, Size::new(640.0, 400.0)), Size::new(624.0, 352.0));
        assert_eq!(fitting(WINDOW, Size::new(0.0, 0.0)), WINDOW, "pantalla sin medida");
    }

    #[test]
    fn the_window_opens_as_it_was_left() {
        let mut config = Config::default();
        assert_eq!(remembered(&config), WINDOW);
        config.window = Some([700, 500]);
        assert_eq!(remembered(&config), Size::new(700.0, 500.0));
        config.window = Some([1, 1]);
        assert_eq!(remembered(&config), SMALLEST);
    }

    #[test]
    fn the_layout_follows_the_window() {
        assert_eq!(Shape::of(WINDOW), Shape::Wide);
        assert_eq!(Shape::of(Size::new(784.0, 552.0)), Shape::Wide);
        assert_eq!(Shape::of(Size::new(600.0, 900.0)), Shape::Tall);
        assert_eq!(Shape::of(Size::new(624.0, 352.0)), Shape::Small);
    }
}
