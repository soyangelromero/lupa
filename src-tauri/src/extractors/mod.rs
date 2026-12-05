//! Native content extractors (Hito 3).
//!
//! Responsible for extracting Layer 2 native text from plain-text/code files,
//! PDFs (`pdf-extract`), and Office Open XML documents (`zip` + `quick-xml`).

pub mod docx;
pub mod pdf;
pub mod text;

use std::path::Path;

use crate::config::AppConfig;
use crate::error::AppResult;

/// Maximum number of Unicode scalar values indexed per file.
pub const MAX_INDEXED_CHARS: usize = 500_000;

/// Image extensions routed to OCR rather than native text extraction.
pub const OCR_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "gif",
];

/// High-level extraction category derived from a file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    NativeText,
    Pdf,
    Docx,
    OcrImage,
    MetadataOnly,
}

/// Outcome of attempting native extraction on a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractionOutcome {
    Text(String),
    NeedsOcr,
    SkipMetadataOnly,
}

/// Classifies a file extension (case-insensitive, ignoring leading `.`).
pub fn classify_extension(ext: &str) -> FileKind {
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    match normalized.as_str() {
        "pdf" => FileKind::Pdf,
        "docx" => FileKind::Docx,
        other if OCR_IMAGE_EXTENSIONS.contains(&other) => FileKind::OcrImage,
        other if text::is_text_extension(other) => FileKind::NativeText,
        _ => FileKind::MetadataOnly,
    }
}

/// Truncates `text` to at most `max_chars` Unicode characters on a valid UTF-8 boundary.
pub fn truncate_to_max_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => text[..idx].to_owned(),
        None => text.to_owned(),
    }
}

/// Dispatches extraction for `path` based on its extension, size, and configuration limits.
pub fn extract_file(
    path: &Path,
    ext: &str,
    size_bytes: u64,
    config: &AppConfig,
) -> AppResult<ExtractionOutcome> {
    match classify_extension(ext) {
        FileKind::NativeText => text::extract_text_file(path, config.max_text_file_bytes),
        FileKind::Pdf => pdf::extract_pdf_file(path, config.max_text_file_bytes),
        FileKind::Docx => docx::extract_docx_file(path, config.max_text_file_bytes),
        FileKind::OcrImage => {
            if size_bytes <= config.max_ocr_file_bytes {
                Ok(ExtractionOutcome::NeedsOcr)
            } else {
                Ok(ExtractionOutcome::SkipMetadataOnly)
            }
        }
        FileKind::MetadataOnly => Ok(ExtractionOutcome::SkipMetadataOnly),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn classify_extension_handles_case_dots_and_all_kinds() {
        assert_eq!(classify_extension("pdf"), FileKind::Pdf);
        assert_eq!(classify_extension(".PDF"), FileKind::Pdf);
        assert_eq!(classify_extension("docx"), FileKind::Docx);
        assert_eq!(classify_extension(".DocX"), FileKind::Docx);

        for img in ["png", ".JPG", "jpeg", "webp", "bmp", "tif", "TIFF", "gif"] {
            assert_eq!(classify_extension(img), FileKind::OcrImage);
        }

        for txt in ["txt", ".RS", "md", "json", "gitignore", "py", "tsx"] {
            assert_eq!(classify_extension(txt), FileKind::NativeText);
        }

        for other in ["", ".", "exe", "mp4", "xlsx", "pptx", "bin"] {
            assert_eq!(classify_extension(other), FileKind::MetadataOnly);
        }
    }

    #[test]
    fn truncate_to_max_chars_respects_utf8_boundaries() {
        let sample = "Café, niño 🔍📄✨!";
        assert_eq!(truncate_to_max_chars(sample, 0), "");
        assert_eq!(truncate_to_max_chars(sample, 4), "Café");
        assert_eq!(truncate_to_max_chars(sample, 10), "Café, niño");
        assert_eq!(truncate_to_max_chars(sample, 12), "Café, niño 🔍");
        assert_eq!(truncate_to_max_chars(sample, 13), "Café, niño 🔍📄");
        assert_eq!(truncate_to_max_chars(sample, 100), sample);
    }

    #[test]
    fn extract_file_dispatches_across_variants() {
        let dir = tempdir().unwrap();
        let config = AppConfig {
            max_text_file_bytes: 1024 * 1024,
            max_ocr_file_bytes: 1024,
            ..AppConfig::default()
        };

        // Native text
        let txt_path = dir.path().join("nota.md");
        fs::write(&txt_path, "Contenido en español: acción y pingüino").unwrap();
        let outcome = extract_file(&txt_path, "md", 40, &config).unwrap();
        assert_eq!(
            outcome,
            ExtractionOutcome::Text("Contenido en español: acción y pingüino".to_string())
        );

        // OCR image within limit and over limit
        let img_path = dir.path().join("scan.png");
        fs::write(&img_path, b"fake-png").unwrap();
        assert_eq!(
            extract_file(&img_path, ".PNG", 512, &config).unwrap(),
            ExtractionOutcome::NeedsOcr
        );
        assert_eq!(
            extract_file(&img_path, "png", 2048, &config).unwrap(),
            ExtractionOutcome::SkipMetadataOnly
        );

        // Metadata-only
        let bin_path = dir.path().join("archive.zip");
        fs::write(&bin_path, b"PK").unwrap();
        assert_eq!(
            extract_file(&bin_path, "zip", 2, &config).unwrap(),
            ExtractionOutcome::SkipMetadataOnly
        );

        // DOCX dispatch
        let docx_path = dir.path().join("doc.docx");
        {
            let file = fs::File::create(&docx_path).unwrap();
            let mut zip = ZipWriter::new(file);
            zip.start_file("word/document.xml", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
                <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                  <w:body><w:p><w:r><w:t>Hola DOCX</w:t></w:r></w:p></w:body>
                </w:document>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(
            extract_file(&docx_path, "docx", 200, &config).unwrap(),
            ExtractionOutcome::Text("Hola DOCX".to_string())
        );

        // PDF dispatch (blank PDF -> NeedsOcr)
        let pdf_path = dir.path().join("blank.pdf");
        let blank_pdf = pdf::tests::build_minimal_pdf("");
        fs::write(&pdf_path, &blank_pdf).unwrap();
        assert_eq!(
            extract_file(&pdf_path, "pdf", blank_pdf.len() as u64, &config).unwrap(),
            ExtractionOutcome::NeedsOcr
        );
    }
}
