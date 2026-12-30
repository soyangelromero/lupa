//! Lo que se enseña de un archivo: los pasajes donde aparece lo buscado.

use anyhow::Result;

use crate::query::Query;
use crate::store::Store;
use crate::text::{Segment, find_hits, split_at};

/// Líneas de contexto a cada lado de una coincidencia.
const CONTEXT: usize = 2;
const MAX_PASSAGES: usize = 30;
/// Entre todos los pasajes. Si las coincidencias van seguidas forman uno solo,
/// y sin tope se dibujaría el documento entero.
const MAX_LINES: usize = 300;
/// Líneas que se enseñan si no hay nada que resaltar.
const HEAD_LINES: usize = 150;
const MAX_LINE: usize = 400;

#[derive(Debug, Clone, Default)]
pub struct Preview {
    pub passages: Vec<Passage>,
    /// Coincidencias en todo el documento, se enseñen o no.
    pub matches: usize,
    pub pages: usize,
    /// Página, desde 0, de la primera coincidencia.
    pub first_page: usize,
    /// Queda texto sin enseñar.
    pub partial: bool,
}

#[derive(Debug, Clone)]
pub struct Passage {
    /// Desde 0. Solo tiene sentido en documentos con páginas.
    pub page: usize,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone)]
pub struct Line {
    /// Desde 1, dentro de su página.
    pub number: usize,
    pub segments: Vec<Segment>,
}

pub fn load(store: &Store, id: i64, query: &Query) -> Result<Preview> {
    Ok(build(&store.body(id)?, query))
}

pub fn build(body: &str, query: &Query) -> Preview {
    let needles = query.needles();
    let mut preview = Preview::default();
    let mut room = MAX_LINES;

    for (page, text) in body.split('\u{c}').enumerate() {
        preview.pages = page + 1;
        let lines: Vec<&str> = text.lines().collect();
        let hits: Vec<Vec<(usize, usize)>> =
            lines.iter().map(|l| find_hits(l, &needles, true)).collect();
        let mut shown = 0;
        for (i, _) in hits.iter().enumerate().filter(|(_, h)| !h.is_empty()) {
            if preview.matches == 0 {
                preview.first_page = page;
            }
            preview.matches += hits[i].len();
            let end = (i + CONTEXT + 1).min(lines.len());
            if end <= shown {
                continue;
            }
            // Un pasaje que toca al anterior lo alarga en vez de repetirlo.
            let start = i.saturating_sub(CONTEXT).max(shown);
            let joins = shown > 0 && start == shown;
            if room == 0 || (!joins && preview.passages.len() == MAX_PASSAGES) {
                preview.partial = true;
                continue;
            }
            let end = end.min(start + room);
            room -= end - start;
            let new = (start..end).map(|n| line(n + 1, lines[n], &hits[n]));
            match preview.passages.last_mut() {
                Some(last) if joins => last.lines.extend(new),
                _ => preview.passages.push(Passage { page, lines: new.collect() }),
            }
            shown = end;
        }
    }

    if preview.passages.is_empty() {
        head(body, &mut preview);
    }
    preview
}

fn head(body: &str, preview: &mut Preview) {
    let mut left = HEAD_LINES;
    for (page, text) in body.split('\u{c}').enumerate() {
        let lines: Vec<Line> =
            text.lines().take(left).enumerate().map(|(n, l)| line(n + 1, l, &[])).collect();
        preview.partial |= text.lines().count() > lines.len();
        left -= lines.len();
        if !lines.is_empty() {
            preview.passages.push(Passage { page, lines });
        }
    }
}

/// Las líneas larguísimas (JSON compacto, párrafos de Word) se recortan
/// alrededor de la primera coincidencia.
fn line(number: usize, text: &str, hits: &[(usize, usize)]) -> Line {
    let segments = if text.chars().count() <= MAX_LINE {
        split_at(text, hits)
    } else {
        let anchor = hits.first().map_or(0, |h| h.0);
        let before = text[..anchor].char_indices().rev().nth(MAX_LINE / 4).map_or(0, |(i, _)| i);
        let after =
            text[before..].char_indices().nth(MAX_LINE).map_or(text.len(), |(i, _)| before + i);
        let inside: Vec<_> = hits
            .iter()
            .filter(|h| h.0 >= before && h.1 <= after)
            .map(|h| (h.0 - before, h.1 - before))
            .collect();
        let mut segments = split_at(&text[before..after], &inside);
        let dots = || Segment { text: "…".into(), hit: false };
        if before > 0 {
            segments.insert(0, dots());
        }
        if after < text.len() {
            segments.push(dots());
        }
        segments
    };
    Line { number, segments }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(p: &Passage) -> Vec<usize> {
        p.lines.iter().map(|l| l.number).collect()
    }

    #[test]
    fn groups_nearby_matches() {
        let body = (1..=30)
            .map(|n| if [5, 7, 25].contains(&n) { "aquí pago" } else { "nada" })
            .collect::<Vec<_>>()
            .join("\n");
        let p = build(&body, &Query::parse("pago"));
        assert_eq!(p.matches, 3);
        assert_eq!(p.passages.len(), 2);
        assert_eq!(numbers(&p.passages[0]), (3..=9).collect::<Vec<_>>());
        assert_eq!(numbers(&p.passages[1]), (23..=27).collect::<Vec<_>>());
    }

    #[test]
    fn endless_matches_are_counted_but_not_all_shown() {
        let p = build(&"un pago y otro pago\n".repeat(20_000), &Query::parse("pago"));
        assert_eq!(p.matches, 40_000);
        assert_eq!(p.passages.iter().map(|p| p.lines.len()).sum::<usize>(), MAX_LINES);
        assert!(p.partial);
    }

    #[test]
    fn reports_the_page_of_the_first_match() {
        let p = build("uno\u{c}dos\u{c}el pago", &Query::parse("pago"));
        assert_eq!((p.pages, p.first_page, p.passages[0].page), (3, 2, 2));
    }

    #[test]
    fn without_matches_shows_the_beginning() {
        let p = build(&"línea\n".repeat(500), &Query::default());
        assert_eq!(p.passages[0].lines.len(), HEAD_LINES);
        assert!(p.partial);
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let body = format!("{} pago {}", "ñ ".repeat(3000), "ü ".repeat(3000));
        let p = build(&body, &Query::parse("pago"));
        let segments = &p.passages[0].lines[0].segments;
        assert!(segments.iter().any(|s| s.hit));
        assert!(segments.iter().map(|s| s.text.chars().count()).sum::<usize>() < MAX_LINE + 10);
    }
}
