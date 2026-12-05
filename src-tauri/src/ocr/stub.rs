use std::path::Path;

use crate::error::{AppError, AppResult};
use crate::ocr::OcrEngine;

#[derive(Debug, Default)]
pub struct StubOcrEngine;

impl OcrEngine for StubOcrEngine {
    fn extract_text(&self, path: &Path) -> AppResult<String> {
        recognize_file(path)
    }

    fn is_available(&self) -> bool {
        is_available()
    }
}

pub fn init_worker_thread() {}

pub fn is_available() -> bool {
    false
}

pub fn recognize_file(path: &Path) -> AppResult<String> {
    Err(AppError::Ocr(format!(
        "OCR is not supported on this platform (requested for {})",
        path.display()
    )))
}
