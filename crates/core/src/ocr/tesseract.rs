use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{Availability, OcrEngine, Problem};
use crate::process;
use anyhow::Result;
use image::GrayImage;

#[derive(Default)]
pub struct Tesseract {
    languages: Mutex<String>,
}

fn select(installed: Vec<String>, locale: &str) -> Availability {
    let native = match locale.get(..2).unwrap_or("") {
        "en" => "eng",
        "pt" => "por",
        "fr" => "fra",
        "de" => "deu",
        "it" => "ita",
        "ca" => "cat",
        "gl" => "glg",
        "eu" => "eus",
        _ => "spa",
    };
    // Dos como mucho: cada uno ralentiza la lectura. Con el sistema en inglés
    // el segundo es el español, que si está instalado es para usarlo.
    let second = if native == "eng" { "spa" } else { "eng" };
    let mut languages: Vec<_> = [native, second]
        .into_iter()
        .filter(|l| installed.iter().any(|i| i == l))
        .map(str::to_owned)
        .collect();
    if languages.is_empty() {
        languages.extend(installed.into_iter().take(1));
    }
    let problem = match languages.first() {
        None => Some(Problem::Languages),
        Some(l) if l != native => Some(Problem::Preferred),
        _ => None,
    };
    Availability { ready: !languages.is_empty(), languages, problem }
}

impl OcrEngine for Tesseract {
    fn probe(&self) -> Availability {
        let mut cmd = Command::new("tesseract");
        cmd.arg("--list-langs");
        let out = match process::run(cmd, None, Duration::from_secs(10)) {
            Ok(out) => out,
            Err(e) => {
                let missing = e
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                return Availability {
                    problem: Some(if missing { Problem::Missing } else { Problem::Execution }),
                    ..Default::default()
                };
            }
        };
        let installed = String::from_utf8_lossy(&out)
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !matches!(*l, "" | "osd" | "equ") && !l.contains('/'))
            .map(str::to_owned)
            .collect();
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        let status = select(installed, &locale);
        *self.languages.lock().unwrap_or_else(|e| e.into_inner()) = status.languages.join("+");
        status
    }

    fn recognize(&self, image: &GrayImage) -> Result<String> {
        self.read(image, false, &|| true)
    }

    fn read(&self, image: &GrayImage, rotate: bool, active: &dyn Fn() -> bool) -> Result<String> {
        let langs = self.languages.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let deadline = Instant::now() + Duration::from_secs(120);
        let run = |img: &GrayImage, args: &[&str]| -> Result<String> {
            let mut data = format!("P5\n{} {}\n255\n", img.width(), img.height()).into_bytes();
            data.extend_from_slice(img);
            let mut cmd = Command::new("tesseract");
            cmd.args(["stdin", "stdout", "-l", &langs]).args(args).env("OMP_THREAD_LIMIT", "1");
            let out =
                process::run(cmd, Some(data), deadline.saturating_duration_since(Instant::now()))?;
            Ok(String::from_utf8_lossy(&out).into_owned())
        };
        let tsv = match run(image, &["--oem", "1", "tsv"]) {
            Ok(out) if out.starts_with("level\t") => out,
            Ok(out) => return Ok(out),
            Err(e) if e.to_string().contains("LSTM") => return run(image, &[]),
            Err(e) => return Err(e),
        };
        let mut first = Reading::parse(&tsv);
        let count = first.words.len();
        if active() && Instant::now() < deadline {
            if rotate
                && count >= 12
                && (0.0..60.).contains(&first.mean)
                && first.text.chars().filter(|c| c.is_alphanumeric()).count() >= 60
            {
                if let Ok(out) = run(&image::imageops::rotate180(image), &["--oem", "1", "tsv"]) {
                    let other = Reading::parse(&out);
                    if other.mean >= first.mean + 15. && other.words.len() * 2 >= count {
                        return Ok(other.filtered());
                    }
                }
            } else if first.table(image)
                && let Ok(out) = run(image, &["--oem", "1", "--psm", "6", "tsv"])
            {
                first.complete(&Reading::parse(&out));
            }
        }
        Ok(first.filtered())
    }
}

struct Word<'a> {
    text: &'a str,
    confidence: f32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Default)]
struct Reading<'a> {
    words: Vec<Word<'a>>,
    text: String,
    mean: f32,
}

impl<'a> Reading<'a> {
    fn parse(tsv: &'a str) -> Self {
        let mut result = Self::default();
        for line in tsv.lines().filter(|l| l.starts_with("5\t")) {
            let mut fields = line.splitn(12, '\t').skip(5);
            let new_line = fields.next() == Some("1");
            let mut number = || fields.next()?.parse::<u32>().ok();
            let (Some(x), Some(y), Some(w), Some(h)) = (number(), number(), number(), number())
            else {
                continue;
            };
            let Some(confidence) = fields.next().and_then(|v| v.parse::<f32>().ok()) else {
                continue;
            };
            let Some(text) = fields.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            result.words.push(Word { text, confidence, x, y, w, h });
            result.mean += confidence;
            result.text.push(if new_line { '\n' } else { ' ' });
            result.text.push_str(text);
        }
        result.mean /= result.words.len().max(1) as f32;
        result
    }

    fn filtered(self) -> String {
        let mut useful = self
            .words
            .iter()
            .filter(|w| w.text.chars().filter(|c| c.is_alphanumeric()).count() >= 2);
        let brief =
            useful.next().is_some_and(|w| w.text.chars().count() <= 2 && w.confidence < 65.)
                && useful.next().is_none();
        if self.mean < 35.
            || (brief && self.text.chars().filter(|c| c.is_alphanumeric()).count() <= 3)
        {
            String::new()
        } else {
            self.text
        }
    }

    // Columnas fragmentadas en líneas de una palabra y tinta sin explicar.
    fn table(&self, img: &GrayImage) -> bool {
        if !(4..=500).contains(&self.words.len())
            || self.mean < 75.
            || self.text.lines().filter(|l| l.split_whitespace().count() == 1).take(3).count() < 3
        {
            return false;
        }
        let dark = img.iter().filter(|&&p| p < 128).count();
        let mut covered = 0;
        for word in &self.words {
            let end = word.x.saturating_add(word.w).min(img.width());
            if end <= word.x {
                continue;
            }
            for y in word.y..word.y.saturating_add(word.h).min(img.height()) {
                let offset = (y * img.width()) as usize;
                covered += img.as_raw()[offset + word.x as usize..offset + end as usize]
                    .iter()
                    .filter(|&&p| p < 128)
                    .count();
            }
        }
        dark > covered + 60 && dark < img.len() / 4
    }

    fn complete(&mut self, other: &Reading<'_>) {
        for w in &other.words {
            let (x, y) = (w.x + w.w / 2, w.y + w.h / 2);
            if w.confidence >= 75.
                && w.text.chars().any(char::is_alphanumeric)
                && !self
                    .words
                    .iter()
                    .any(|b| (b.x..=b.x + b.w).contains(&x) && (b.y..=b.y + b.h).contains(&y))
            {
                self.text.push(' ');
                self.text.push_str(w.text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_language_goes_first() {
        let choose = |installed: &[&str], locale| {
            select(installed.iter().map(|l| l.to_string()).collect(), locale)
        };
        assert_eq!(choose(&["eng", "fra", "spa"], "es_MX.UTF-8").languages, ["spa", "eng"]);
        assert_eq!(choose(&["eng", "fra", "spa"], "en_US.UTF-8").languages, ["eng", "spa"]);
        assert_eq!(choose(&["eng", "fra"], "en_US.UTF-8").languages, ["eng"]);
        assert_eq!(choose(&["eng"], "es_MX.UTF-8").problem, Some(Problem::Preferred));
        assert_eq!(choose(&[], "es_MX.UTF-8").problem, Some(Problem::Languages));
    }

    #[test]
    fn missing_cells_only() {
        let mut first = Reading::parse("5\t1\t1\t1\t1\t1\t0\t0\t60\t12\t90\tTotal");
        first.complete(&Reading::parse(
            "5\t1\t1\t1\t1\t1\t1\t1\t60\t12\t95\tTotal\n5\t1\t1\t1\t1\t2\t80\t1\t42\t12\t95\t12,30",
        ));
        assert_eq!(first.filtered().trim(), "Total 12,30");
    }

    #[test]
    fn weak_fragment() {
        let t = "5\t1\t1\t1\t1\t1\t1\t1\t12\t12\t57\tEy\n5\t1\t2\t1\t1\t1\t1\t1\t1\t1\t87\ty";
        assert!(Reading::parse(t).filtered().is_empty());
        assert!(Reading::parse(&t.replace("57", "88")).filtered().contains("Ey"));
    }
}
