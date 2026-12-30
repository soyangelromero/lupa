//! Tamaños, fechas y rutas para leer de un vistazo.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use crate::i18n::Lang;

pub fn size(bytes: u64, lang: Lang) -> String {
    let (value, unit) = match bytes {
        0..1024 => return format!("{bytes} B"),
        1024..1_048_576 => (bytes as f64 / 1024.0, "KB"),
        1_048_576..1_073_741_824 => (bytes as f64 / 1_048_576.0, "MB"),
        _ => (bytes as f64 / 1_073_741_824.0, "GB"),
    };
    let text = if value < 10.0 { format!("{value:.1}") } else { format!("{value:.0}") };
    let text = if lang == Lang::Es { text.replace('.', ",") } else { text };
    format!("{text} {unit}")
}

/// 12345 → 12.345 (o 12,345 en inglés).
pub fn number(n: u64, lang: Lang) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if lang == Lang::Es { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

/// «1 archivo», «2 archivos».
pub fn count(n: u64, (one, many): (&str, &str), lang: Lang) -> String {
    format!("{} {}", number(n, lang), if n == 1 { one } else { many })
}

/// «14:32», «ayer», «mar», «12 mar» o «12 mar 2024», según lo lejos que quede.
pub fn when(seconds: i64, lang: Lang, now: &ZonedDateTime) -> String {
    let Ok(stamp) = Timestamp::from_second(seconds) else { return String::new() };
    let then = stamp.to_zoned_datetime(now.time_zone().clone());
    let days = (now.date() - then.date()).get_days();
    let s = lang.strings();
    match days {
        0 => format!("{:02}:{:02}", then.hour(), then.minute()),
        1 => s.yesterday.to_owned(),
        2..=6 => s.weekdays[then.weekday().to_monday_zero_offset() as usize].to_owned(),
        _ if then.year() == now.year() => {
            format!("{} {}", then.day(), s.months[then.month() as usize - 1])
        }
        _ => format!("{} {} {}", then.day(), s.months[then.month() as usize - 1], then.year()),
    }
}

pub fn full_date(seconds: i64, lang: Lang) -> String {
    let Ok(stamp) = Timestamp::from_second(seconds) else { return String::new() };
    let then = stamp.to_zoned_datetime(TimeZone::system());
    format!(
        "{} {} {}, {:02}:{:02}",
        then.day(),
        lang.strings().months[then.month() as usize - 1],
        then.year(),
        then.hour(),
        then.minute()
    )
}

/// Acorta por el centro: del nombre importan el principio y la extensión.
pub fn shorten(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let tail = (max / 3).max(1);
    let head = max.saturating_sub(tail + 1);
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{}…{}", start.trim_end(), end.trim_start())
}

/// Cambia la carpeta personal por `~`.
pub fn place(dir: &str) -> String {
    let home = std::env::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    match dir.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => {
            format!("~{rest}")
        }
        _ => dir.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_numbers() {
        assert_eq!(size(1536, Lang::Es), "1,5 KB");
        assert_eq!(size(25 << 20, Lang::En), "25 MB");
        assert_eq!(number(1_234_567, Lang::Es), "1.234.567");
        assert_eq!(number(999, Lang::En), "999");
    }

    #[test]
    fn counts_agree_in_number() {
        for (lang, zero, one, two) in [
            (Lang::Es, "0 archivos", "1 archivo", "2 archivos"),
            (Lang::En, "0 files", "1 file", "2 files"),
        ] {
            let say = |n| count(n, lang.strings().files, lang);
            assert_eq!([say(0), say(1), say(2)], [zero, one, two]);
        }
        let s = Lang::Es.strings();
        assert_eq!(count(1, s.ocr_pending, Lang::Es), "1 imagen por leer");
        assert_eq!(count(1, s.index_failed, Lang::Es), "1 no se pudo leer");
        assert_eq!(count(2, s.index_failed, Lang::Es), "2 no se pudieron leer");
    }

    #[test]
    fn dates_get_vaguer_with_distance() {
        let now: ZonedDateTime = "2026-12-25T10:00:00[UTC]".parse().unwrap();
        let at = |text: &str| {
            let then: ZonedDateTime = text.parse().unwrap();
            when(then.timestamp().as_second(), Lang::Es, &now)
        };
        assert_eq!(at("2026-12-25T09:05:00[UTC]"), "09:05");
        assert_eq!(at("2026-12-24T23:00:00[UTC]"), "ayer");
        assert_eq!(at("2026-12-21T09:00:00[UTC]"), "lunes");
        assert_eq!(at("2026-03-12T09:00:00[UTC]"), "12 mar");
        assert_eq!(at("2024-03-12T09:00:00[UTC]"), "12 mar 2024");
    }

    #[test]
    fn long_names_keep_both_ends() {
        let short = shorten("informe trimestral de ventas definitivo v3.docx", 24);
        assert!(short.chars().count() <= 24);
        assert!(short.starts_with("informe") && short.ends_with(".docx"));
        assert_eq!(shorten("corto.txt", 24), "corto.txt");
    }
}
