//! Reconocimiento de texto en imágenes, siempre en el propio equipo.
//!
//! Windows trae su motor; en Linux se usa Tesseract si está instalado.

#[cfg(not(windows))]
mod tesseract;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::helper;

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, imageops};

/// Páginas escaneadas que se leen como máximo en un PDF.
pub const MAX_PDF_PAGES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Missing,
    Languages,
    Execution,
    Preferred,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Availability {
    pub ready: bool,
    pub problem: Option<Problem>,
    /// Códigos de idioma instalados: `spa`, `eng`, `es-ES`...
    pub languages: Vec<String>,
}

pub trait OcrEngine: Send + Sync {
    fn probe(&self) -> Availability;
    fn recognize(&self, image: &GrayImage) -> Result<String>;
    fn read(&self, image: &GrayImage, _rotate: bool, _active: &dyn Fn() -> bool) -> Result<String> {
        self.recognize(image)
    }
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
    prepare_for(image, false).map(|(gray, _)| gray)
}

pub(crate) fn prepare_for(image: DynamicImage, pdf: bool) -> Option<(GrayImage, usize)> {
    let (w, h) = (image.width(), image.height());
    if w < 48 || h < 16 {
        return None;
    }
    // Lo transparente pasa a blanco; si no, saldría negro sobre negro.
    let mut gray = if image.color().has_alpha() {
        let rgba = image.into_rgba8();
        GrayImage::from_fn(w, h, |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
            let luma = (r * 299 + g * 587 + b * 114) / 1000;
            image::Luma([((luma * a + 255 * (255 - a)) / 255) as u8])
        })
    } else {
        image.into_luma8()
    };

    // La altura de tinta es más informativa que el ancho de la captura.
    let mut bands = [0usize; 41];
    let (mut height, mut total, mut sum) = (0, 0, 0u64);
    for row in gray.as_raw().chunks_exact(w as usize) {
        sum += row.iter().map(|&x| u64::from(x)).sum::<u64>();
        if row.windows(2).filter(|p| p[0].abs_diff(p[1]) > 40).nth(9).is_some() {
            height += 1;
        } else {
            if (4..=40).contains(&height) {
                bands[height] += 1;
                total += 1;
            }
            height = 0;
        }
    }
    let mut accumulated = 0;
    let ink = bands
        .iter()
        .position(|n| {
            accumulated += n;
            total >= 3 && accumulated > total / 2
        })
        .unwrap_or(0);
    if sum < 110 * u64::from(w) * u64::from(h) {
        imageops::invert(&mut gray);
    }
    let longest = w.max(h) as f64;
    let enlarge = !pdf && (longest < 1400. || (w >= h && (4..=10).contains(&ink)));
    let scale = (if enlarge { 2.0_f64 } else { 1.0 })
        .min(3600. / longest)
        .min((9_000_000. / (w as f64 * h as f64)).sqrt());
    if scale != 1. {
        let size = |v: u32| ((v as f64 * scale) as u32).max(1);
        gray = imageops::resize(&gray, size(w), size(h), imageops::FilterType::CatmullRom);
    }
    Some((gray, ink))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_letters_on_wide_screen() {
        let img = GrayImage::from_fn(1600, 100, |x, y| {
            image::Luma([if x % 2 == 0 && y % 20 < 7 { 0 } else { 255 }])
        });
        assert_eq!(prepare(img.into()).unwrap().width(), 3200);
    }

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
