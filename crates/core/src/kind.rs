//! Clasificación de archivos por extensión.

/// Familias que se muestran como filtros en la interfaz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    Document = 0,
    Sheet = 1,
    Slides = 2,
    Image = 3,
    Code = 4,
    Media = 5,
    Archive = 6,
    Other = 7,
}

/// Cómo se obtiene el texto de un archivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    Plain,
    Html,
    Rtf,
    Pdf,
    /// Contenedores ZIP con XML dentro: docx, pptx, odt, odp, epub.
    ZippedXml,
    Spreadsheet,
    Ocr,
    /// Solo se indexa el nombre.
    None,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Document,
        Kind::Sheet,
        Kind::Slides,
        Kind::Image,
        Kind::Code,
        Kind::Media,
        Kind::Archive,
        Kind::Other,
    ];

    pub fn from_i64(value: i64) -> Kind {
        Self::ALL
            .into_iter()
            .find(|k| *k as i64 == value)
            .unwrap_or(Kind::Other)
    }

    /// Nombres aceptados en `tipo:`, en español e inglés.
    pub fn parse(name: &str) -> Option<Kind> {
        Some(match crate::text::fold(name).as_str() {
            "documento" | "documentos" | "document" | "documents" | "doc" | "docs" => {
                Kind::Document
            }
            "hoja" | "hojas" | "tabla" | "tablas" | "sheet" | "sheets" | "excel" => Kind::Sheet,
            "presentacion" | "presentaciones" | "slides" | "slide" | "presentation" => Kind::Slides,
            "imagen" | "imagenes" | "foto" | "fotos" | "image" | "images" | "photo" => Kind::Image,
            "codigo" | "code" => Kind::Code,
            "media" | "video" | "videos" | "audio" | "musica" | "music" => Kind::Media,
            "archivo" | "comprimido" | "comprimidos" | "archive" | "zip" => Kind::Archive,
            "otro" | "otros" | "other" => Kind::Other,
            _ => return None,
        })
    }
}

const PLAIN_DOCS: &[&str] = &[
    "txt", "md", "markdown", "rst", "org", "tex", "bib", "log", "srt", "vtt", "adoc", "eml", "ics",
    "vcf",
];

const CODE: &[&str] = &[
    "rs", "py", "js", "jsx", "ts", "tsx", "mjs", "cjs", "vue", "svelte", "java", "kt", "kts",
    "scala", "c", "h", "cpp", "hpp", "cc", "hh", "cs", "go", "rb", "php", "swift", "m", "dart",
    "lua", "r", "jl", "pl", "hs", "ex", "exs", "erl", "clj", "zig", "nim", "nix", "qml", "sh",
    "bash", "zsh", "fish", "ps1", "bat", "cmd", "css", "scss", "less", "sql", "graphql", "proto",
    "json", "jsonl", "yaml", "yml", "toml", "ini", "cfg", "conf", "xml", "properties", "gradle",
    "cmake", "mk", "diff", "patch", "ipynb",
];

const OCR_IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "gif"];

const OTHER_IMAGES: &[&str] = &[
    "svg", "heic", "heif", "avif", "jxl", "ico", "raw", "cr2", "nef", "arw", "dng", "psd", "xcf",
    "ai", "kra",
];

const MEDIA: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "webm", "m4v", "wmv", "mpg", "mpeg", "mp3", "wav", "flac", "ogg",
    "opus", "m4a", "aac", "wma", "mid",
];

const ARCHIVES: &[&str] = &[
    "zip", "rar", "7z", "tar", "gz", "tgz", "xz", "zst", "bz2", "iso", "img", "deb", "rpm",
    "appimage", "msi", "apk", "jar", "dmg",
];

/// Decide familia y lector para una extensión en minúsculas y sin punto.
pub fn classify(ext: &str) -> (Kind, Reader) {
    match ext {
        "pdf" => (Kind::Document, Reader::Pdf),
        "docx" | "docm" | "dotx" | "odt" | "ott" | "epub" => (Kind::Document, Reader::ZippedXml),
        "doc" | "pages" | "mobi" | "azw3" | "djvu" => (Kind::Document, Reader::None),
        "html" | "htm" | "xhtml" => (Kind::Document, Reader::Html),
        "rtf" => (Kind::Document, Reader::Rtf),
        "pptx" | "pptm" | "ppsx" | "odp" => (Kind::Slides, Reader::ZippedXml),
        "ppt" | "key" => (Kind::Slides, Reader::None),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => (Kind::Sheet, Reader::Spreadsheet),
        "csv" | "tsv" => (Kind::Sheet, Reader::Plain),
        "numbers" => (Kind::Sheet, Reader::None),
        e if PLAIN_DOCS.contains(&e) => (Kind::Document, Reader::Plain),
        e if CODE.contains(&e) => (Kind::Code, Reader::Plain),
        e if OCR_IMAGES.contains(&e) => (Kind::Image, Reader::Ocr),
        e if OTHER_IMAGES.contains(&e) => (Kind::Image, Reader::None),
        e if MEDIA.contains(&e) => (Kind::Media, Reader::None),
        e if ARCHIVES.contains(&e) => (Kind::Archive, Reader::None),
        // Sin extensión: Makefile, LICENSE, README... El lector de texto
        // descarta por sí mismo lo que resulte ser binario.
        "" => (Kind::Other, Reader::Plain),
        _ => (Kind::Other, Reader::None),
    }
}
