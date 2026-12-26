//! Utilidades de texto: comparar sin tildes ni mayúsculas y resaltar.

use unicode_normalization::UnicodeNormalization;

/// Trozo de texto, marcado si coincide con lo buscado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub hit: bool,
}

/// Minúscula sin tilde. Va carácter a carácter para conservar las posiciones.
pub fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let base = std::iter::once(c).nfd().next().unwrap_or(c);
    base.to_lowercase().next().unwrap_or(base)
}

pub fn fold(text: &str) -> String {
    text.nfc().map(fold_char).collect()
}

/// Busca `needles` (ya pasadas por [`fold`]) y devuelve rangos de bytes
/// ordenados y sin solaparse. Con `word_start` solo valen los comienzos de
/// palabra, que es como casa el índice de contenido.
pub fn find_hits(text: &str, needles: &[String], word_start: bool) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, fold_char(c))).collect();
    let mut ranges: Vec<(usize, usize)> = Vec::new();

    for needle in needles {
        let needle: Vec<char> = needle.chars().collect();
        if needle.is_empty() || needle.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + needle.len() <= chars.len() {
            let boundary = !word_start || i == 0 || !chars[i - 1].1.is_alphanumeric();
            if boundary && needle.iter().zip(&chars[i..]).all(|(n, (_, c))| n == c) {
                let end = chars.get(i + needle.len()).map_or(text.len(), |(b, _)| *b);
                ranges.push((chars[i].0, end));
                i += needle.len();
            } else {
                i += 1;
            }
        }
    }

    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

pub fn highlight(text: &str, needles: &[String], word_start: bool) -> Vec<Segment> {
    split_at(text, &find_hits(text, needles, word_start))
}

pub fn split_at(text: &str, hits: &[(usize, usize)]) -> Vec<Segment> {
    let mut out = Vec::with_capacity(hits.len() * 2 + 1);
    let mut push = |s: &str, hit| {
        if !s.is_empty() {
            out.push(Segment { text: s.to_owned(), hit });
        }
    };
    let mut cursor = 0;
    for &(start, end) in hits {
        push(&text[cursor..start], false);
        push(&text[start..end], true);
        cursor = end;
    }
    push(&text[cursor..], false);
    out
}

/// Recorta a un máximo de caracteres sin partir ninguno.
pub fn truncate_chars(mut text: String, max: usize) -> String {
    if let Some((idx, _)) = text.char_indices().nth(max) {
        text.truncate(idx);
    }
    text
}

/// Quita espacios de más y deja como mucho una línea vacía seguida. Respeta
/// los saltos de página (`\f`), que separan las páginas de un PDF.
pub fn tidy(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (n, page) in raw.split('\u{c}').enumerate() {
        if n > 0 {
            out.push('\u{c}');
        }
        let page_start = out.len();
        let mut blank = false;
        for line in page.lines() {
            let mut words = line
                .split(|c: char| c.is_whitespace() || c == '\0')
                .filter(|w| !w.is_empty())
                .peekable();
            if words.peek().is_none() {
                blank = true;
                continue;
            }
            if out.len() > page_start {
                out.push('\n');
                if blank {
                    out.push('\n');
                }
            }
            blank = false;
            for (i, word) in words.enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                out.push_str(word);
            }
        }
    }
    out
}

/// Distancia de edición, abandonando en cuanto supera `max`.
pub fn edit_distance(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0; b.len() + 1];
    let mut before: Vec<usize> = Vec::new();
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (prev[j] + 1).min(row[j - 1] + 1).min(prev[j - 1] + cost);
            // Dos letras cambiadas de orden cuentan como un solo error.
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1);
            }
            row[j] = best;
        }
        if row.iter().min().is_some_and(|m| *m > max) {
            return None;
        }
        before = std::mem::replace(&mut prev, row.clone());
    }
    (prev[b.len()] <= max).then_some(prev[b.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(a: &str, b: &str) -> Option<usize> {
        edit_distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2)
    }

    #[test]
    fn folds_case_and_accents() {
        assert_eq!(fold("Año CAMIÓN Über"), "ano camion uber");
    }

    #[test]
    fn highlights_original_text() {
        let segs = highlight("La Canción bonita", &["cancion".into()], true);
        assert_eq!(segs[1], Segment { text: "Canción".into(), hit: true });
        assert_eq!(segs.len(), 3);
    }

    #[test]
    fn word_start_ignores_middle_matches() {
        assert!(find_hits("prefactura", &["factura".into()], true).is_empty());
        assert_eq!(find_hits("prefactura", &["factura".into()], false), vec![(3, 10)]);
    }

    #[test]
    fn overlapping_hits_merge() {
        assert_eq!(find_hits("abcd", &["abc".into(), "bcd".into()], false), vec![(0, 4)]);
    }

    #[test]
    fn tidy_keeps_page_breaks() {
        assert_eq!(tidy("a   b\n\n\n\nc\u{c}\n d \n"), "a b\n\nc\u{c}d");
    }

    #[test]
    fn edit_distance_handles_swaps_and_limits() {
        assert_eq!(distance("factura", "facutra"), Some(1));
        assert_eq!(distance("factura", "fatura"), Some(1));
        assert_eq!(distance("factura", "contrato"), None);
    }
}
