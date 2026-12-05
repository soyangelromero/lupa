use std::path::Path;

use windows::core::{Interface, HSTRING};
use windows::Data::Pdf::PdfDocument;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Media::Ocr::OcrEngine as WinOcrEngine;
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Storage::{FileAccessMode, StorageFile};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::error::{AppError, AppResult};
use crate::ocr::OcrEngine;

/// Maximum number of PDF pages rendered and OCR-processed per document.
pub const MAX_OCR_PDF_PAGES: u32 = 30;

#[derive(Debug, Default)]
pub struct WindowsOcrEngine;

impl OcrEngine for WindowsOcrEngine {
    fn extract_text(&self, path: &Path) -> AppResult<String> {
        recognize_file(path)
    }

    fn is_available(&self) -> bool {
        is_available()
    }
}

/// Initializes COM in multi-threaded apartment mode and lowers CPU priority on the OCR worker thread.
pub fn init_worker_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn create_ocr_engine() -> AppResult<WinOcrEngine> {
    if let Ok(engine) = WinOcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }

    if let Ok(langs) = WinOcrEngine::AvailableRecognizerLanguages() {
        if let Ok(count) = langs.Size() {
            for i in 0..count {
                if let Ok(lang) = langs.GetAt(i) {
                    if let Ok(engine) = WinOcrEngine::TryCreateFromLanguage(&lang) {
                        return Ok(engine);
                    }
                }
            }
        }
    }

    Err(AppError::Ocr(
        "No Windows OCR recognizer language packs are installed".to_string(),
    ))
}

pub fn is_available() -> bool {
    create_ocr_engine().is_ok()
}

fn open_storage_file(path: &Path) -> AppResult<StorageFile> {
    let abs = std::fs::canonicalize(path)?;
    let path_str = abs
        .to_str()
        .ok_or_else(|| AppError::Ocr("Path is not valid UTF-8".to_string()))?;
    // Strip Windows extended-length prefix if present before passing to StorageFile.
    let clean_path = path_str.strip_prefix(r"\\?\").unwrap_or(path_str);

    let hpath = HSTRING::from(clean_path);
    StorageFile::GetFileFromPathAsync(&hpath)
        .map_err(|e| AppError::Ocr(format!("GetFileFromPathAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("Failed to open StorageFile: {e}")))
}

fn recognize_stream(engine: &WinOcrEngine, stream: &IRandomAccessStream) -> AppResult<String> {
    let decoder = BitmapDecoder::CreateAsync(stream)
        .map_err(|e| AppError::Ocr(format!("BitmapDecoder::CreateAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("Failed to create BitmapDecoder: {e}")))?;

    let width = decoder
        .PixelWidth()
        .map_err(|e| AppError::Ocr(format!("Failed to read image width: {e}")))?;
    let height = decoder
        .PixelHeight()
        .map_err(|e| AppError::Ocr(format!("Failed to read image height: {e}")))?;

    let max_dim = WinOcrEngine::MaxImageDimension().unwrap_or(2600).max(1);
    let transform = BitmapTransform::new()
        .map_err(|e| AppError::Ocr(format!("Failed to create BitmapTransform: {e}")))?;

    if width > max_dim || height > max_dim {
        let max_src = width.max(height).max(1) as f64;
        let scale = (max_dim as f64) / max_src;
        let scaled_w = ((width as f64 * scale).round() as u32).clamp(1, max_dim);
        let scaled_h = ((height as f64 * scale).round() as u32).clamp(1, max_dim);
        transform
            .SetScaledWidth(scaled_w)
            .map_err(|e| AppError::Ocr(format!("SetScaledWidth failed: {e}")))?;
        transform
            .SetScaledHeight(scaled_h)
            .map_err(|e| AppError::Ocr(format!("SetScaledHeight failed: {e}")))?;
    }

    let bitmap = decoder
        .GetSoftwareBitmapTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .map_err(|e| AppError::Ocr(format!("GetSoftwareBitmapTransformedAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("Failed to decode SoftwareBitmap: {e}")))?;

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| AppError::Ocr(format!("RecognizeAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("OCR recognition failed: {e}")))?;

    let lines = result
        .Lines()
        .map_err(|e| AppError::Ocr(format!("Failed to read OCR lines: {e}")))?;
    let line_count = lines
        .Size()
        .map_err(|e| AppError::Ocr(format!("Failed to read OCR line count: {e}")))?;

    let mut collected = Vec::with_capacity(line_count as usize);
    for i in 0..line_count {
        let line = lines
            .GetAt(i)
            .map_err(|e| AppError::Ocr(format!("Failed to read OCR line {i}: {e}")))?;
        let line_text = line
            .Text()
            .map_err(|e| AppError::Ocr(format!("Failed to read OCR line text: {e}")))?
            .to_string_lossy();
        let trimmed = line_text.trim();
        if !trimmed.is_empty() {
            collected.push(trimmed.to_owned());
        }
    }

    if !collected.is_empty() {
        return Ok(collected.join("\n"));
    }

    let text = result
        .Text()
        .map_err(|e| AppError::Ocr(format!("Failed to read OCR text: {e}")))?;
    Ok(text.to_string_lossy())
}

pub fn recognize_image(path: &Path) -> AppResult<String> {
    let file = open_storage_file(path)?;
    let stream = file
        .OpenAsync(FileAccessMode::Read)
        .map_err(|e| AppError::Ocr(format!("OpenAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("Failed to open image stream: {e}")))?;

    let engine = create_ocr_engine()?;
    recognize_stream(&engine, &stream)
}

pub fn recognize_pdf(path: &Path) -> AppResult<String> {
    let file = open_storage_file(path)?;
    let engine = create_ocr_engine()?;

    let doc = PdfDocument::LoadFromFileAsync(&file)
        .map_err(|e| AppError::Ocr(format!("PdfDocument::LoadFromFileAsync failed: {e}")))?
        .get()
        .map_err(|e| AppError::Ocr(format!("Failed to load PDF document for OCR: {e}")))?;

    let page_count = doc
        .PageCount()
        .map_err(|e| AppError::Ocr(format!("Failed to read PDF page count: {e}")))?
        .min(MAX_OCR_PDF_PAGES);

    let mut out = String::new();
    for page_idx in 0..page_count {
        let page = doc
            .GetPage(page_idx)
            .map_err(|e| AppError::Ocr(format!("Failed to load PDF page {page_idx}: {e}")))?;
        let mem_stream = InMemoryRandomAccessStream::new().map_err(|e| {
            AppError::Ocr(format!("Failed to create InMemoryRandomAccessStream: {e}"))
        })?;
        page.RenderToStreamAsync(&mem_stream)
            .map_err(|e| AppError::Ocr(format!("RenderToStreamAsync failed: {e}")))?
            .get()
            .map_err(|e| AppError::Ocr(format!("Failed to render PDF page {page_idx}: {e}")))?;
        mem_stream
            .Seek(0)
            .map_err(|e| AppError::Ocr(format!("Failed to seek PDF page stream: {e}")))?;

        let rstream: IRandomAccessStream = mem_stream
            .cast()
            .map_err(|e| AppError::Ocr(format!("Failed to cast PDF page stream: {e}")))?;

        let page_text = recognize_stream(&engine, &rstream)?;
        let trimmed = page_text.trim();
        if !trimmed.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(trimmed);
            if out.chars().count() >= crate::extractors::MAX_INDEXED_CHARS {
                break;
            }
        }
    }

    Ok(crate::extractors::truncate_to_max_chars(
        &out,
        crate::extractors::MAX_INDEXED_CHARS,
    ))
}

pub fn recognize_file(path: &Path) -> AppResult<String> {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        recognize_pdf(path)
    } else {
        recognize_image(path)
    }
}
