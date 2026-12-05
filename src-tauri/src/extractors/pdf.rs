//! PDF content extractor backed by `pdf-extract`.

use std::fs::{self, File};
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use crate::error::{AppError, AppResult};
use crate::extractors::{truncate_to_max_chars, ExtractionOutcome, MAX_INDEXED_CHARS};

/// Minimum alphanumeric characters required to consider a PDF natively text-backed.
/// Below this threshold, the PDF is treated as scanned/image-only and routed to OCR.
pub const MIN_SCANNED_PDF_ALNUM_CHARS: usize = 20;

/// Extracts embedded text from a PDF file up to `max_bytes`.
pub fn extract_pdf_file(path: &Path, max_bytes: u64) -> AppResult<ExtractionOutcome> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > max_bytes {
        return Ok(ExtractionOutcome::SkipMetadataOnly);
    }

    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;

    if (bytes.len() as u64) > max_bytes {
        return Ok(ExtractionOutcome::SkipMetadataOnly);
    }

    let parsed = catch_unwind(AssertUnwindSafe(|| pdf_extract::extract_text_from_mem(&bytes)));
    let raw_text = match parsed {
        Err(_) => {
            return Err(AppError::Extraction(format!(
                "PDF parser panicked on {}",
                path.display()
            )));
        }
        Ok(Err(err)) => {
            return Err(AppError::Extraction(format!(
                "Failed to extract PDF {}: {err}",
                path.display()
            )));
        }
        Ok(Ok(text)) => text,
    };

    let alnum_count = raw_text.chars().filter(|ch| ch.is_alphanumeric()).count();
    if alnum_count < MIN_SCANNED_PDF_ALNUM_CHARS {
        return Ok(ExtractionOutcome::NeedsOcr);
    }

    let normalized = normalize_pdf_text(&raw_text);
    Ok(ExtractionOutcome::Text(truncate_to_max_chars(
        &normalized,
        MAX_INDEXED_CHARS,
    )))
}

fn normalize_pdf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_blank = false;

    let sanitized = if raw.contains('\0') {
        raw.replace('\0', " ")
    } else {
        raw.to_owned()
    };

    for line in sanitized.lines() {
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else {
            if !out.is_empty() {
                pending_blank = true;
            }
            continue;
        };

        if !out.is_empty() {
            out.push('\n');
            if pending_blank {
                out.push('\n');
            }
        }
        pending_blank = false;

        out.push_str(first);
        for word in words {
            out.push(' ');
            out.push_str(word);
        }
    }

    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fmt::Write as _;
    use tempfile::tempdir;

    /// Synthesizes a valid minimal PDF 1.4 document in memory with accurate `xref` byte offsets.
    pub(crate) fn build_minimal_pdf(text: &str) -> Vec<u8> {
        let stream_body = if text.is_empty() {
            String::new()
        } else {
            let escaped = text
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            format!("BT /F1 12 Tf 72 720 Td ({escaped}) Tj ET")
        };

        let obj1 = "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
        let obj2 = "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
        let obj3 = "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n";
        let obj4 = "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>\nendobj\n";
        let obj5 = format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            stream_body.len(),
            stream_body
        );

        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");

        let mut offsets = Vec::with_capacity(5);
        for obj in [obj1, obj2, obj3, obj4, obj5.as_str()] {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj.as_bytes());
        }

        let xref_offset = pdf.len();
        let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(xref, "{offset:010} 00000 n ");
        }
        pdf.extend_from_slice(xref.as_bytes());

        let trailer = format!(
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        );
        pdf.extend_from_slice(trailer.as_bytes());
        pdf
    }

    #[test]
    fn extract_pdf_file_extracts_embedded_text() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("factura.pdf");
        let pdf_bytes = build_minimal_pdf("Factura tecnica 2026 para cliente Acme");
        fs::write(&path, &pdf_bytes).unwrap();

        let result = extract_pdf_file(&path, 1024 * 1024).unwrap();
        match result {
            ExtractionOutcome::Text(text) => {
                assert!(
                    text.contains("Factura"),
                    "Expected extracted PDF text to contain 'Factura', got: {text:?}"
                );
                assert!(text.contains("Acme"));
            }
            other => panic!("Expected ExtractionOutcome::Text, got {other:?}"),
        }
    }

    #[test]
    fn extract_pdf_file_flags_blank_pdf_for_ocr() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("scanned.pdf");
        let pdf_bytes = build_minimal_pdf("");
        fs::write(&path, &pdf_bytes).unwrap();

        let result = extract_pdf_file(&path, 1024 * 1024).unwrap();
        assert_eq!(result, ExtractionOutcome::NeedsOcr);
    }

    #[test]
    fn extract_pdf_file_returns_extraction_error_on_corrupt_bytes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("corrupt.pdf");
        fs::write(&path, b"not a valid pdf at all \x00\xFF\xFE random bytes").unwrap();

        let err = extract_pdf_file(&path, 1024 * 1024).unwrap_err();
        assert_eq!(err.kind(), "extraction");
    }

    #[test]
    fn extract_pdf_file_skips_oversized_pdf() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("oversized.pdf");
        let pdf_bytes = build_minimal_pdf("Factura tecnica 2026 para cliente Acme");
        fs::write(&path, &pdf_bytes).unwrap();

        let result = extract_pdf_file(&path, 16).unwrap();
        assert_eq!(result, ExtractionOutcome::SkipMetadataOnly);
    }
}
