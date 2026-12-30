//! Lenguaje de búsqueda.
//!
//! ```text
//! factura luz              ambas palabras, en cualquier orden
//! "pago pendiente"         frase exacta
//! -borrador                que no aparezca
//! ext:pdf,docx             extensión
//! tipo:imagen              familia (documento, hoja, imagen, código...)
//! en:Trabajo               dentro de una carpeta
//! nombre:informe           solo en el nombre
//! fecha:2026-03            modificado en marzo (también hoy, ayer, semana...)
//! desde:2026  hasta:2026-06
//! tamaño:>10mb
//! ```
//!
//! Cada filtro se puede escribir también en inglés.

use jiff::civil::Date;
use jiff::{ToSpan, ZonedDateTime};

use crate::kind::Kind;
use crate::text::fold;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// Sin tildes ni mayúsculas.
    pub text: String,
    /// Entre comillas: palabras completas y en ese orden.
    pub exact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub terms: Vec<Term>,
    pub name_terms: Vec<Term>,
    pub excluded: Vec<Term>,
    pub exts: Vec<String>,
    pub kinds: Vec<Kind>,
    pub folders: Vec<String>,
    /// Segundos Unix: `after` incluido, `before` excluido.
    pub after: Option<i64>,
    pub before: Option<i64>,
    /// En bytes, ambos incluidos.
    pub min_size: Option<i64>,
    pub max_size: Option<i64>,
}

impl Term {
    /// Una letra suelta, casi siempre el principio de una palabra a medio
    /// escribir. Buscar todo lo que empiece por ella dentro de los documentos
    /// es lentísimo y no dice nada, así que solo se mira en los nombres.
    pub(crate) fn is_letter(&self) -> bool {
        !self.exact && self.text.len() == 1
    }
}

impl Query {
    pub fn parse(raw: &str) -> Query {
        Self::parse_at(raw, &ZonedDateTime::now())
    }

    pub fn parse_at(raw: &str, now: &ZonedDateTime) -> Query {
        let mut query = Query::default();
        for token in tokens(raw) {
            if !token.quoted_start
                && let Some((key, value)) = token.text.split_once(':')
                && !value.is_empty()
                && query.filter(&fold(key), value, now)
            {
                continue;
            }
            let (text, negated) = match token.text.strip_prefix('-') {
                Some(rest) if !token.quoted_start && !rest.is_empty() => (rest, true),
                _ => (token.text.as_str(), false),
            };
            let Some(term) = term(text, token.quoted) else { continue };
            if negated {
                query.excluded.push(term);
            } else {
                query.terms.push(term);
            }
        }
        query
    }

    pub fn is_empty(&self) -> bool {
        *self == Query::default()
    }

    /// Hay algo escrito que buscar, además de filtros.
    pub fn has_text(&self) -> bool {
        !self.terms.is_empty() || !self.name_terms.is_empty()
    }

    /// Textos que resaltar en el contenido.
    pub fn needles(&self) -> Vec<String> {
        self.terms.iter().map(|t| t.text.clone()).collect()
    }

    /// Textos que resaltar en el nombre.
    pub fn name_needles(&self) -> Vec<String> {
        self.terms.iter().chain(&self.name_terms).map(|t| t.text.clone()).collect()
    }

    /// Expresión FTS5. Todo va entre comillas, así que nada de lo que escriba
    /// el usuario se interpreta como sintaxis.
    pub(crate) fn fts(&self) -> Option<String> {
        let long = |t: &&Term| !t.is_letter();
        let all = self.terms.iter().filter(long).map(fts_term);
        let names =
            self.name_terms.iter().filter(long).map(|t| format!("{{name}} : {}", fts_term(t)));
        let parts: Vec<String> = all.chain(names).collect();
        (!parts.is_empty()).then(|| parts.join(" AND "))
    }

    pub(crate) fn fts_excluded(&self) -> Option<String> {
        let parts: Vec<String> = self.excluded.iter().map(fts_term).collect();
        (!parts.is_empty()).then(|| parts.join(" OR "))
    }

    /// Aplica un filtro. `false` si no lo es, y entonces se busca tal cual.
    fn filter(&mut self, key: &str, value: &str, now: &ZonedDateTime) -> bool {
        match key {
            "ext" | "extension" => self.exts.extend(
                value
                    .split(',')
                    .map(|e| e.trim().trim_start_matches('.').to_lowercase())
                    .filter(|e| !e.is_empty()),
            ),
            "tipo" | "type" | "kind" => {
                let kinds: Vec<Kind> = value.split(',').filter_map(Kind::parse).collect();
                if kinds.is_empty() {
                    return false;
                }
                self.kinds.extend(kinds);
            }
            "en" | "in" | "carpeta" | "folder" => self.folders.push(fold(value)),
            "nombre" | "name" => match term(value, false) {
                Some(term) => self.name_terms.push(term),
                None => return false,
            },
            "fecha" | "date" => match period(value, now) {
                Some((from, to)) => (self.after, self.before) = (Some(from), Some(to)),
                None => return false,
            },
            "desde" | "after" | "since" => match period(value, now) {
                Some((from, _)) => self.after = Some(from),
                None => return false,
            },
            "hasta" | "until" => match period(value, now) {
                Some((_, to)) => self.before = Some(to),
                None => return false,
            },
            "antes" | "before" => match period(value, now) {
                Some((from, _)) => self.before = Some(from),
                None => return false,
            },
            "tamano" | "size" => {
                // Sin signo es «al menos», como siempre.
                let signs = ["<=", ">=", "<", ">", ""];
                let sign = signs.into_iter().find(|sign| value.starts_with(sign)).unwrap_or("");
                let Some(bytes) = parse_size(&value[sign.len()..]) else { return false };
                match sign {
                    "<" => self.max_size = Some(bytes.ceil() as i64 - 1),
                    "<=" => self.max_size = Some(bytes.floor() as i64),
                    ">" => self.min_size = Some((bytes.floor() as i64).saturating_add(1)),
                    _ => self.min_size = Some(bytes as i64),
                }
            }
            _ => return false,
        }
        true
    }
}

fn term(text: &str, exact: bool) -> Option<Term> {
    let text = fold(text.trim());
    text.chars().any(char::is_alphanumeric).then_some(Term { text, exact })
}

pub(crate) fn fts_term(term: &Term) -> String {
    let star = if term.exact || term.is_letter() { "" } else { "*" };
    format!("\"{}\"{star}", term.text.replace('"', " "))
}

struct Token {
    text: String,
    quoted: bool,
    /// Las comillas abren el término, no el valor de un filtro.
    quoted_start: bool,
}

/// Separa por espacios respetando comillas, también en `en:"Mis cosas"`. Unas
/// comillas sin cerrar llegan hasta el final: es lo normal mientras se escribe.
fn tokens(raw: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut current = Token { text: String::new(), quoted: false, quoted_start: false };
    let mut inside = false;
    for c in raw.chars() {
        match c {
            '"' | '“' | '”' => {
                if !inside && current.text.is_empty() {
                    current.quoted_start = true;
                }
                inside = !inside;
                current.quoted = true;
            }
            c if c.is_whitespace() && !inside => {
                if !current.text.is_empty() {
                    out.push(std::mem::replace(
                        &mut current,
                        Token { text: String::new(), quoted: false, quoted_start: false },
                    ));
                }
                current.quoted = false;
                current.quoted_start = false;
            }
            c => current.text.push(c),
        }
    }
    if !current.text.is_empty() {
        out.push(current);
    }
    out
}

/// Convierte `2026`, `2026-03`, `2026-03-15`, `ayer`... en un intervalo.
fn period(value: &str, now: &ZonedDateTime) -> Option<(i64, i64)> {
    let today = now.date();
    let (from, to): (Date, Date) = match fold(value).as_str() {
        "hoy" | "today" => (today, today.tomorrow().ok()?),
        "ayer" | "yesterday" => (today.yesterday().ok()?, today),
        "semana" | "week" => (today.checked_sub(7.days()).ok()?, today.tomorrow().ok()?),
        "mes" | "month" => (today.checked_sub(1.month()).ok()?, today.tomorrow().ok()?),
        "ano" | "year" => (today.checked_sub(1.year()).ok()?, today.tomorrow().ok()?),
        text => {
            let parts: Vec<i16> =
                text.split(['-', '/']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
            // `new` valida: `date` entraría en pánico con un mes 13.
            let date =
                |y, m: i16, d: i16| Date::new(y, m.try_into().ok()?, d.try_into().ok()?).ok();
            match parts[..] {
                [y] if y >= 1000 => (date(y, 1, 1)?, date(y, 1, 1)?.checked_add(1.year()).ok()?),
                [y, m] if y >= 1000 => {
                    (date(y, m, 1)?, date(y, m, 1)?.checked_add(1.month()).ok()?)
                }
                [y, m, d] if y >= 1000 => (date(y, m, d)?, date(y, m, d)?.tomorrow().ok()?),
                // Como se escribe en español: 15/03/2026.
                [d, m, y] if y >= 1000 => (date(y, m, d)?, date(y, m, d)?.tomorrow().ok()?),
                _ => return None,
            }
        }
    };
    let seconds =
        |d: Date| Some(d.to_zoned_datetime(now.time_zone().clone()).ok()?.timestamp().as_second());
    Some((seconds(from)?, seconds(to)?))
}

fn parse_size(value: &str) -> Option<f64> {
    let value = value.trim().to_ascii_lowercase();
    let split = value.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let factor = match unit {
        "" | "m" | "mb" => 1024.0 * 1024.0,
        "b" => 1.0,
        "k" | "kb" => 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let number: f64 = number.trim().replace(',', ".").parse().ok()?;
    (number >= 0.0).then_some(number * factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Query {
        let now = "2026-12-25T10:00:00+00:00[UTC]".parse().unwrap();
        Query::parse_at(raw, &now)
    }

    fn texts(terms: &[Term]) -> Vec<&str> {
        terms.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn words_phrases_and_exclusions() {
        let q = parse("Factura \"Pago Pendiente\" -borrador");
        assert_eq!(texts(&q.terms), ["factura", "pago pendiente"]);
        assert!(q.terms[1].exact && !q.terms[0].exact);
        assert_eq!(texts(&q.excluded), ["borrador"]);
        assert_eq!(q.fts().unwrap(), "\"factura\"* AND \"pago pendiente\"");
    }

    #[test]
    fn filters_in_both_languages() {
        let q = parse("ext:.PDF,docx tipo:imagen in:\"Mis Cosas\" nombre:informe");
        assert_eq!(q.exts, ["pdf", "docx"]);
        assert_eq!(q.kinds, [Kind::Image]);
        assert_eq!(q.folders, ["mis cosas"]);
        assert_eq!(texts(&q.name_terms), ["informe"]);
        assert!(q.terms.is_empty());
    }

    #[test]
    fn unknown_filters_are_searched_as_text() {
        assert_eq!(texts(&parse("https://ejemplo.com").terms), ["https://ejemplo.com"]);
        assert_eq!(texts(&parse("fecha:nunca 10:30").terms), ["fecha:nunca", "10:30"]);
    }

    #[test]
    fn dates_become_ranges() {
        let day = 86_400;
        let q = parse("fecha:2026-03");
        assert_eq!(q.before.unwrap() - q.after.unwrap(), 31 * day);
        assert_eq!(parse("fecha:15/03/2026"), parse("date:2026-03-15"));
        let q = parse("fecha:ayer");
        assert_eq!(q.before.unwrap() - q.after.unwrap(), day);
        assert_eq!(texts(&parse("fecha:2026-13-45").terms).len(), 1);
    }

    #[test]
    fn sizes() {
        // Los límites guardados están incluidos; los signos estrictos, no.
        assert_eq!(parse("tamaño:>10mb").min_size, Some((10 << 20) + 1));
        assert_eq!(parse("tamaño:>=10mb").min_size, Some(10 << 20));
        assert_eq!(parse("tamaño:10mb").min_size, Some(10 << 20));
        assert_eq!(parse("size:<1,5k").max_size, Some(1535));
        assert_eq!(parse("size:<=1,5k").max_size, Some(1536));
        assert_eq!(parse("size:>1.5b").min_size, Some(2));
        assert_eq!(parse("size:<1.5b").max_size, Some(1));
        assert_eq!(parse("size:<0").max_size, Some(-1));
        assert_eq!(parse("size:>99999999999gb").min_size, Some(i64::MAX));
    }

    #[test]
    fn hostile_input_is_quoted() {
        assert_eq!(parse("a\" OR b*) NEAR").fts().unwrap(), "\"a or b*) near\"");
        assert!(parse("--- *** \"\"").is_empty());
    }

    #[test]
    fn half_typed_quotes_work() {
        assert_eq!(texts(&parse("\"pago pen").terms), ["pago pen"]);
        assert_eq!(parse("en:\"Mis co").folders, ["mis co"]);
    }
}
