//! Plain-text and source-code content extractor.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::error::AppResult;
use crate::extractors::{truncate_to_max_chars, ExtractionOutcome, MAX_INDEXED_CHARS};

const NUL_INSPECT_BYTES: usize = 8192;

const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "rst",
    "csv",
    "tsv",
    "log",
    "json",
    "jsonl",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "xml",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "sql",
    "rs",
    "py",
    "js",
    "jsx",
    "ts",
    "tsx",
    "mjs",
    "cjs",
    "java",
    "kt",
    "kts",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "cs",
    "go",
    "rb",
    "php",
    "swift",
    "sh",
    "bash",
    "zsh",
    "ps1",
    "bat",
    "cmd",
    "tex",
    "org",
    "env",
    "gitignore",
    "editorconfig",
];

/// Returns `true` if `ext` (ignoring leading `.` and case) is in the plain-text/code allowlist.
pub fn is_text_extension(ext: &str) -> bool {
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    TEXT_EXTENSIONS.contains(&normalized.as_str())
}

/// Extracts plain text from a UTF-8 or UTF-16 (LE/BE BOM) text/source file up to `max_bytes`.
pub fn extract_text_file(path: &Path, max_bytes: u64) -> AppResult<ExtractionOutcome> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > max_bytes {
        return Ok(ExtractionOutcome::SkipMetadataOnly);
    }

    let file = File::open(path)?;
    let mut buf = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;

    if (buf.len() as u64) > max_bytes {
        return Ok(ExtractionOutcome::SkipMetadataOnly);
    }

    let decoded = if buf.starts_with(&[0xFF, 0xFE]) {
        decode_utf16(&buf[2..], true)
    } else if buf.starts_with(&[0xFE, 0xFF]) {
        decode_utf16(&buf[2..], false)
    } else {
        let inspect_len = buf.len().min(NUL_INSPECT_BYTES);
        if buf[..inspect_len].contains(&0x00) {
            return Ok(ExtractionOutcome::SkipMetadataOnly);
        }
        String::from_utf8_lossy(&buf).into_owned()
    };

    let stripped = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);
    let sanitized = if stripped.contains('\0') {
        stripped.replace('\0', " ")
    } else {
        stripped.to_owned()
    };

    Ok(ExtractionOutcome::Text(truncate_to_max_chars(
        &sanitized,
        MAX_INDEXED_CHARS,
    )))
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    let mut units: Vec<u16> = chunks
        .iter()
        .map(|&pair| {
            if little_endian {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        })
        .collect();

    if !remainder.is_empty() {
        units.push(0xFFFD);
    }

    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn is_text_extension_matches_allowlist_case_insensitively() {
        assert!(is_text_extension("txt"));
        assert!(is_text_extension(".TXT"));
        assert!(is_text_extension("rs"));
        assert!(is_text_extension(".gitignore"));
        assert!(is_text_extension("editorconfig"));
        assert!(!is_text_extension("pdf"));
        assert!(!is_text_extension("docx"));
        assert!(!is_text_extension("png"));
        assert!(!is_text_extension(""));
    }

    #[test]
    fn extract_text_file_reads_utf8_spanish_text_and_strips_bom() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("espanol.txt");
        let content = "\u{FEFF}Factura de año 2026: pingüino, camión y ñandú.";
        fs::write(&path, content.as_bytes()).unwrap();

        let result = extract_text_file(&path, 1024).unwrap();
        assert_eq!(
            result,
            ExtractionOutcome::Text("Factura de año 2026: pingüino, camión y ñandú.".to_string())
        );
    }

    #[test]
    fn extract_text_file_reads_utf16_le_and_be_bom() {
        let dir = tempdir().unwrap();
        let le_path = dir.path().join("utf16le.txt");
        let text = "Señalización técnica €";

        let mut le_bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            le_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&le_path, &le_bytes).unwrap();
        assert_eq!(
            extract_text_file(&le_path, 1024).unwrap(),
            ExtractionOutcome::Text(text.to_string())
        );

        let be_path = dir.path().join("utf16be.txt");
        let mut be_bytes = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            be_bytes.extend_from_slice(&unit.to_be_bytes());
        }
        fs::write(&be_path, &be_bytes).unwrap();
        assert_eq!(
            extract_text_file(&be_path, 1024).unwrap(),
            ExtractionOutcome::Text(text.to_string())
        );
    }

    #[test]
    fn extract_text_file_skips_binary_nul_byte_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("binary.txt");
        fs::write(&path, b"ELF\x00\x01\x02\x03not really text").unwrap();

        let result = extract_text_file(&path, 1024).unwrap();
        assert_eq!(result, ExtractionOutcome::SkipMetadataOnly);
    }

    #[test]
    fn extract_text_file_skips_oversized_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("large.log");
        fs::write(&path, vec![b'a'; 200]).unwrap();

        let result = extract_text_file(&path, 100).unwrap();
        assert_eq!(result, ExtractionOutcome::SkipMetadataOnly);
    }

    #[test]
    fn extract_text_file_truncates_at_max_indexed_chars_safely() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.txt");
        // Multi-byte UTF-8 character ('á' is 2 bytes) repeated beyond MAX_INDEXED_CHARS.
        let content = "á".repeat(MAX_INDEXED_CHARS + 25);
        fs::write(&path, content.as_bytes()).unwrap();

        let result = extract_text_file(&path, 4 * 1024 * 1024).unwrap();
        match result {
            ExtractionOutcome::Text(extracted) => {
                assert_eq!(extracted.chars().count(), MAX_INDEXED_CHARS);
                assert!(extracted.chars().all(|c| c == 'á'));
            }
            other => panic!("Expected Text outcome, got {other:?}"),
        }
    }
}
