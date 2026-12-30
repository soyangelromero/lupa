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

// WinRT puede no completar ni siquiera una cancelación. El padre siempre
// puede terminar el proceso sin dejar un hilo bloqueado en join.
fn run(image: Option<&GrayImage>) -> Result<String> {
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.arg("__ocr");
    let input = image.map(|img| {
        cmd.arg(img.width().to_string()).arg(img.height().to_string());
        img.as_raw().clone()
    });
    let timeout = std::time::Duration::from_secs(if image.is_some() { 120 } else { 10 });
    Ok(String::from_utf8(crate::process::run(cmd, input, timeout)?)?)
}

impl OcrEngine for WindowsOcr {
    fn probe(&self) -> Availability {
        match run(None) {
            Ok(lang) if !lang.is_empty() => {
                Availability { ready: true, languages: vec![lang], problem: None }
            }
            result => Availability {
                problem: Some(if result.is_err() {
                    super::Problem::Execution
                } else {
                    super::Problem::Languages
                }),
                ..Default::default()
            },
        }
    }
    fn recognize(&self, image: &GrayImage) -> Result<String> {
        run(Some(image))
    }
}

pub fn helper(args: &[std::ffi::OsString]) -> Result<String> {
    use std::io::Read;
    init_com();
    if args.is_empty() {
        if Engine::AvailableRecognizerLanguages()?.Size()? == 0 {
            return Ok(String::new());
        }
        return Ok(engine()?.RecognizerLanguage()?.LanguageTag()?.to_string());
    }
    let [w, h] = args else { anyhow::bail!("faltan las dimensiones") };
    let w = w.to_string_lossy().parse::<u32>()?;
    let h = h.to_string_lossy().parse::<u32>()?;
    anyhow::ensure!(
        (1..=3600).contains(&w) && (1..=3600).contains(&h) && w * h <= 9_000_000,
        "imagen fuera de límites"
    );
    let mut gray = GrayImage::new(w, h);
    std::io::stdin().read_exact(&mut gray)?;
    let image = &gray;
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
