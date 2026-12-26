//! Dónde guarda Lupa sus cosas en cada sistema.

use std::path::PathBuf;

/// `LUPA_HOME` junta todo en una carpeta: sirve para pruebas y uso portátil.
fn home_override() -> Option<PathBuf> {
    std::env::var_os("LUPA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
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
