//! Reconocimiento de texto en imágenes, siempre en el propio equipo.
//!
//! Windows trae su motor; en Linux se usa Tesseract si está instalado.

#[cfg(not(windows))]
mod tesseract;
#[cfg(windows)]
mod windows;

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, imageops};

/// Páginas escaneadas que se leen como máximo en un PDF.
pub const MAX_PDF_PAGES: usize = 100;

/// Ancho al que se dibujan las páginas: unos 200 ppp en un A4.
pub const PDF_PAGE_WIDTH: u32 = 1654;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Availability {
    pub ready: bool,
    /// Códigos de idioma instalados: `spa`, `eng`, `es-ES`...
    pub languages: Vec<String>,
}

pub trait OcrEngine: Send + Sync {
    fn probe(&self) -> Availability;
    fn recognize(&self, image: &GrayImage) -> Result<String>;
}

pub fn system_engine() -> Arc<dyn OcrEngine> {
    #[cfg(windows)]
    return Arc::new(windows::WindowsOcr);
    #[cfg(not(windows))]
    Arc::new(tesseract::Tesseract::default())
}

/// Abre una imagen derecha: las fotos de móvil suelen venir giradas y con la
/// orientación apuntada aparte.
pub fn open_image(path: &Path) -> Result<DynamicImage> {
    let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Deja la imagen como mejor la leen los motores: gris, letra oscura sobre
/// fondo claro y a un tamaño razonable. `None` si es un icono.
pub fn prepare(image: DynamicImage) -> Option<GrayImage> {
    let (w, h) = (image.width(), image.height());
    if w < 48 || h < 16 {
        return None;
    }
    // Lo transparente pasa a blanco; si no, saldría negro sobre negro.
    let mut gray = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        GrayImage::from_fn(w, h, |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
            let luma = (r * 299 + g * 587 + b * 114) / 1000;
            image::Luma([((luma * a + 255 * (255 - a)) / 255) as u8])
        })
    } else {
        image.into_luma8()
    };

    let mean = gray.pixels().map(|p| u64::from(p.0[0])).sum::<u64>() / u64::from(w * h);
    if mean < 110 {
        imageops::invert(&mut gray);
    }

    let longest = w.max(h) as f32;
    let scale = if longest > 3600.0 {
        3600.0 / longest
    } else if longest < 1400.0 {
        // La letra de una captura de pantalla es demasiado pequeña tal cual.
        2.0
    } else {
        return Some(gray);
    };
    let size = |v: u32| ((v as f32 * scale) as u32).max(1);
    Some(imageops::resize(&gray, size(w), size(h), imageops::FilterType::CatmullRom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_skips_icons_and_inverts_dark_images() {
        assert!(prepare(DynamicImage::new_rgb8(32, 32)).is_none());
        let dark = prepare(DynamicImage::new_rgb8(1500, 200)).unwrap();
        assert_eq!(dark.get_pixel(0, 0).0[0], 255);
    }

    #[test]
    fn prepare_scales_both_ways() {
        assert_eq!(prepare(DynamicImage::new_rgb8(500, 100)).unwrap().width(), 1000);
        assert_eq!(prepare(DynamicImage::new_rgb8(7200, 100)).unwrap().width(), 3600);
    }

    #[test]
    fn transparent_becomes_white() {
        let img = prepare(DynamicImage::new_rgba8(1500, 200)).unwrap();
        assert_eq!(img.get_pixel(0, 0).0[0], 255);
    }
}
