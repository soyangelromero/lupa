//! Extracción de texto. Cada formato tiene su módulo; aquí se decide cuál usar.

mod markup;
pub mod pdf;
mod rtf;

use std::borrow::Cow;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::kind::Reader;
use crate::text::{tidy, truncate_chars};

/// Tope de caracteres por archivo: mantiene el índice manejable.
pub const MAX_CHARS: usize = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Text(String),
    /// PDF con páginas sin texto. Lleva lo que sí se pudo leer.
    NeedsOcr(String),
    /// No hay texto que sacar (demasiado grande, binario...).
    NameOnly,
}

/// Lee el texto de cualquier formato menos PDF e imágenes, que pasan por un
/// proceso aparte y por el OCR.
pub fn extract(path: &Path, ext: &str, reader: Reader, max_bytes: u64) -> Result<Outcome> {
    if std::fs::metadata(path)?.len() > max_bytes {
        return Ok(Outcome::NameOnly);
    }
    let text = match reader {
        Reader::Plain => match decode(&read_limited(File::open(path)?, max_bytes)?) {
            Some(text) => text.replace('\0', " "),
            None => return Ok(Outcome::NameOnly),
        },
        Reader::Html => match decode(&read_limited(File::open(path)?, max_bytes)?) {
            Some(text) => tidy(&markup::strip(&text, markup::HTML)),
            None => return Ok(Outcome::NameOnly),
        },
        Reader::Rtf => tidy(&rtf::strip(&read_limited(File::open(path)?, max_bytes)?)),
        Reader::ZippedXml => tidy(&zipped(path, ext, max_bytes)?),
        Reader::Spreadsheet => spreadsheet(path)?,
        Reader::Pdf | Reader::Ocr | Reader::None => return Ok(Outcome::NameOnly),
    };
    Ok(Outcome::Text(truncate_chars(text, MAX_CHARS)))
}

fn read_limited(source: impl Read, max_bytes: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    source.take(max_bytes).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Adivina la codificación. `None` si el contenido parece binario.
fn decode(bytes: &[u8]) -> Option<String> {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return Some(encoding.decode(bytes).0.into_owned());
    }
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        // Muchos documentos antiguos en español están en Windows-1252; leerlos
        // como UTF-8 estropearía cada tilde.
        Err(_) => Some(encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()),
    }
}

fn zipped(path: &Path, ext: &str, max_bytes: u64) -> Result<String> {
    let mut archive = zip::ZipArchive::new(File::open(path)?).context("contenedor dañado")?;

    let mut parts: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| match ext {
            "docx" | "docm" | "dotx" => {
                name == "word/document.xml"
                    || [
                        "word/header",
                        "word/footer",
                        "word/footnotes",
                        "word/endnotes",
                        "word/comments",
                    ]
                    .iter()
                    .any(|p| name.starts_with(p) && name.ends_with(".xml"))
            }
            "pptx" | "pptm" | "ppsx" => {
                (name.starts_with("ppt/slides/slide") || name.starts_with("ppt/notesSlides/"))
                    && name.ends_with(".xml")
            }
            "odt" | "ott" | "odp" => name == "content.xml",
            "epub" => [".xhtml", ".html", ".htm"].iter().any(|e| name.ends_with(e)),
            _ => false,
        })
        .map(Cow::into_owned)
        .collect();
    if parts.is_empty() {
        bail!("el contenedor no tiene el documento esperado");
    }
    // El cuerpo va primero y lo demás en orden natural: slide2 antes que slide10.
    parts.sort_by_key(|name| {
        let digits: String = name.chars().filter(char::is_ascii_digit).collect();
        (name != "word/document.xml", digits.parse::<u64>().unwrap_or(0), name.clone())
    });

    let rules = match ext {
        "epub" => markup::HTML,
        "odt" | "ott" | "odp" => markup::ODF,
        _ => markup::OOXML,
    };
    let mut out = String::new();
    // El tope es sobre lo descomprimido, y en total: evita bombas ZIP.
    let mut budget = max_bytes.saturating_mul(4);
    for name in parts {
        if budget == 0 || out.len() > MAX_CHARS * 4 {
            break;
        }
        let bytes = read_limited(archive.by_name(&name)?, budget)?;
        budget -= bytes.len() as u64;
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&markup::strip(&String::from_utf8_lossy(&bytes), rules));
    }
    Ok(out)
}

fn spreadsheet(path: &Path) -> Result<String> {
    use calamine::{Data, Reader as _};

    let mut book = calamine::open_workbook_auto(path)?;
    let mut out = String::new();
    for name in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&name) else {
            continue;
        };
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&name);
        out.push('\n');
        for row in range.rows() {
            let line = row
                .iter()
                .map(|cell| match cell {
                    Data::Empty => String::new(),
                    other => other.to_string(),
                })
                .filter(|cell| !cell.is_empty())
                .collect::<Vec<_>>()
                .join("  ");
            if !line.is_empty() {
                out.push_str(&line);
                out.push('\n');
            }
            if out.len() > MAX_CHARS {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn text_of(path: &Path, ext: &str) -> Outcome {
        extract(path, ext, crate::kind::classify(ext).1, 10_000_000).unwrap()
    }

    fn zip_with(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn decodes_common_encodings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        for bytes in [
            "camión".as_bytes().to_vec(),
            b"cami\xf3n".to_vec(),
            [
                &[0xff, 0xfe][..],
                &"camión".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(),
            ]
            .concat(),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(text_of(&path, "txt"), Outcome::Text("camión".into()));
        }
        std::fs::write(&path, b"\x7fELF\0\0\0").unwrap();
        assert_eq!(text_of(&path, "txt"), Outcome::NameOnly);
    }

    #[test]
    fn reads_word_with_entities_and_headers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        zip_with(
            &path,
            &[
                ("word/header1.xml", "<w:hdr><w:p><w:t>Membrete</w:t></w:p></w:hdr>"),
                (
                    "word/document.xml",
                    "<?xml version=\"1.0\"?><w:p><w:r><w:t>P&amp;G </w:t></w:r><w:r><w:t>a&#241;o</w:t></w:r></w:p><w:p><w:t>dos</w:t></w:p>",
                ),
            ],
        );
        assert_eq!(text_of(&path, "docx"), Outcome::Text("P&G año\ndos\n\nMembrete".into()));
    }

    #[test]
    fn slides_follow_numeric_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pptx");
        zip_with(
            &path,
            &[
                ("ppt/slides/slide10.xml", "<a:p><a:t>diez</a:t></a:p>"),
                ("ppt/slides/slide2.xml", "<a:p><a:t>dos</a:t></a:p>"),
            ],
        );
        assert_eq!(text_of(&path, "pptx"), Outcome::Text("dos\n\ndiez".into()));
    }

    #[test]
    fn broken_container_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        std::fs::write(&path, "no soy un zip").unwrap();
        assert!(extract(&path, "docx", Reader::ZippedXml, 1000).is_err());
    }

    #[test]
    fn respects_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "x".repeat(100)).unwrap();
        assert_eq!(extract(&path, "txt", Reader::Plain, 50).unwrap(), Outcome::NameOnly);
    }
}
