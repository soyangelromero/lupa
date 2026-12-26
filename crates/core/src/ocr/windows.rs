use anyhow::{Context, Result};
use image::{GrayImage, imageops};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine as Engine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use super::{Availability, OcrEngine};

pub struct WindowsOcr;

fn init_com() {
    thread_local! {
        static READY: () = {
            // SAFETY: inicializa COM en este hilo; repetirla es inocuo.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
        };
    }
    READY.with(|_| {});
}

fn engine() -> Result<Engine> {
    if let Ok(engine) = Engine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }
    let first = Engine::AvailableRecognizerLanguages()?
        .into_iter()
        .next()
        .context("Windows no tiene ningún idioma de OCR instalado")?;
    Ok(Engine::TryCreateFromLanguage(&first)?)
}

impl OcrEngine for WindowsOcr {
    fn probe(&self) -> Availability {
        init_com();
        let languages = engine()
            .and_then(|e| Ok(e.RecognizerLanguage()?.LanguageTag()?.to_string()))
            .map(|tag| vec![tag])
            .unwrap_or_default();
        Availability { ready: !languages.is_empty(), languages }
    }

    fn recognize(&self, image: &GrayImage) -> Result<String> {
        init_com();
        let max = Engine::MaxImageDimension()?.max(1);
        let resized;
        let longest = image.width().max(image.height());
        let image = if longest > max {
            let scale = f64::from(max) / f64::from(longest);
            let size = |v: u32| ((f64::from(v) * scale) as u32).clamp(1, max);
            resized = imageops::resize(
                image,
                size(image.width()),
                size(image.height()),
                imageops::FilterType::CatmullRom,
            );
            &resized
        } else {
            image
        };

        let bgra: Vec<u8> = image.pixels().flat_map(|p| [p.0[0], p.0[0], p.0[0], 255]).collect();
        let buffer = CryptographicBuffer::CreateFromByteArray(&bgra)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            image.width() as i32,
            image.height() as i32,
        )?;

        let result = engine()?.RecognizeAsync(&bitmap)?.join()?;
        let mut out = String::new();
        for line in result.Lines()? {
            out.push_str(&line.Text()?.to_string());
            out.push('\n');
        }
        Ok(out)
    }
}
