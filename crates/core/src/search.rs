//! Búsqueda y orden de los resultados.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};

use crate::kind::Kind;
use crate::paths;
use crate::query::{Query, Term, fts_term};
use crate::store::{State, Store};
use crate::text::{Segment, edit_distance, find_hits, fold};

/// Candidatos que se puntúan a fondo por cada vía de búsqueda. Más, si se piden
/// más resultados.
const CANDIDATES: usize = 400;

/// Fichas por consulta: con miles de resultados, el SQL no crece sin fin.
const CHUNK: usize = 5000;

#[derive(Debug, Clone)]
pub struct Hit {
    pub id: i64,
    /// Como la escribe [`paths::to_text`]: así se guarda en el historial.
    pub path: String,
    pub dir: String,
    pub name: String,
    pub ext: String,
    pub kind: Kind,
    pub size: u64,
    pub mtime: i64,
    pub state: State,
    /// Fragmento del contenido, si la coincidencia está dentro.
    pub snippet: Vec<Segment>,
}

impl Hit {
    /// La ruta de verdad, para abrir el archivo.
    pub fn file(&self) -> PathBuf {
        paths::from_text(&self.path)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Results {
    pub hits: Vec<Hit>,
    /// Búsqueda corregida que se usó porque la original no daba nada.
    pub corrected: Option<String>,
    /// La consulta que produjo estos resultados, para resaltar.
    pub query: Query,
    pub elapsed: Duration,
}

pub fn search(store: &Store, query: &Query, limit: usize) -> Result<Results> {
    let started = Instant::now();
    // SQLite cuenta con signo.
    let limit = limit.min(i64::MAX as usize);
    if limit == 0 {
        return Ok(Results { query: query.clone(), ..Results::default() });
    }
    let conn = store.read()?;
    let now = jiff::Timestamp::now().as_second();

    let mut used = query.clone();
    let mut corrected = None;
    let mut hits = run(&conn, &used, limit, now)?;
    if hits.is_empty()
        && let Some(fixed) = correct(&conn, query)?
    {
        let retry = run(&conn, &fixed, limit, now)?;
        if !retry.is_empty() {
            corrected =
                Some(fixed.terms.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" "));
            hits = retry;
            used = fixed;
        }
    }
    Ok(Results { hits, corrected, query: used, elapsed: started.elapsed() })
}

fn run(conn: &Connection, query: &Query, limit: usize, now: i64) -> Result<Vec<Hit>> {
    if !query.has_text() {
        return browse(conn, query, limit);
    }

    let Some(expr) = query.fts() else {
        return browse(conn, query, limit);
    };

    let mut relevance: HashMap<i64, f64> = HashMap::new();
    let (filters, params) = filters(query);
    let candidates = limit.max(CANDIDATES);

    {
        let sql = format!(
            "SELECT f.id, bm25(fts, 8.0, 2.0, 1.0) AS rank
             FROM fts JOIN files f ON f.id = fts.rowid
             WHERE fts MATCH ? {filters} ORDER BY rank LIMIT {candidates}"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let args = std::iter::once(Value::Text(expr)).chain(params.iter().cloned());
        let rows =
            stmt.query_map(params_from_iter(args), |r| Ok((r.get(0)?, -r.get::<_, f64>(1)?)))?;
        for row in rows {
            let (id, rank) = row?;
            relevance.insert(id, rank);
        }
        // bm25 no tiene escala fija; se lleva a 0..1 dentro de esta búsqueda.
        let top = relevance.values().copied().fold(f64::MIN_POSITIVE, f64::max);
        relevance.values_mut().for_each(|v| *v = (*v / top).max(0.0));
    }

    // Trozos de nombre: «marzo» encuentra «FacturaMarzo2026.pdf».
    if let Some(expr) = name_fragments(query) {
        let sql = format!(
            "SELECT f.id FROM names JOIN files f ON f.id = names.rowid
             WHERE names MATCH ? {filters} ORDER BY f.mtime DESC LIMIT {candidates}"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let args = std::iter::once(Value::Text(expr)).chain(params.iter().cloned());
        for id in stmt.query_map(params_from_iter(args), |r| r.get(0))? {
            relevance.entry(id?).or_insert(0.0);
        }
    }

    let ids: Vec<i64> = relevance.keys().copied().collect();
    let needles = query.name_needles();
    let whole = needles.join(" ");
    let mut scored: Vec<(f64, Hit)> = load(conn, &ids)?
        .into_iter()
        .filter(|(hit, _)| relevance[&hit.id] > 0.0 || covers(&hit.name, &needles))
        .map(|(hit, opens)| {
            let score = 20.0 * relevance[&hit.id]
                + name_score(&hit.name, &needles, &whole)
                + freshness(now - hit.mtime)
                + opens.map_or(0.0, |(count, last)| habit(count, now - last));
            (score, hit)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.mtime.cmp(&a.1.mtime)));
    scored.truncate(limit);

    let mut hits: Vec<Hit> = scored.into_iter().map(|(_, hit)| hit).collect();
    if !query.terms.is_empty() {
        attach_snippets(conn, query, &mut hits)?;
    }
    Ok(hits)
}

/// Sin texto, o con una sola letra: lo abierto hace poco y luego lo modificado
/// hace poco.
fn browse(conn: &Connection, query: &Query, limit: usize) -> Result<Vec<Hit>> {
    let (mut filters, mut params) = filters(query);
    for term in query.terms.iter().chain(&query.name_terms) {
        filters.push_str(" AND name_has(f.name, ?)");
        params.push(Value::Text(term.text.clone()));
    }
    let sql = format!(
        "SELECT f.id FROM files f LEFT JOIN opens o ON o.path = f.path
         WHERE 1 {filters}
         ORDER BY {} f.mtime DESC LIMIT {limit}",
        if query.is_empty() { "o.last IS NULL, o.last DESC," } else { "" }
    );
    let ids: Vec<i64> = conn
        .prepare_cached(&sql)?
        .query_map(params_from_iter(params), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut by_id: HashMap<i64, Hit> =
        load(conn, &ids)?.into_iter().map(|(hit, _)| (hit.id, hit)).collect();
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

type Opens = Option<(i64, i64)>;

fn load(conn: &Connection, ids: &[i64]) -> Result<Vec<(Hit, Opens)>> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(CHUNK) {
        load_chunk(conn, chunk, &mut out)?;
    }
    Ok(out)
}

fn load_chunk(conn: &Connection, ids: &[i64], out: &mut Vec<(Hit, Opens)>) -> Result<()> {
    let sql = format!(
        "SELECT f.id, f.path, f.dir, f.name, f.ext, f.kind, f.size, f.mtime, f.state,
                o.count, o.last
         FROM files f LEFT JOIN opens o ON o.path = f.path WHERE f.id IN ({})",
        id_list(ids)
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        let opens: Opens = r.get::<_, Option<i64>>(9)?.zip(r.get(10)?);
        Ok((
            Hit {
                id: r.get(0)?,
                path: r.get(1)?,
                dir: r.get(2)?,
                name: r.get(3)?,
                ext: r.get(4)?,
                kind: Kind::from_i64(r.get(5)?),
                size: r.get::<_, i64>(6)?.max(0) as u64,
                mtime: r.get(7)?,
                state: State::from_i64(r.get(8)?),
                snippet: Vec::new(),
            },
            opens,
        ))
    })?;
    for row in rows {
        out.push(row?);
    }
    Ok(())
}

fn id_list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn filters(query: &Query) -> (String, Vec<Value>) {
    let mut sql = String::new();
    let mut params: Vec<Value> = Vec::new();

    if !query.exts.is_empty() {
        let marks = vec!["?"; query.exts.len()].join(",");
        sql.push_str(&format!(" AND f.ext IN ({marks})"));
        params.extend(query.exts.iter().cloned().map(Value::Text));
    }
    if !query.kinds.is_empty() {
        let kinds: Vec<i64> = query.kinds.iter().map(|k| *k as i64).collect();
        sql.push_str(&format!(" AND f.kind IN ({})", id_list(&kinds)));
    }
    for folder in &query.folders {
        // FTS compara ya sin tildes ni mayúsculas, cosa que LIKE no hace.
        let words = fts_term(&Term { text: folder.clone(), exact: false });
        sql.push_str(" AND f.id IN (SELECT rowid FROM fts WHERE fts MATCH ?)");
        params.push(Value::Text(format!("{{place}} : {words}")));
    }
    if let Some(expr) = query.fts_excluded() {
        sql.push_str(" AND f.id NOT IN (SELECT rowid FROM fts WHERE fts MATCH ?)");
        params.push(Value::Text(expr));
    }
    // Las palabras las comprueba el índice; una letra suelta, solo esto. Tiene
    // que ir aquí: después de cortar en `candidates` ya sería tarde.
    for letter in query.name_terms.iter().filter(|t| t.is_letter()) {
        sql.push_str(" AND name_has(f.name, ?)");
        params.push(Value::Text(letter.text.clone()));
    }
    for (column, bound) in [
        ("f.mtime >= ?", query.after),
        ("f.mtime < ?", query.before),
        ("f.size >= ?", query.min_size),
        ("f.size <= ?", query.max_size),
    ] {
        if let Some(value) = bound {
            sql.push_str(" AND ");
            sql.push_str(column);
            params.push(Value::Integer(value));
        }
    }
    (sql, params)
}

/// El índice de trozos necesita al menos tres letras; los términos más cortos
/// se comprueban después con [`covers`].
fn name_fragments(query: &Query) -> Option<String> {
    let parts: Vec<String> = query
        .terms
        .iter()
        .chain(&query.name_terms)
        .filter(|t| t.text.chars().count() >= 3)
        .map(|t| format!("\"{}\"", t.text.replace('"', " ")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" AND "))
}

fn covers(name: &str, needles: &[String]) -> bool {
    let name = fold(name);
    needles.iter().all(|n| name.contains(n.as_str()))
}

fn name_score(name: &str, needles: &[String], whole: &str) -> f64 {
    let folded = fold(name);
    let stem = folded.rsplit_once('.').map_or(folded.as_str(), |(stem, _)| stem);
    if folded == whole || stem == whole {
        return 100.0;
    }
    let at_word = needles
        .iter()
        .filter(|n| !find_hits(name, std::slice::from_ref(n), true).is_empty())
        .count();
    let anywhere = needles.iter().filter(|n| folded.contains(n.as_str())).count();
    // Un nombre corto que contiene lo buscado se le parece más que uno largo.
    let share = whole.len() as f64 / folded.len().max(1) as f64;
    if folded.starts_with(whole) {
        60.0 + 10.0 * share
    } else if at_word == needles.len() {
        45.0 + 10.0 * share
    } else if anywhere == needles.len() {
        30.0 + 10.0 * share
    } else {
        15.0 * anywhere as f64 / needles.len().max(1) as f64
    }
}

fn freshness(age: i64) -> f64 {
    12.0 * (-(age.max(0) as f64) / (90.0 * 86_400.0)).exp()
}

/// Lo que se abre a menudo sube, y se va olvidando al dejar de usarse.
fn habit(count: i64, age: i64) -> f64 {
    let weight = (10.0 * (1.0 + count as f64).ln()).min(30.0);
    weight * (-(age.max(0) as f64) / (45.0 * 86_400.0)).exp()
}

const OPEN: char = '\u{2}';
const CLOSE: char = '\u{3}';
/// Caracteres que se dejan como mucho antes de la primera coincidencia.
const LEAD: usize = 28;

fn attach_snippets(conn: &Connection, query: &Query, hits: &mut [Hit]) -> Result<()> {
    // Los términos en OR: el nombre puede aportar unos y el contenido otros.
    let expr = query
        .terms
        .iter()
        .filter_map(|t| Query { terms: vec![t.clone()], ..Query::default() }.fts())
        .collect::<Vec<_>>()
        .join(" OR ");
    if expr.is_empty() {
        return Ok(());
    }
    for hits in hits.chunks_mut(CHUNK) {
        let ids: Vec<i64> = hits.iter().map(|h| h.id).collect();
        let mut stmt = conn.prepare(&format!(
            "SELECT rowid, snippet(fts, 2, char(2), char(3), '…', 20) FROM fts
             WHERE fts MATCH ? AND rowid IN ({})",
            id_list(&ids)
        ))?;
        let mut found: HashMap<i64, String> = stmt
            .query_map([&expr], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for hit in hits {
            // Sin marca dentro es solo el principio del texto: no aporta nada.
            if let Some(raw) = found.remove(&hit.id).filter(|s| s.contains(OPEN)) {
                hit.snippet = parse_snippet(&raw);
            }
        }
    }
    Ok(())
}

fn parse_snippet(raw: &str) -> Vec<Segment> {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    let mut rest = flat.as_str();
    let mut hit = false;
    while !rest.is_empty() {
        let end = rest.find(if hit { CLOSE } else { OPEN }).unwrap_or(rest.len());
        if end > 0 {
            out.push(Segment { text: rest[..end].to_owned(), hit });
        }
        rest = rest.get(end + 1..).unwrap_or("");
        hit = !hit;
    }
    // Lo encontrado tiene que verse aunque la línea se corte por la derecha.
    if let Some(first) = out.first_mut().filter(|s| !s.hit) {
        let extra = first.text.chars().count().saturating_sub(LEAD);
        if extra > 0 {
            let tail: String = first.text.chars().skip(extra).collect();
            // Se empieza en una palabra entera.
            let tail = tail.split_once(' ').map_or(tail.as_str(), |(_, rest)| rest);
            first.text = format!("…{tail}");
        }
    }
    out
}

/// Cambia las palabras que no existen en el índice por la más parecida.
fn correct(conn: &Connection, query: &Query) -> Result<Option<Query>> {
    let mut fixed = query.clone();
    let mut changed = false;
    for term in fixed.terms.iter_mut().filter(|t| !t.exact) {
        let word: Vec<char> = term.text.chars().collect();
        if word.len() < 4 || !word.iter().all(|c| c.is_alphanumeric()) {
            continue;
        }
        let known: bool = conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM fts WHERE fts MATCH ?)")?
            .query_row([format!("\"{}\"*", term.text)], |r| r.get(0))?;
        if known {
            continue;
        }
        let max = if word.len() <= 6 { 1 } else { 2 };
        let mut stmt = conn
            .prepare_cached("SELECT term, doc FROM vocab WHERE length(term) BETWEEN ?1 AND ?2")?;
        let mut rows = stmt.query([(word.len() - max) as i64, (word.len() + max) as i64])?;
        let mut best: Option<(usize, i64, String)> = None;
        while let Some(row) = rows.next()? {
            let candidate: String = row.get(0)?;
            let docs: i64 = row.get(1)?;
            let chars: Vec<char> = candidate.chars().collect();
            if let Some(distance) = edit_distance(&word, &chars, max)
                && best.as_ref().is_none_or(|(d, n, _)| (distance, -docs) < (*d, -*n))
            {
                best = Some((distance, docs, candidate));
            }
        }
        if let Some((_, _, text)) = best {
            term.text = text;
            changed = true;
        }
    }
    Ok(changed.then_some(fixed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewFile;
    use crate::store::tests::{file, temp};

    fn add(store: &Store, path: &str, body: &str) {
        add_file(store, file(path, State::PendingText), body);
    }

    fn add_file(store: &Store, file: NewFile, body: &str) {
        let path = file.path.clone();
        store.upsert(&[file]).unwrap();
        let key = store.known(&path).unwrap().unwrap().key;
        store.finish(key, State::Text, Some(body)).unwrap();
    }

    fn find(store: &Store, raw: &str) -> Vec<String> {
        search(store, &Query::parse(raw), 50).unwrap().hits.into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn name_beats_content() {
        let (_dir, store) = temp();
        add(&store, "/r/notas.txt", "factura factura factura factura");
        add(&store, "/r/factura.pdf", "nada");
        assert_eq!(find(&store, "factura"), ["factura.pdf", "notas.txt"]);
    }

    #[test]
    fn finds_inside_names_and_ignores_accents() {
        let (_dir, store) = temp();
        add(&store, "/r/FacturaMarzo2026.pdf", "");
        add(&store, "/r/Canción.txt", "El camión rojo");
        assert_eq!(find(&store, "marzo"), ["FacturaMarzo2026.pdf"]);
        assert_eq!(find(&store, "cancion"), ["Canción.txt"]);
        assert_eq!(find(&store, "CAMION"), ["Canción.txt"]);
    }

    #[test]
    fn terms_may_split_between_name_and_content() {
        let (_dir, store) = temp();
        add(&store, "/r/contrato.txt", "alquiler del piso");
        assert_eq!(find(&store, "contrato alquiler"), ["contrato.txt"]);
        assert!(find(&store, "contrato barco").is_empty());
    }

    #[test]
    fn short_terms_must_also_match_the_name() {
        let (_dir, store) = temp();
        add(&store, "/r/MiInforme.txt", "");
        assert_eq!(find(&store, "forme mi"), ["MiInforme.txt"]);
        assert!(find(&store, "forme zz").is_empty());
    }

    #[test]
    fn single_letters_look_at_names_only() {
        let (_dir, store) = temp();
        add(&store, "/r/Plan.txt", "zeta");
        add(&store, "/r/otro.md", "plan b");
        assert_eq!(find(&store, "p"), ["Plan.txt"]);
        // A medio escribir la segunda palabra no desaparece lo encontrado.
        assert_eq!(find(&store, "zeta x"), ["Plan.txt"]);
        assert_eq!(find(&store, "\"b\""), ["otro.md"]);
    }

    /// Muchos archivos que solo coinciden por dentro, de una vez.
    fn crowd(store: &Store, count: usize) {
        let files: Vec<NewFile> =
            (0..count).map(|i| file(&format!("/r/a{i}.txt"), State::Text)).collect();
        store.upsert(&files).unwrap();
        store.write(|tx| Ok(tx.execute("UPDATE docs SET body = 'comun'", [])?)).unwrap();
    }

    #[test]
    fn a_letter_in_the_name_filter_always_counts() {
        let (_dir, store) = temp();
        crowd(&store, 450);
        assert!(find(&store, "nombre:z comun").is_empty());
        // Detrás de todos los que no la llevan: hay que mirarla antes de cortar.
        add_file(
            &store,
            NewFile { mtime: 1, ..file("/r/Índize largo de otras cosas.txt", State::PendingText) },
            "mucho texto antes de algo comun y mucho texto después",
        );
        assert_eq!(find(&store, "nombre:z comun"), ["Índize largo de otras cosas.txt"]);
        assert_eq!(find(&store, "nombre:i nombre:z"), ["Índize largo de otras cosas.txt"]);
        add(&store, "/r/ÓK.md", "");
        assert_eq!(find(&store, "nombre:o ext:md"), ["ÓK.md"]);
        assert_eq!(find(&store, "ó ext:md"), ["ÓK.md"]);
    }

    #[test]
    fn asking_for_more_gives_more() {
        let (_dir, store) = temp();
        crowd(&store, 450);
        // Por el nombre y por el contenido a la vez: cuenta una sola.
        add(&store, "/r/comun.txt", "comun");
        for (limit, expected) in [(0, 0), (20, 20), (400, 400), (500, 451), (usize::MAX, 451)] {
            let hits = search(&store, &Query::parse("comun"), limit).unwrap().hits;
            assert_eq!(hits.len(), expected, "con límite {limit}");
            assert!(hits.iter().all(|h| !h.snippet.is_empty()));
        }
    }

    #[test]
    fn strict_sizes_leave_the_edge_out() {
        let (_dir, store) = temp();
        for size in 3..=5 {
            let new = file(&format!("/r/{size}.txt"), State::PendingText);
            add_file(&store, NewFile { size, mtime: size, ..new }, "");
        }
        assert_eq!(find(&store, "tamaño:>4b"), ["5.txt"]);
        assert_eq!(find(&store, "tamaño:<4b"), ["3.txt"]);
        assert_eq!(find(&store, "tamaño:4b"), ["5.txt", "4.txt"]);
        assert_eq!(find(&store, "tamaño:>=4b"), ["5.txt", "4.txt"]);
        assert_eq!(find(&store, "tamaño:<=4b"), ["4.txt", "3.txt"]);
        assert!(find(&store, "tamaño:<0b").is_empty());
    }

    #[test]
    fn filters_narrow_results() {
        let (_dir, store) = temp();
        add(&store, "/trabajo/a.txt", "informe");
        add(&store, "/casa/b.md", "informe borrador");
        assert_eq!(find(&store, "informe ext:md"), ["b.md"]);
        assert_eq!(find(&store, "informe -borrador"), ["a.txt"]);
        assert_eq!(find(&store, "informe en:Trabajo"), ["a.txt"]);
        assert_eq!(find(&store, "en:casa"), ["b.md"]);
        assert!(find(&store, "informe tipo:imagen").is_empty());
        assert!(find(&store, "informe tamaño:>1mb").is_empty());
        assert_eq!(find(&store, "\"informe borrador\""), ["b.md"]);
    }

    #[test]
    fn corrects_typos_only_without_results() {
        let (_dir, store) = temp();
        add(&store, "/r/a.txt", "factura de la luz");
        let results = search(&store, &Query::parse("facutra"), 10).unwrap();
        assert_eq!(results.corrected.as_deref(), Some("factura"));
        assert_eq!(results.hits.len(), 1);
        assert!(search(&store, &Query::parse("factura"), 10).unwrap().corrected.is_none());
    }

    #[test]
    fn snippet_marks_the_match() {
        let (_dir, store) = temp();
        add(&store, "/r/a.txt", "antes\ndel pago pendiente hoy");
        let hit = search(&store, &Query::parse("pago"), 10).unwrap().hits.remove(0);
        assert!(hit.snippet.contains(&Segment { text: "pago".into(), hit: true }));
        // Si solo coincide el nombre no hay fragmento que mostrar.
        add(&store, "/r/recibo.txt", "otra cosa");
        let hit = search(&store, &Query::parse("recibo"), 10).unwrap().hits.remove(0);
        assert!(hit.snippet.is_empty());
    }

    #[test]
    fn snippet_starts_close_to_the_match() {
        let raw = "uno dos tres cuatro cinco seis siete ocho nueve \u{2}diez\u{3} once";
        let snippet = parse_snippet(raw);
        assert_eq!(snippet[0].text, "…seis siete ocho nueve ");
        assert_eq!(snippet[1], Segment { text: "diez".into(), hit: true });
        assert_eq!(parse_snippet("a \u{2}b\u{3}")[0].text, "a ");
    }

    #[test]
    fn opened_files_come_first_when_idle() {
        let (_dir, store) = temp();
        add_file(&store, NewFile { mtime: 900, ..file("/r/nuevo.txt", State::PendingText) }, "");
        add(&store, "/r/viejo.txt", "");
        assert_eq!(find(&store, ""), ["nuevo.txt", "viejo.txt"]);
        store.record_open("/r/viejo.txt", 1000).unwrap();
        assert_eq!(find(&store, ""), ["viejo.txt", "nuevo.txt"]);
    }

    #[test]
    fn odd_queries_never_fail() {
        let (_dir, store) = temp();
        add(&store, "/r/a.txt", "x");
        for raw in [
            "x nombre:abc",
            "en:a",
            "-a",
            "\"",
            "*",
            "a*b",
            "-",
            "a -",
            "en:",
            "ext:,",
            "NOT",
            "a:b:c",
            "😀",
            "()",
            "{name}",
            "en:*",
            "'; --",
        ] {
            search(&store, &Query::parse(raw), 10).unwrap_or_else(|e| panic!("{raw}: {e}"));
        }
    }
}
