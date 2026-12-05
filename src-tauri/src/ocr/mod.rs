//! Platform OCR integration and background OCR queue worker (Hito 4).
//!
//! Uses `Windows.Media.Ocr` on Windows and a no-op stub on non-Windows hosts.

pub mod worker;

use std::path::Path;
use std::sync::Arc;

use crate::error::AppResult;

pub trait OcrEngine: Send + Sync {
    fn extract_text(&self, path: &Path) -> AppResult<String>;
    fn is_available(&self) -> bool;
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(not(target_os = "windows"))]
mod stub;

#[cfg(target_os = "windows")]
pub use windows::{
    init_worker_thread, is_available, recognize_file, WindowsOcrEngine as PlatformOcrEngine,
};
#[cfg(not(target_os = "windows"))]
pub use stub::{
    init_worker_thread, is_available, recognize_file, StubOcrEngine as PlatformOcrEngine,
};

pub use worker::{OcrService, OcrStatus};

pub fn default_engine() -> Arc<dyn OcrEngine> {
    Arc::new(PlatformOcrEngine)
}

pub fn ocr_file(path: &Path) -> AppResult<String> {
    recognize_file(path)
}
