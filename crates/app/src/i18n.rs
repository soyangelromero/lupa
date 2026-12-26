//! Textos de la interfaz. Al ser campos de una estructura, olvidar una
//! traducción es un error de compilación.

use lupa_core::config::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    pub fn resolve(choice: Language) -> Lang {
        match choice {
            Language::Es => Lang::Es,
            Language::En => Lang::En,
            Language::Auto => {
                let spanish = system_locale().to_ascii_lowercase().starts_with("es");
                if spanish { Lang::Es } else { Lang::En }
            }
        }
    }

    pub fn strings(self) -> &'static Strings {
        match self {
            Lang::Es => &ES,
            Lang::En => &EN,
        }
    }
}

#[cfg(windows)]
fn system_locale() -> String {
    windows_registry::CURRENT_USER
        .open("Control Panel\\International")
        .and_then(|key| key.get_string("LocaleName"))
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn system_locale() -> String {
    // Omarchy guarda aparte el idioma del escritorio.
    std::env::home_dir()
        .and_then(|home| std::fs::read_to_string(home.join(".config/omarchy/language")).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
        })
        .unwrap_or_default()
}

pub struct Strings {
    pub placeholder: &'static str,
    pub all: &'static str,
    pub documents: &'static str,
    pub sheets: &'static str,
    pub slides: &'static str,
    pub images: &'static str,
    pub code: &'static str,
    pub other: &'static str,

    pub open: &'static str,
    pub folder: &'static str,
    pub copy_path: &'static str,
    pub copy_text: &'static str,
    pub copied: &'static str,
    pub page: &'static str,
    pub of: &'static str,
    pub match_one: &'static str,
    pub match_many: &'static str,
    pub more_text: &'static str,
    pub waiting_text: &'static str,
    pub waiting_ocr: &'static str,
    pub no_text: &'static str,
    pub unreadable: &'static str,
    pub gone: &'static str,

    pub nothing_for: &'static str,
    pub nothing_hint: &'static str,
    pub showing_instead: &'static str,
    pub empty_index: &'static str,
    pub no_folders: &'static str,
    pub choose_folders: &'static str,

    pub looking: &'static str,
    pub reading: &'static str,
    pub left: &'static str,
    pub ocr_pending: &'static str,
    pub ocr_paused: &'static str,
    pub pause: &'static str,
    pub resume: &'static str,
    pub files: &'static str,
    pub key_open: &'static str,
    pub key_folder: &'static str,
    pub key_filter: &'static str,
    pub key_help: &'static str,
    pub key_settings: &'static str,

    pub settings: &'static str,
    pub back: &'static str,
    pub folders: &'static str,
    pub folders_hint: &'static str,
    pub add_folder: &'static str,
    pub remove: &'static str,
    pub missing: &'static str,
    pub contents: &'static str,
    pub ocr: &'static str,
    pub ocr_ready: &'static str,
    pub ocr_missing: &'static str,
    pub hidden: &'static str,
    pub hidden_hint: &'static str,
    pub gitignore: &'static str,
    pub gitignore_hint: &'static str,
    pub excluded: &'static str,
    pub excluded_hint: &'static str,
    pub general: &'static str,
    pub language: &'static str,
    pub appearance: &'static str,
    pub automatic: &'static str,
    pub dark: &'static str,
    pub light: &'static str,
    pub autostart: &'static str,
    pub autostart_hint: &'static str,
    pub hide_on_blur: &'static str,
    pub shortcut: &'static str,
    pub shortcut_hint: &'static str,
    pub shortcut_bad: &'static str,
    pub copy: &'static str,
    pub index: &'static str,
    pub index_with_text: &'static str,
    pub index_failed: &'static str,
    pub refresh: &'static str,
    pub rebuild: &'static str,
    pub watch_limited: &'static str,

    pub help: &'static str,
    pub help_keys_title: &'static str,
    pub help_keys: &'static [(&'static str, &'static str)],
    pub help_filters_title: &'static str,
    pub help_filters: &'static [(&'static str, &'static str)],

    pub tray_open: &'static str,
    pub tray_quit: &'static str,

    pub yesterday: &'static str,
    pub weekdays: [&'static str; 7],
    pub months: [&'static str; 12],
}

pub static ES: Strings = Strings {
    placeholder: "Busca un nombre o algo que ponga dentro",
    all: "Todo",
    documents: "Documentos",
    sheets: "Hojas",
    slides: "Diapositivas",
    images: "Imágenes",
    code: "Código",
    other: "Otros",

    open: "Abrir",
    folder: "Ver en carpeta",
    copy_path: "Copiar ruta",
    copy_text: "Copiar texto",
    copied: "Copiado",
    page: "Página",
    of: "de",
    match_one: "coincidencia",
    match_many: "coincidencias",
    more_text: "El documento sigue. Ábrelo para verlo entero.",
    waiting_text: "Todavía no se ha leído. Está en la cola.",
    waiting_ocr: "El texto de la imagen todavía está en la cola del OCR.",
    no_text: "De este archivo solo se busca el nombre.",
    unreadable: "No se pudo leer el contenido. Puede estar dañado o protegido con contraseña.",
    gone: "Este archivo ya no está ahí.",

    nothing_for: "No hay nada con",
    nothing_hint: "Prueba con menos palabras o quita algún filtro.",
    showing_instead: "Nada exacto. Mostrando",
    empty_index: "Recorriendo tus carpetas. Los resultados irán apareciendo.",
    no_folders: "Lupa no tiene ninguna carpeta en la que buscar.",
    choose_folders: "Elegir carpetas",

    looking: "Recorriendo carpetas",
    reading: "Leyendo",
    left: "por leer",
    ocr_pending: "imágenes por leer",
    ocr_paused: "OCR en pausa",
    pause: "Pausar",
    resume: "Seguir",
    files: "archivos",
    key_open: "abrir",
    key_folder: "carpeta",
    key_filter: "filtro",
    key_help: "ayuda",
    key_settings: "ajustes",

    settings: "Ajustes",
    back: "Volver",
    folders: "Carpetas",
    folders_hint: "Lupa busca aquí dentro, incluidas las subcarpetas.",
    add_folder: "Añadir carpeta",
    remove: "Quitar",
    missing: "no está disponible",
    contents: "Contenido",
    ocr: "Leer texto en imágenes y escaneos",
    ocr_ready: "Se hace en tu equipo. Idiomas:",
    ocr_missing: "Falta el motor de OCR. En Arch y Omarchy: sudo pacman -S tesseract tesseract-data-spa",
    hidden: "Incluir archivos ocultos",
    hidden_hint: "Los que empiezan por punto.",
    gitignore: "Respetar .gitignore",
    gitignore_hint: "En proyectos con Git, salta lo que Git ignora.",
    excluded: "Carpetas que se saltan",
    excluded_hint: "Nombres separados por comas. Intro para guardar.",
    general: "General",
    language: "Idioma",
    appearance: "Aspecto",
    automatic: "Automático",
    dark: "Oscuro",
    light: "Claro",
    autostart: "Arrancar con la sesión",
    autostart_hint: "Sin abrir la ventana, para que responda al instante.",
    hide_on_blur: "Cerrar al cambiar de ventana",
    shortcut: "Atajo de teclado",
    shortcut_hint: "Lo asigna tu escritorio. Haz que una tecla ejecute esta orden:",
    shortcut_bad: "Ese atajo no es válido o ya lo usa otro programa.",
    copy: "Copiar",
    index: "Índice",
    index_with_text: "con texto",
    index_failed: "no se pudieron leer",
    refresh: "Buscar cambios",
    rebuild: "Rehacer desde cero",
    watch_limited: "El sistema no deja vigilar más carpetas. Lupa verá los cambios al arrancar o al pulsar «Buscar cambios».",

    help: "Ayuda",
    help_keys_title: "Teclas",
    help_keys: &[
        ("↑ ↓", "moverse por los resultados"),
        ("Intro", "abrir el archivo"),
        ("Ctrl Intro", "verlo en su carpeta"),
        ("Ctrl Mayús C", "copiar la ruta"),
        ("Tab", "cambiar de filtro"),
        ("Ctrl ,", "ajustes"),
        ("F1", "esta ayuda"),
        ("Esc", "borrar la búsqueda; otra vez, cerrar"),
        ("Ctrl Q", "salir de Lupa"),
    ],
    help_filters_title: "Afinar la búsqueda",
    help_filters: &[
        ("\"pago pendiente\"", "la frase exacta"),
        ("-borrador", "que no aparezca"),
        ("nombre:informe", "solo en el nombre"),
        ("ext:pdf,docx", "por extensión"),
        ("tipo:imagen", "por tipo: documento, hoja, código..."),
        ("en:Trabajo", "dentro de una carpeta"),
        ("fecha:2026-03", "de marzo; también hoy, ayer, semana"),
        ("desde:2025 hasta:2026-06", "entre dos fechas"),
        ("tamaño:>10mb", "por tamaño"),
    ],

    tray_open: "Abrir Lupa",
    tray_quit: "Salir",

    yesterday: "ayer",
    weekdays: ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"],
    months: ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"],
};

pub static EN: Strings = Strings {
    placeholder: "Search a name, or something written inside",
    all: "All",
    documents: "Documents",
    sheets: "Sheets",
    slides: "Slides",
    images: "Images",
    code: "Code",
    other: "Other",

    open: "Open",
    folder: "Show in folder",
    copy_path: "Copy path",
    copy_text: "Copy text",
    copied: "Copied",
    page: "Page",
    of: "of",
    match_one: "match",
    match_many: "matches",
    more_text: "The document goes on. Open it to see the rest.",
    waiting_text: "Not read yet. It is in the queue.",
    waiting_ocr: "The text in this image is still in the OCR queue.",
    no_text: "Only the name of this file can be searched.",
    unreadable: "The contents could not be read. The file may be damaged or password protected.",
    gone: "This file is no longer there.",

    nothing_for: "Nothing matches",
    nothing_hint: "Try fewer words, or remove a filter.",
    showing_instead: "No exact match. Showing",
    empty_index: "Going through your folders. Results will show up as they are found.",
    no_folders: "Lupa has no folders to search in.",
    choose_folders: "Choose folders",

    looking: "Going through folders",
    reading: "Reading",
    left: "to read",
    ocr_pending: "images to read",
    ocr_paused: "OCR paused",
    pause: "Pause",
    resume: "Resume",
    files: "files",
    key_open: "open",
    key_folder: "folder",
    key_filter: "filter",
    key_help: "help",
    key_settings: "settings",

    settings: "Settings",
    back: "Back",
    folders: "Folders",
    folders_hint: "Lupa searches here, subfolders included.",
    add_folder: "Add folder",
    remove: "Remove",
    missing: "not available",
    contents: "Contents",
    ocr: "Read text in images and scans",
    ocr_ready: "Done on your computer. Languages:",
    ocr_missing: "The OCR engine is missing. On Arch and Omarchy: sudo pacman -S tesseract tesseract-data-eng",
    hidden: "Include hidden files",
    hidden_hint: "Those starting with a dot.",
    gitignore: "Respect .gitignore",
    gitignore_hint: "In Git projects, skip what Git ignores.",
    excluded: "Skipped folders",
    excluded_hint: "Names separated by commas. Press Enter to save.",
    general: "General",
    language: "Language",
    appearance: "Appearance",
    automatic: "Automatic",
    dark: "Dark",
    light: "Light",
    autostart: "Start with the session",
    autostart_hint: "Without opening the window, so it responds instantly.",
    hide_on_blur: "Close when switching windows",
    shortcut: "Keyboard shortcut",
    shortcut_hint: "Your desktop assigns it. Make a key run this command:",
    shortcut_bad: "That shortcut is not valid, or another program uses it.",
    copy: "Copy",
    index: "Index",
    index_with_text: "with text",
    index_failed: "could not be read",
    refresh: "Look for changes",
    rebuild: "Rebuild from scratch",
    watch_limited: "The system does not allow watching more folders. Lupa will notice changes on startup or when you press “Look for changes”.",

    help: "Help",
    help_keys_title: "Keys",
    help_keys: &[
        ("↑ ↓", "move through results"),
        ("Enter", "open the file"),
        ("Ctrl Enter", "show it in its folder"),
        ("Ctrl Shift C", "copy the path"),
        ("Tab", "change filter"),
        ("Ctrl ,", "settings"),
        ("F1", "this help"),
        ("Esc", "clear the search; again, close"),
        ("Ctrl Q", "quit Lupa"),
    ],
    help_filters_title: "Narrow the search",
    help_filters: &[
        ("\"payment due\"", "the exact phrase"),
        ("-draft", "must not appear"),
        ("name:report", "in the name only"),
        ("ext:pdf,docx", "by extension"),
        ("type:image", "by type: document, sheet, code..."),
        ("in:Work", "inside a folder"),
        ("date:2026-03", "from March; also today, yesterday, week"),
        ("after:2025 until:2026-06", "between two dates"),
        ("size:>10mb", "by size"),
    ],

    tray_open: "Open Lupa",
    tray_quit: "Quit",

    yesterday: "yesterday",
    weekdays: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
    months: ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
};
