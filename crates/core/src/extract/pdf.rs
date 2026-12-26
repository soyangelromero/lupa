//! PDF: texto por páginas y dibujo de páginas a imagen.
//!
//! Las funciones `*_here` hacen el trabajo; las demás lo delegan en un proceso
//! ayudante con tiempo límite. Ver [`crate::process`].

use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, RgbaImage};

use super::{MAX_CHARS, Outcome};
use crate::process;
use crate::text::{tidy, truncate_chars};

pub const EXTRACT_COMMAND: &str = "__pdf-text";
pub const RENDER_COMMAND: &str = "__pdf-page";

/// Con menos letras que estas, una página se considera escaneada.
const MIN_LETTERS: usize = 16;

/// Lado mayor de una página dibujada, en píxeles.
const MAX_SIDE: f32 = 4000.0;

/// Ejecutable que entiende los comandos ayudantes. `None` trabaja en este
/// mismo proceso, que es lo que hacen las pruebas.
pub type Helper = Option<PathBuf>;

pub fn extract(helper: &Helper, path: &Path) -> Result<Outcome> {
    let text = match helper {
        Some(exe) => {
            let mut cmd = Command::new(exe);
            cmd.arg(EXTRACT_COMMAND).arg(path);
            String::from_utf8(process::run(cmd, None, Duration::from_secs(90))?)?
        }
        None => extract_here(path)?,
    };
    let scanned = pages_without_text(&text).next().is_some();
    Ok(if scanned { Outcome::NeedsOcr(text) } else { Outcome::Text(text) })
}

/// Texto de todas las páginas, separadas por `\f`.
pub fn extract_here(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let pages = catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(&bytes));
    let text = match pages {
        Ok(Ok(pages)) if !pages.is_empty() => pages.join("\u{c}"),
        // El lector de texto no pudo, pero quizá sí se pueda dibujar: se
        // devuelven páginas vacías y que lo intente el OCR.
        _ => {
            let pdf = load(bytes)?;
            "\u{c}".repeat(pdf.pages().len().saturating_sub(1))
        }
    };
    Ok(truncate_chars(tidy(&text), MAX_CHARS))
}

/// Índices, desde 0, de las páginas que necesitan OCR.
pub fn pages_without_text(text: &str) -> impl Iterator<Item = usize> {
    text.split('\u{c}')
        .enumerate()
        .filter(|(_, page)| page.chars().filter(|c| c.is_alphanumeric()).count() < MIN_LETTERS)
        .map(|(i, _)| i)
}

/// Dibuja la página `page` (desde 0) con `width` píxeles de ancho.
pub fn render(helper: &Helper, path: &Path, page: usize, width: u32) -> Result<DynamicImage> {
    match helper {
        Some(exe) => {
            let mut cmd = Command::new(exe);
            cmd.arg(RENDER_COMMAND)
                .arg(path)
                .arg(page.to_string())
                .arg(width.to_string());
            let png = process::run(cmd, None, Duration::from_secs(45))?;
            Ok(image::load_from_memory(&png)?)
        }
        None => render_here(path, page, width),
    }
}

pub fn render_here(path: &Path, page: usize, width: u32) -> Result<DynamicImage> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};

    let pdf = load(std::fs::read(path)?)?;
    let page = pdf.pages().get(page).context("esa página no existe")?;
    let (w, h) = page.render_dimensions();
    if !(w > 0.0 && h > 0.0) {
        bail!("página sin tamaño");
    }
    let scale = (width as f32 / w).min(MAX_SIDE / w.max(h));
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (w, h) = (pixmap.width().into(), pixmap.height().into());
    // Fondo blanco opaco: no hay transparencia que deshacer.
    let pixels = pixmap.data_as_u8_slice().to_vec();
    RgbaImage::from_raw(w, h, pixels)
        .map(DynamicImage::ImageRgba8)
        .context("mapa de píxeles incompleto")
}

fn load(bytes: Vec<u8>) -> Result<hayro::hayro_syntax::Pdf> {
    hayro::hayro_syntax::Pdf::new(Arc::new(bytes)).map_err(|e| anyhow!("PDF ilegible: {e:?}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// PDF mínimo, con una página por cada texto.
    pub(crate) fn sample(pages: &[&str]) -> Vec<u8> {
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            format!(
                "<</Type/Pages/Count {}/Kids[{}]>>",
                pages.len(),
                (0..pages.len()).map(|i| format!("{} 0 R ", 4 + i * 2)).collect::<String>()
            ),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
        ];
        for (i, text) in pages.iter().enumerate() {
            let content = format!("BT /F1 18 Tf 40 200 Td ({text}) Tj ET");
            objects.push(format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 300]/Contents {} 0 R/Resources<</Font<</F1 3 0 R>>>>>>",
                5 + i * 2
            ));
            objects.push(format!("<</Length {}>>stream\n{content}\nendstream", content.len()));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(
            format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF", objects.len() + 1).bytes(),
        );
        out
    }

    #[test]
    fn splits_pages_and_flags_scanned_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, sample(&["Primera pagina con texto", ""])).unwrap();
        let Outcome::NeedsOcr(text) = extract(&None, &path).unwrap() else {
            panic!("la segunda página está vacía")
        };
        assert!(text.contains("Primera pagina"));
        assert_eq!(pages_without_text(&text).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn renders_a_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, sample(&["Hola"])).unwrap();
        let img = render_here(&path, 0, 800).unwrap();
        assert_eq!((img.width(), img.height()), (800, 600));
        assert!(img.to_luma8().pixels().any(|p| p.0[0] < 100), "no se dibujó el texto");
        assert!(render_here(&path, 5, 800).is_err());
    }

    #[test]
    fn garbage_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, "nada que ver").unwrap();
        assert!(extract(&None, &path).is_err());
    }
}
