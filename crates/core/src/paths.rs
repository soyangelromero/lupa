//! Dónde guarda Lupa sus cosas en cada sistema.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `LUPA_HOME` junta todo en una carpeta: sirve para pruebas y uso portátil.
fn home_override() -> Option<PathBuf> {
    std::env::var_os("LUPA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn config_file() -> PathBuf {
    home_override()
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join(app_dir()))
        .join("config.toml")
}

pub fn index_file() -> PathBuf {
    home_override()
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_default().join(app_dir()))
        .join("index.db")
}

/// Configuración de Lupa 0.1, la versión hecha con Tauri.
pub fn legacy_config_file() -> Option<PathBuf> {
    if home_override().is_some() {
        return None;
    }
    Some(dirs::data_dir()?.join("io.github.lupa.search").join("config.json"))
}

fn app_dir() -> &'static str {
    if cfg!(windows) { "Lupa" } else { "lupa" }
}

/// Una ruta como texto, para el índice. Casi todas ya lo son y se quedan igual.
///
/// Ni Linux ni Windows obligan a que un nombre sea Unicode. Cada trozo que no lo
/// es se guarda como un carácter nulo y su valor en hexadecimal: ningún nombre
/// puede llevar un nulo, así que no hay nada con lo que confundirlo.
pub fn to_text(path: &Path) -> String {
    path.to_str().map_or_else(|| native::escape(path.as_os_str()), str::to_owned)
}

/// Deshace [`to_text`].
pub fn from_text(text: &str) -> PathBuf {
    let mut pieces = text.split('\0');
    let mut path = OsString::from(pieces.next().unwrap_or_default());
    for piece in pieces {
        let code = piece.get(..native::DIGITS).and_then(native::unescape);
        path.push(code.unwrap_or_default());
        path.push(piece.get(native::DIGITS..).unwrap_or_default());
    }
    path.into()
}

/// Para enseñarla: lo que no se puede escribir sale como `\u{fffd}`.
pub fn shown(text: &str) -> String {
    from_text(text).to_string_lossy().into_owned()
}

#[cfg(unix)]
mod native {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    pub const DIGITS: usize = 2;

    pub fn escape(name: &OsStr) -> String {
        let mut out = String::new();
        for chunk in name.as_bytes().utf8_chunks() {
            out.push_str(chunk.valid());
            out.extend(chunk.invalid().iter().map(|byte| format!("\0{byte:02x}")));
        }
        out
    }

    pub fn unescape(code: &str) -> Option<OsString> {
        u8::from_str_radix(code, 16).ok().map(|byte| OsString::from_vec(vec![byte]))
    }
}

#[cfg(windows)]
mod native {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    pub const DIGITS: usize = 4;

    pub fn escape(name: &OsStr) -> String {
        char::decode_utf16(name.encode_wide())
            .map(|unit| match unit {
                Ok(c) => c.to_string(),
                Err(err) => format!("\0{:04x}", err.unpaired_surrogate()),
            })
            .collect()
    }

    pub fn unescape(code: &str) -> Option<OsString> {
        u16::from_str_radix(code, 16).ok().map(|unit| OsString::from_wide(&[unit]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_paths_stay_the_same() {
        for path in ["/a/ñandú 1.txt", "/a/\u{fffd}.txt", ""] {
            assert_eq!(to_text(Path::new(path)), path);
            assert_eq!(from_text(path), Path::new(path));
        }
    }

    #[cfg(unix)]
    #[test]
    fn odd_names_survive_the_round_trip() {
        use std::os::unix::ffi::OsStringExt;
        let names: [&[u8]; 3] =
            [b"/r/ruta\xfe.txt", b"/r/ruta\xff.txt", b"\xff\xc3/\xe2\x82\xac\xe2\x82"];
        let paths = names.map(|name| PathBuf::from(OsString::from_vec(name.to_vec())));
        for path in &paths {
            assert_eq!(from_text(&to_text(path)), *path);
        }
        assert_ne!(to_text(&paths[0]), to_text(&paths[1]));
        assert_eq!(shown(&to_text(&paths[0])), "/r/ruta\u{fffd}.txt");
        assert_eq!(to_text(&paths[0].join("b")), format!("{}/b", to_text(&paths[0])));
    }

    #[cfg(windows)]
    #[test]
    fn odd_names_survive_the_round_trip() {
        use std::os::windows::ffi::OsStringExt;
        let path = PathBuf::from(OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800, 0x61]));
        assert_eq!(from_text(&to_text(&path)), path);
        assert_eq!(to_text(&path), "C:\\\0d800a");
    }
}
