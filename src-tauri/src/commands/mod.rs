use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use tauri::{Manager, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_opener::OpenerExt;

use crate::config::AppConfig;
use crate::db::queries::{FilePreview, IndexStats};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::indexer::{IndexerService, IndexerStatus};
use crate::ocr::{OcrService, OcrStatus};
use crate::search::{search, SearchOptions, SearchResponse};

pub const MAX_IMAGE_PREVIEW_BYTES: u64 = 15 * 1024 * 1024;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ImagePreview {
    pub mime_type: String,
    pub data_url: String,
    pub size_bytes: u64,
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if input.is_empty() {
        return String::new();
    }

    let out_len = input.len().div_ceil(3) * 4;
    let mut out = String::with_capacity(out_len);

    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;

        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        } else {
            out.push('=');
        }
    }

    out
}

pub struct AppState {
    pub db: Database,
    pub config: RwLock<AppConfig>,
    pub config_path: PathBuf,
    pub indexer: Arc<IndexerService>,
    pub ocr: Arc<OcrService>,
}

#[tauri::command]
pub async fn search_files(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
    ext: Option<String>,
) -> AppResult<SearchResponse> {
    let db = state.db.clone();
    let options = SearchOptions {
        limit: limit.unwrap_or(30),
        ext,
    };

    tokio::task::spawn_blocking(move || search(&db, &query, options))
        .await
        .map_err(|e| AppError::Search(format!("Search task failed: {e}")))?
}

#[tauri::command]
pub async fn get_file_preview(
    state: State<'_, AppState>,
    id: i64,
    max_chars: Option<usize>,
) -> AppResult<Option<FilePreview>> {
    let db = state.db.clone();
    let limit = max_chars.unwrap_or(8000);

    tokio::task::spawn_blocking(move || db.get_file_preview(id, limit))
        .await
        .map_err(|e| {
            AppError::Db(rusqlite::Error::InvalidParameterName(format!(
                "Preview task failed: {e}"
            )))
        })?
}

#[tauri::command]
pub async fn get_index_stats(state: State<'_, AppState>) -> AppResult<IndexStats> {
    let db = state.db.clone();

    tokio::task::spawn_blocking(move || db.get_stats())
        .await
        .map_err(|e| {
            AppError::Db(rusqlite::Error::InvalidParameterName(format!(
                "Stats task failed: {e}"
            )))
        })?
}

#[tauri::command]
pub async fn get_config(state: State<'_, AppState>) -> AppResult<AppConfig> {
    let guard = state
        .config
        .read()
        .map_err(|e| AppError::LockPoisoned(format!("Config read lock poisoned: {e}")))?;
    Ok(guard.clone())
}

#[tauri::command]
pub async fn update_config(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    mut new_config: AppConfig,
) -> AppResult<AppConfig> {
    new_config.language = crate::config::normalize_language(&new_config.language);

    let config_to_save = new_config.clone();
    let config_path = state.config_path.clone();

    tokio::task::spawn_blocking(move || config_to_save.save(&config_path))
        .await
        .map_err(|e| AppError::Config(format!("Config save task failed: {e}")))??;

    let old_config = {
        let mut guard = state
            .config
            .write()
            .map_err(|e| AppError::LockPoisoned(format!("Config write lock poisoned: {e}")))?;
        let prev = guard.clone();
        *guard = new_config.clone();
        prev
    };

    let indexer_changed = new_config.watch_dirs != old_config.watch_dirs
        || new_config.excluded_dirs != old_config.excluded_dirs
        || new_config.excluded_extensions != old_config.excluded_extensions
        || new_config.max_text_file_bytes != old_config.max_text_file_bytes
        || new_config.max_ocr_file_bytes != old_config.max_ocr_file_bytes;

    if indexer_changed {
        let indexer = Arc::clone(&state.indexer);
        let reload_cfg = new_config.clone();
        tokio::task::spawn_blocking(move || indexer.reload_config(reload_cfg))
            .await
            .map_err(|e| AppError::Config(format!("Indexer reload task failed: {e}")))??;
    }

    let ocr_changed = new_config.max_ocr_file_bytes != old_config.max_ocr_file_bytes
        || new_config.ocr_concurrency != old_config.ocr_concurrency;

    if ocr_changed {
        let ocr = Arc::clone(&state.ocr);
        let ocr_cfg = new_config.clone();
        tokio::task::spawn_blocking(move || ocr.reload_config(ocr_cfg))
            .await
            .map_err(|e| AppError::Ocr(format!("OCR reload task failed: {e}")))?;
    }

    if new_config.shortcut != old_config.shortcut {
        let gs = app.global_shortcut();
        if !old_config.shortcut.is_empty() {
            let _ = gs.unregister(old_config.shortcut.as_str());
        }
        let next_shortcut = new_config.shortcut.trim();
        if !next_shortcut.is_empty() {
            if let Err(err) = gs.register(next_shortcut) {
                tracing::warn!("Failed to register global shortcut `{next_shortcut}`: {err}");
            }
        }
    }

    if new_config.language != old_config.language {
        crate::update_tray_language(&app, &new_config.language);
    }

    Ok(new_config)
}

#[tauri::command]
pub async fn trigger_rescan(state: State<'_, AppState>) -> AppResult<IndexerStatus> {
    let cfg = {
        let guard = state
            .config
            .read()
            .map_err(|e| AppError::LockPoisoned(format!("Config read lock poisoned: {e}")))?;
        guard.clone()
    };
    let indexer = Arc::clone(&state.indexer);

    tokio::task::spawn_blocking(move || indexer.trigger_rescan(cfg))
        .await
        .map_err(|e| AppError::Io(std::io::Error::other(format!("Rescan task failed: {e}"))))?
}

#[tauri::command]
pub async fn get_indexer_status(state: State<'_, AppState>) -> AppResult<IndexerStatus> {
    Ok(state.indexer.get_status())
}

#[tauri::command]
pub async fn get_ocr_status(state: State<'_, AppState>) -> AppResult<OcrStatus> {
    let ocr = Arc::clone(&state.ocr);
    tokio::task::spawn_blocking(move || ocr.get_status())
        .await
        .map_err(|e| AppError::Ocr(format!("OCR status task failed: {e}")))
}

#[tauri::command]
pub async fn pause_ocr(state: State<'_, AppState>) -> AppResult<OcrStatus> {
    let ocr = Arc::clone(&state.ocr);
    tokio::task::spawn_blocking(move || ocr.pause())
        .await
        .map_err(|e| AppError::Ocr(format!("OCR pause task failed: {e}")))
}

#[tauri::command]
pub async fn resume_ocr(state: State<'_, AppState>) -> AppResult<OcrStatus> {
    let ocr = Arc::clone(&state.ocr);
    tokio::task::spawn_blocking(move || ocr.resume())
        .await
        .map_err(|e| AppError::Ocr(format!("OCR resume task failed: {e}")))
}

#[tauri::command]
pub async fn open_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: i64,
    hide_after: Option<bool>,
) -> AppResult<()> {
    let db = state.db.clone();
    let rec = tokio::task::spawn_blocking(move || db.get_file_by_id(id))
        .await
        .map_err(|e| {
            AppError::Db(rusqlite::Error::InvalidParameterName(format!(
                "Open file lookup task failed: {e}"
            )))
        })??
        .ok_or_else(|| AppError::NotFound(format!("File id {id} not found")))?;

    if !Path::new(&rec.path).exists() {
        return Err(AppError::NotFound(format!(
            "File path does not exist: {}",
            rec.path
        )));
    }

    app.opener()
        .open_path(&rec.path, None::<&str>)
        .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;

    if hide_after.unwrap_or(true) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn reveal_in_folder(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: i64,
) -> AppResult<()> {
    let db = state.db.clone();
    let rec = tokio::task::spawn_blocking(move || db.get_file_by_id(id))
        .await
        .map_err(|e| {
            AppError::Db(rusqlite::Error::InvalidParameterName(format!(
                "Reveal file lookup task failed: {e}"
            )))
        })??
        .ok_or_else(|| AppError::NotFound(format!("File id {id} not found")))?;

    if !Path::new(&rec.path).exists() {
        return Err(AppError::NotFound(format!(
            "File path does not exist: {}",
            rec.path
        )));
    }

    app.opener()
        .reveal_item_in_dir(&rec.path)
        .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;

    Ok(())
}

#[tauri::command]
pub async fn read_image_preview(
    state: State<'_, AppState>,
    id: i64,
) -> AppResult<Option<ImagePreview>> {
    let db = state.db.clone();
    let Some(rec) = tokio::task::spawn_blocking(move || db.get_file_by_id(id))
        .await
        .map_err(|e| {
            AppError::Db(rusqlite::Error::InvalidParameterName(format!(
                "Image preview lookup task failed: {e}"
            )))
        })??
    else {
        return Ok(None);
    };

    let mime = match rec.ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => return Ok(None),
    };

    let path = rec.path;
    let preview = tokio::task::spawn_blocking(move || -> Option<ImagePreview> {
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_IMAGE_PREVIEW_BYTES {
            return None;
        }

        let file = std::fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_IMAGE_PREVIEW_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;

        if bytes.len() as u64 > MAX_IMAGE_PREVIEW_BYTES {
            return None;
        }

        let b64 = encode_base64(&bytes);
        Some(ImagePreview {
            mime_type: mime.to_string(),
            data_url: format!("data:{mime};base64,{b64}"),
            size_bytes: bytes.len() as u64,
        })
    })
    .await
    .map_err(|e| {
        AppError::Io(std::io::Error::other(format!(
            "Image preview read task failed: {e}"
        )))
    })?;

    Ok(preview)
}

#[tauri::command]
pub async fn hide_window(app: tauri::AppHandle) -> AppResult<()> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    Ok(())
}

#[tauri::command]
pub async fn quit_app(app: tauri::AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let indexer = Arc::clone(&state.indexer);
    let ocr = Arc::clone(&state.ocr);

    let _ = tokio::task::spawn_blocking(move || {
        indexer.stop();
        ocr.stop();
    })
    .await;

    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::encode_base64;

    #[test]
    fn encode_base64_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(&[0x00, 0xFF, 0x80, 0x7F]), "AP+Afw==");
    }
}
