use std::io::Cursor;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::Result;
use image::{GrayImage, ImageFormat};

use super::{Availability, OcrEngine};
use crate::process;

#[derive(Default)]
pub struct Tesseract {
    languages: OnceLock<Vec<String>>,
}

impl Tesseract {
    fn list(&self) -> Vec<String> {
        let mut cmd = Command::new("tesseract");
        cmd.arg("--list-langs");
        let Ok(out) = process::run(cmd, None, Duration::from_secs(10)) else {
            return Vec::new();
        };
        // La primera línea es un título; `osd` detecta orientación, no texto.
        String::from_utf8_lossy(&out)
            .lines()
            .skip(1)
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty() && l != "osd" && l != "equ" && !l.contains('/'))
            .collect()
    }

    /// Cada idioma extra ralentiza la lectura: se usan el del sistema y el
    /// inglés, no todo lo instalado.
    fn selected(&self) -> &[String] {
        self.languages.get_or_init(|| {
            let installed = self.list();
            let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
                .unwrap_or_default();
            let native = match locale.get(..2).unwrap_or("") {
                "es" => "spa",
                "pt" => "por",
                "fr" => "fra",
                "de" => "deu",
                "it" => "ita",
                "ca" => "cat",
                "gl" => "glg",
                "eu" => "eus",
                _ => "spa",
            };
            let mut chosen: Vec<String> = [native, "eng"]
                .iter()
                .filter(|l| installed.iter().any(|i| i == *l))
                .map(|l| l.to_string())
                .collect();
            if chosen.is_empty() {
                chosen.extend(installed.into_iter().take(1));
            }
            chosen
        })
    }
}

impl OcrEngine for Tesseract {
    fn probe(&self) -> Availability {
        let languages = self.selected().to_vec();
        Availability { ready: !languages.is_empty(), languages }
    }

    fn recognize(&self, image: &GrayImage) -> Result<String> {
        let mut png = Vec::new();
        image.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
        let mut cmd = Command::new("tesseract");
        cmd.args(["stdin", "stdout", "-l", &self.selected().join("+")])
            // Tesseract abre un hilo por núcleo y apenas gana con ello.
            .env("OMP_THREAD_LIMIT", "1");
        let out = process::run(cmd, Some(png), Duration::from_secs(120))?;
        // Termina cada página con un salto que aquí significa otra cosa.
        Ok(String::from_utf8_lossy(&out).replace('\u{c}', ""))
    }
}
