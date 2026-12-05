//! DOCX content extractor backed by `zip` and `quick-xml`.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::{AppError, AppResult};
use crate::extractors::{truncate_to_max_chars, ExtractionOutcome, MAX_INDEXED_CHARS};

/// Extracts text content from `word/document.xml` inside a `.docx` archive.
pub fn extract_docx_file(path: &Path, max_bytes: u64) -> AppResult<ExtractionOutcome> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > max_bytes {
        return Ok(ExtractionOutcome::SkipMetadataOnly);
    }

    let file = File::open(path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|err| {
        AppError::Extraction(format!(
            "Failed to open DOCX archive {}: {err}",
            path.display()
        ))
    })?;

    let entry = archive.by_name("word/document.xml").map_err(|err| {
        AppError::Extraction(format!(
            "Missing or unreadable word/document.xml in {}: {err}",
            path.display()
        ))
    })?;

    let mut xml_bytes = Vec::new();
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut xml_bytes)?;

    if (xml_bytes.len() as u64) > max_bytes {
        return Err(AppError::Extraction(
            "DOCX XML exceeds maximum allowed decompressed size".into(),
        ));
    }

    let raw_text = parse_document_xml(&xml_bytes, path)?;
    let normalized = clean_docx_text(&raw_text);

    Ok(ExtractionOutcome::Text(truncate_to_max_chars(
        &normalized,
        MAX_INDEXED_CHARS,
    )))
}

fn parse_document_xml(xml_bytes: &[u8], path: &Path) -> AppResult<String> {
    let mut reader = Reader::from_reader(xml_bytes);
    reader.config_mut().trim_text(false);

    let mut event_buf = Vec::new();
    let mut out = String::new();
    let mut in_text_run = false;

    loop {
        match reader.read_event_into(&mut event_buf) {
            Ok(Event::Start(ref e)) => match e.local_name().as_ref() {
                b"t" => in_text_run = true,
                b"tab" => out.push(' '),
                b"br" | b"cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match e.local_name().as_ref() {
                b"tab" => out.push(' '),
                b"br" | b"cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(ref e)) => match e.local_name().as_ref() {
                b"t" => in_text_run = false,
                b"p" | b"tr" => out.push('\n'),
                b"tc" => out.push(' '),
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_text_run => match e.unescape() {
                Ok(unescaped) => out.push_str(&unescaped),
                Err(_) => {
                    let fallback = String::from_utf8_lossy(e.as_ref());
                    out.push_str(&fallback);
                }
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(AppError::Extraction(format!(
                    "Failed to parse word/document.xml in {}: {err}",
                    path.display()
                )));
            }
        }
        event_buf.clear();
    }

    Ok(out)
}

fn clean_docx_text(raw: &str) -> String {
    let sanitized = if raw.contains('\0') {
        raw.replace('\0', " ")
    } else {
        raw.to_owned()
    };

    let mut out = String::with_capacity(sanitized.len());
    let mut pending_blank = false;

    for line in sanitized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !out.is_empty() {
                pending_blank = true;
            }
            continue;
        }

        if !out.is_empty() {
            out.push('\n');
            if pending_blank {
                out.push('\n');
            }
        }
        pending_blank = false;
        out.push_str(trimmed);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn write_zip_with_entries(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for (name, content) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn extract_docx_file_extracts_paragraphs_breaks_tables_accents_and_entities() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("informe.docx");
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t>Informe técnico &amp; diseño &lt;2026&gt;</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Primera línea</w:t><w:br/><w:t>Segunda línea con ñandú</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Celda Uno</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Celda Dos</w:t><w:tab/><w:t>Extra</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

        write_zip_with_entries(&path, &[("word/document.xml", xml.as_bytes())]);

        let outcome = extract_docx_file(&path, 1024 * 1024).unwrap();
        assert_eq!(
            outcome,
            ExtractionOutcome::Text(
                "Informe técnico & diseño <2026>\nPrimera línea\nSegunda línea con ñandú\nCelda Uno\nCelda Dos Extra"
                    .to_string()
            )
        );
    }

    #[test]
    fn extract_docx_file_errors_on_corrupt_bytes_and_missing_document_xml() {
        let dir = tempdir().unwrap();

        let corrupt_path = dir.path().join("corrupt.docx");
        fs::write(&corrupt_path, b"not a zip archive").unwrap();
        let err = extract_docx_file(&corrupt_path, 1024 * 1024).unwrap_err();
        assert_eq!(err.kind(), "extraction");

        let empty_zip_path = dir.path().join("missing_xml.docx");
        write_zip_with_entries(&empty_zip_path, &[("[Content_Types].xml", b"<Types/>")]);
        let err = extract_docx_file(&empty_zip_path, 1024 * 1024).unwrap_err();
        assert_eq!(err.kind(), "extraction");
    }

    #[test]
    fn extract_docx_file_skips_oversized_and_rejects_zip_bomb() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("big_xml.docx");
        let big_body = "A".repeat(4096);
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
              <w:body><w:p><w:r><w:t>{big_body}</w:t></w:r></w:p></w:body>
            </w:document>"#
        );
        write_zip_with_entries(&path, &[("word/document.xml", xml.as_bytes())]);

        // Compressed file itself is small (< 500 bytes), but decompressed XML exceeds 500 bytes.
        let err = extract_docx_file(&path, 500).unwrap_err();
        assert_eq!(err.kind(), "extraction");

        // File size exceeds max_bytes -> SkipMetadataOnly.
        assert_eq!(
            extract_docx_file(&path, 10).unwrap(),
            ExtractionOutcome::SkipMetadataOnly
        );
    }
}
