use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

pub const DEFAULT_MAX_TEXT_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_MAX_OCR_FILE_BYTES: u64 = 25 * 1024 * 1024;

pub fn normalize_language(lang: &str) -> String {
    if lang.trim().eq_ignore_ascii_case("es") {
        "es".to_string()
    } else {
        "en".to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub watch_dirs: Vec<String>,
    pub excluded_dirs: Vec<String>,
    pub excluded_extensions: Vec<String>,
    pub max_text_file_bytes: u64,
    pub max_ocr_file_bytes: u64,
    pub shortcut: String,
    pub ocr_concurrency: usize,
    pub language: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let candidate_dirs = [
            dirs::document_dir(),
            dirs::desktop_dir(),
            dirs::download_dir(),
            dirs::picture_dir(),
        ];

        let mut seen = HashSet::new();
        let mut watch_dirs = Vec::new();
        for dir in candidate_dirs.into_iter().flatten() {
            if dir.exists() {
                let s = dir.to_string_lossy().into_owned();
                if seen.insert(s.clone()) {
                    watch_dirs.push(s);
                }
            }
        }

        let excluded_dirs = [
            "node_modules",
            ".git",
            "target",
            "AppData",
            "$RECYCLE.BIN",
            "System Volume Information",
            "Windows",
            "Program Files",
            ".cache",
            ".venv",
            "venv",
            "dist",
            "build",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let excluded_extensions = [
            "exe", "dll", "so", "dylib", "bin", "iso", "zip", "rar", "7z", "tar", "gz", "mp4",
            "mkv", "avi", "mov", "mp3", "wav", "flac", "pdb", "obj", "class", "pyc",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        Self {
            watch_dirs,
            excluded_dirs,
            excluded_extensions,
            max_text_file_bytes: DEFAULT_MAX_TEXT_FILE_BYTES,
            max_ocr_file_bytes: DEFAULT_MAX_OCR_FILE_BYTES,
            shortcut: "Alt+Space".to_string(),
            ocr_concurrency: 1,
            language: "en".to_string(),
        }
    }
}

impl AppConfig {
    pub fn load_or_default(path: &Path) -> AppResult<Self> {
        if !path.exists() {
            let cfg = Self::default();
            cfg.save(path)?;
            return Ok(cfg);
        }

        let raw = fs::read_to_string(path)?;
        let mut cfg = serde_json::from_str::<Self>(&raw).map_err(|e| {
            AppError::Config(format!(
                "Failed to parse configuration at {}: {e}",
                path.display()
            ))
        })?;
        cfg.language = normalize_language(&cfg.language);
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> AppResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::Config(format!("Failed to serialize configuration: {e}")))?;
        fs::write(path, json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn load_or_default_creates_and_reloads_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("config.json");

        let created = AppConfig::load_or_default(&path).unwrap();
        assert!(path.exists());
        assert_eq!(created.max_text_file_bytes, DEFAULT_MAX_TEXT_FILE_BYTES);
        assert_eq!(created.max_ocr_file_bytes, DEFAULT_MAX_OCR_FILE_BYTES);
        assert_eq!(created.shortcut, "Alt+Space");
        assert_eq!(created.ocr_concurrency, 1);
        assert_eq!(created.language, "en");

        let mut updated = created.clone();
        updated.shortcut = "Ctrl+Space".to_string();
        updated.ocr_concurrency = 2;
        updated.language = "es".to_string();
        updated.save(&path).unwrap();

        let reloaded = AppConfig::load_or_default(&path).unwrap();
        assert_eq!(reloaded, updated);
    }

    #[test]
    fn normalize_language_defaults_to_english() {
        assert_eq!(normalize_language("en"), "en");
        assert_eq!(normalize_language("EN"), "en");
        assert_eq!(normalize_language(""), "en");
        assert_eq!(normalize_language("fr"), "en");
        assert_eq!(normalize_language("es"), "es");
        assert_eq!(normalize_language("ES"), "es");
        assert_eq!(normalize_language(" es "), "es");
    }

    #[test]
    fn invalid_json_returns_config_error() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad.json");
        fs::write(&path, "{ not valid json").unwrap();

        let err = AppConfig::load_or_default(&path).unwrap_err();
        assert_eq!(err.kind(), "config");
    }
}
