//! Preferencias del usuario, guardadas en un TOML legible.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Auto,
    Es,
    En,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// El tema de Omarchy si existe; si no, claro u oscuro según el sistema.
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub folders: Vec<PathBuf>,
    /// Nombres de carpeta que se ignoran a cualquier nivel.
    pub excluded_dirs: Vec<String>,
    /// Extensiones que ni siquiera se listan.
    pub excluded_extensions: Vec<String>,
    pub include_hidden: bool,
    pub respect_gitignore: bool,
    pub max_text_mb: u64,
    pub max_ocr_mb: u64,
    pub ocr: bool,
    pub ocr_workers: usize,
    pub language: Language,
    pub appearance: Appearance,
    /// Atajo global. Solo en Windows: en Wayland lo asigna el escritorio.
    pub shortcut: String,
    pub hide_on_blur: bool,
    /// Cerrar la ventana no cierra Lupa.
    pub keep_running: bool,
    /// Lo que medía la ventana al cerrarla.
    pub window: Option<[u32; 2]>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            folders: default_folders(),
            excluded_dirs: strings(&[
                "node_modules",
                "target",
                "dist",
                "build",
                "venv",
                "__pycache__",
                "vendor",
                "AppData",
                "$RECYCLE.BIN",
                "System Volume Information",
            ]),
            excluded_extensions: strings(&[
                "tmp", "part", "crdownload", "pyc", "o", "obj", "pdb", "class", "dll", "so",
                "dylib", "lock",
            ]),
            include_hidden: false,
            respect_gitignore: true,
            max_text_mb: 50,
            max_ocr_mb: 25,
            ocr: true,
            ocr_workers: 1,
            language: Language::Auto,
            appearance: Appearance::Auto,
            shortcut: "Alt+Space".into(),
            hide_on_blur: false,
            // En Windows el atajo es cosa de Lupa: si se cierra, no hay atajo.
            keep_running: cfg!(windows),
            window: None,
        }
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Documentos, Escritorio, Descargas e Imágenes: las que existan.
pub fn default_folders() -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in
        [dirs::document_dir(), dirs::desktop_dir(), dirs::download_dir(), dirs::picture_dir()]
            .into_iter()
            .flatten()
    {
        // Sin escritorio configurado, XDG devuelve la carpeta personal entera.
        if Some(&dir) != home.as_ref() && dir.is_dir() && !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

impl Config {
    /// Ya hay ajustes guardados, aunque sean de Lupa 0.1.
    pub fn exists(path: &Path) -> bool {
        path.exists() || crate::paths::legacy_config_file().is_some_and(|p| p.exists())
    }

    /// Nunca falla: un archivo roto se aparta y se sigue con los valores por
    /// defecto, para que un error de sintaxis no impida abrir la aplicación.
    pub fn load(path: &Path) -> Config {
        match fs::read_to_string(path) {
            Ok(raw) => match toml::from_str(&raw) {
                Ok(config) => config,
                Err(err) => {
                    let backup = path.with_extension("toml.bak");
                    tracing::warn!("configuración ilegible, copia en {}: {err}", backup.display());
                    let _ = fs::copy(path, backup);
                    Config::default()
                }
            },
            Err(_) => crate::paths::legacy_config_file()
                .and_then(|p| fs::read_to_string(p).ok())
                .and_then(|raw| Config::from_legacy(&raw))
                .unwrap_or_default(),
        }
    }

    /// Rescata lo que el usuario pudo haber elegido en Lupa 0.1. Las listas de
    /// exclusión no se heredan porque ahora se indexan más tipos de archivo.
    fn from_legacy(raw: &str) -> Option<Config> {
        let old: serde_json::Value = serde_json::from_str(raw).ok()?;
        let mut config = Config::default();
        let folders: Vec<PathBuf> = old["watch_dirs"]
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str().map(PathBuf::from))
            .collect();
        if !folders.is_empty() {
            config.folders = folders;
        }
        if let Some(shortcut) = old["shortcut"].as_str() {
            config.shortcut = shortcut.to_owned();
        }
        if old["language"] == "es" {
            config.language = Language::Es;
        }
        Some(config)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().context("ruta de configuración sin carpeta")?;
        fs::create_dir_all(dir)?;
        // Se escribe aparte y se renombra: un corte a medias no deja el
        // archivo truncado.
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Carpetas a recorrer, sin repetidas ni contenidas en otras.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut sorted = self.folders.clone();
        sorted.sort();
        let mut out: Vec<PathBuf> = Vec::new();
        for dir in sorted {
            if !out.iter().any(|root| dir.starts_with(root)) {
                out.push(dir);
            }
        }
        out
    }

    pub fn is_excluded_dir(&self, name: &str) -> bool {
        (!self.include_hidden && name.starts_with('.'))
            || self.excluded_dirs.iter().any(|d| d.eq_ignore_ascii_case(name))
    }

    pub fn is_excluded_file(&self, name: &str, ext: &str) -> bool {
        (!self.include_hidden && name.starts_with('.'))
            // Bloqueos temporales de Office y LibreOffice.
            || name.starts_with("~$")
            || self
                .excluded_extensions
                .iter()
                .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(ext) && !ext.is_empty())
    }

    pub fn max_text_bytes(&self) -> u64 {
        self.max_text_mb.saturating_mul(1024 * 1024)
    }

    pub fn max_ocr_bytes(&self) -> u64 {
        self.max_ocr_mb.saturating_mul(1024 * 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_survives_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let config = Config { max_text_mb: 7, language: Language::Es, ..Config::default() };
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);

        fs::write(&path, "esto = no es [toml").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        assert!(path.with_extension("toml.bak").exists());
    }

    #[test]
    fn nested_roots_collapse() {
        let config = Config {
            folders: ["/a/b", "/a", "/ab", "/a"].iter().map(PathBuf::from).collect(),
            ..Config::default()
        };
        assert_eq!(config.roots(), vec![PathBuf::from("/a"), PathBuf::from("/ab")]);
    }

    #[test]
    fn imports_old_settings() {
        let raw = r#"{"watch_dirs":["/x"],"shortcut":"Ctrl+Space","language":"es"}"#;
        let config = Config::from_legacy(raw).unwrap();
        assert_eq!(config.folders, vec![PathBuf::from("/x")]);
        assert_eq!(config.shortcut, "Ctrl+Space");
        assert_eq!(config.language, Language::Es);
    }
}
