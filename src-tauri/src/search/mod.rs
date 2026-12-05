use std::time::Instant;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchOptions {
    pub limit: usize,
    pub ext: Option<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            limit: 30,
            ext: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchResult {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub parent_dir: String,
    pub size_bytes: i64,
    pub mtime_secs: i64,
    pub layer_status: i32,
    pub name_snippet: String,
    pub content_snippet: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub total_returned: usize,
    pub elapsed_ms: f64,
    pub query: String,
    pub ext_filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedQuery {
    pub fts_query: Option<String>,
    pub ext_filter: Option<String>,
}

fn normalize_ext(raw: &str) -> Option<String> {
    let cleaned = raw.trim().trim_start_matches('.').to_lowercase();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

pub fn parse_user_query(raw: &str) -> ParsedQuery {
    let mut terms = Vec::new();
    let mut ext_filter = None;

    for token in raw.split_whitespace() {
        if token.len() >= 4 && token[..4].eq_ignore_ascii_case("ext:") {
            if let Some(ext) = normalize_ext(&token[4..]) {
                ext_filter = Some(ext);
            }
            continue;
        }

        let cleaned: String = token.chars().filter(|&c| c != '"').collect();
        if cleaned.chars().any(char::is_alphanumeric) {
            terms.push(format!("\"{cleaned}\"*"));
        }
    }

    let fts_query = if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    };

    ParsedQuery {
        fts_query,
        ext_filter,
    }
}

pub fn search(db: &Database, raw_query: &str, options: SearchOptions) -> AppResult<SearchResponse> {
    let started = Instant::now();
    let parsed = parse_user_query(raw_query);
    let effective_ext = options
        .ext
        .as_deref()
        .and_then(normalize_ext)
        .or(parsed.ext_filter);

    if options.limit == 0 || (parsed.fts_query.is_none() && effective_ext.is_none()) {
        return Ok(SearchResponse {
            results: Vec::new(),
            total_returned: 0,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            query: raw_query.to_string(),
            ext_filter: effective_ext,
        });
    }

    let limit_i64 = i64::try_from(options.limit).unwrap_or(i64::MAX);

    let results = db.with_reader(|conn| match (&parsed.fts_query, &effective_ext) {
        (Some(fts), Some(ext)) => {
            let mut stmt = conn.prepare(
                "SELECT
                    f.id,
                    f.path,
                    f.name,
                    f.ext,
                    f.parent_dir,
                    f.size_bytes,
                    f.mtime_secs,
                    f.layer_status,
                    snippet(files_fts, 0, '<mark>', '</mark>', '…', 16) AS name_snippet,
                    snippet(files_fts, 2, '<mark>', '</mark>', '…', 24) AS content_snippet,
                    bm25(files_fts, 10.0, 3.0, 1.0) AS score
                 FROM files_fts
                 JOIN files f ON f.id = files_fts.rowid
                 WHERE files_fts MATCH ?1 AND f.ext = ?2
                 ORDER BY score ASC, f.mtime_secs DESC
                 LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![fts, ext, limit_i64], |row| {
                Ok(SearchResult {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    ext: row.get(3)?,
                    parent_dir: row.get(4)?,
                    size_bytes: row.get(5)?,
                    mtime_secs: row.get(6)?,
                    layer_status: row.get(7)?,
                    name_snippet: row.get(8)?,
                    content_snippet: row.get(9)?,
                    score: row.get(10)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        }
        (Some(fts), None) => {
            let mut stmt = conn.prepare(
                "SELECT
                    f.id,
                    f.path,
                    f.name,
                    f.ext,
                    f.parent_dir,
                    f.size_bytes,
                    f.mtime_secs,
                    f.layer_status,
                    snippet(files_fts, 0, '<mark>', '</mark>', '…', 16) AS name_snippet,
                    snippet(files_fts, 2, '<mark>', '</mark>', '…', 24) AS content_snippet,
                    bm25(files_fts, 10.0, 3.0, 1.0) AS score
                 FROM files_fts
                 JOIN files f ON f.id = files_fts.rowid
                 WHERE files_fts MATCH ?1
                 ORDER BY score ASC, f.mtime_secs DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![fts, limit_i64], |row| {
                Ok(SearchResult {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    ext: row.get(3)?,
                    parent_dir: row.get(4)?,
                    size_bytes: row.get(5)?,
                    mtime_secs: row.get(6)?,
                    layer_status: row.get(7)?,
                    name_snippet: row.get(8)?,
                    content_snippet: row.get(9)?,
                    score: row.get(10)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        }
        (None, Some(ext)) => {
            let mut stmt = conn.prepare(
                "SELECT
                    id,
                    path,
                    name,
                    ext,
                    parent_dir,
                    size_bytes,
                    mtime_secs,
                    layer_status
                 FROM files
                 WHERE ext = ?1
                 ORDER BY mtime_secs DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![ext, limit_i64], |row| {
                Ok(SearchResult {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    ext: row.get(3)?,
                    parent_dir: row.get(4)?,
                    size_bytes: row.get(5)?,
                    mtime_secs: row.get(6)?,
                    layer_status: row.get(7)?,
                    name_snippet: String::new(),
                    content_snippet: String::new(),
                    score: 0.0,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        }
        (None, None) => Ok(Vec::new()),
    })
    .map_err(|e| match e {
        AppError::Db(db_err) => AppError::Search(db_err.to_string()),
        other => other,
    })?;

    let total_returned = results.len();
    Ok(SearchResponse {
        results,
        total_returned,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        query: raw_query.to_string(),
        ext_filter: effective_ext,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::queries::{FileMetadataInput, LayerStatus, UpsertOutcome};

    fn insert_doc(db: &Database, path: &str, name: &str, mtime: i64, content: &str) -> i64 {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_string())
            .unwrap_or_default();
        let meta = FileMetadataInput {
            path: path.to_string(),
            name: name.to_string(),
            ext,
            parent_dir: "/docs".to_string(),
            size_bytes: content.len() as i64,
            mtime_secs: mtime,
            needs_ocr: false,
        };
        let UpsertOutcome::Inserted(id) = db.upsert_file_metadata(&meta).unwrap() else {
            panic!("expected insert");
        };
        db.update_file_content(id, content, LayerStatus::NativeText.as_i32(), false)
            .unwrap();
        id
    }

    #[test]
    fn ranking_prefers_filename_match_and_returns_mark_snippets() {
        let db = Database::open_in_memory().unwrap();
        let content_only = insert_doc(
            &db,
            "/docs/notes.txt",
            "notes.txt",
            200,
            "Monthly budget review and factura details for Q1.",
        );
        let name_match = insert_doc(
            &db,
            "/docs/factura_2026.pdf",
            "factura_2026.pdf",
            100,
            "Total amount due: $450.00",
        );

        let resp = search(&db, "factura", SearchOptions::default()).unwrap();
        assert_eq!(resp.results.len(), 2);
        assert_eq!(resp.results[0].id, name_match);
        assert!(resp.results[0].name_snippet.contains("<mark>factura</mark>"));
        assert_eq!(resp.results[1].id, content_only);
        assert!(resp.results[1]
            .content_snippet
            .contains("<mark>factura</mark>"));
    }

    #[test]
    fn diacritics_and_prefix_matching_work() {
        let db = Database::open_in_memory().unwrap();
        insert_doc(
            &db,
            "/docs/factura_2026.pdf",
            "factura_2026.pdf",
            100,
            "Información confidencial sobre facturación.",
        );

        let diacritic_resp = search(&db, "informacion", SearchOptions::default()).unwrap();
        assert_eq!(diacritic_resp.results.len(), 1);
        assert!(diacritic_resp.results[0]
            .content_snippet
            .contains("<mark>Información</mark>"));

        let prefix_resp = search(&db, "factu", SearchOptions::default()).unwrap();
        assert_eq!(prefix_resp.results.len(), 1);
        assert_eq!(prefix_resp.results[0].name, "factura_2026.pdf");
    }

    #[test]
    fn adversarial_fts5_inputs_never_fail() {
        let db = Database::open_in_memory().unwrap();
        insert_doc(
            &db,
            "/docs/foo-bar.rs",
            "foo-bar.rs",
            100,
            "C++ and Rust 100% safe foo:bar AND OR NOT",
        );

        let adversarial = [
            "C++",
            "foo-bar.rs",
            "\"unclosed",
            "***",
            "AND OR NOT",
            "100%",
            "foo:bar",
            "",
            "   ",
            "\"\"\"",
            "---",
            "NEAR/3",
            "^start",
            "{col}:val",
            "ext:",
        ];

        for query in adversarial {
            let res = search(&db, query, SearchOptions::default());
            assert!(res.is_ok(), "Query `{query}` failed: {res:?}");
        }

        let cpp = search(&db, "C++", SearchOptions::default()).unwrap();
        assert_eq!(cpp.results.len(), 1);

        let foobar = search(&db, "foo-bar.rs", SearchOptions::default()).unwrap();
        assert_eq!(foobar.results.len(), 1);
    }

    #[test]
    fn ext_filter_combined_and_standalone() {
        let db = Database::open_in_memory().unwrap();
        insert_doc(&db, "/docs/a.pdf", "a.pdf", 100, "quarterly invoice");
        insert_doc(&db, "/docs/b.txt", "b.txt", 200, "quarterly invoice");
        insert_doc(&db, "/docs/c.pdf", "c.pdf", 300, "meeting notes");

        let combined = search(&db, "invoice ext:.PDF", SearchOptions::default()).unwrap();
        assert_eq!(combined.ext_filter.as_deref(), Some("pdf"));
        assert_eq!(combined.results.len(), 1);
        assert_eq!(combined.results[0].name, "a.pdf");

        let standalone = search(&db, "ext:pdf", SearchOptions::default()).unwrap();
        assert_eq!(standalone.results.len(), 2);
        assert_eq!(standalone.results[0].name, "c.pdf");
        assert_eq!(standalone.results[1].name, "a.pdf");
    }

    #[test]
    fn benchmark_2000_docs_under_50ms() {
        let db = Database::open_in_memory().unwrap();
        db.with_writer(|conn| {
            let tx = conn.transaction()?;
            for i in 0..2000 {
                let name = format!("document_{i}.txt");
                let path = format!("/docs/{name}");
                let content = if i % 50 == 0 {
                    format!("Quarterly financial balance sheet number {i} for Acme Corp.")
                } else {
                    format!("General operational log entry number {i} with standard metadata.")
                };
                tx.execute(
                    "INSERT INTO files (path, name, ext, parent_dir, size_bytes, mtime_secs, content, layer_status, needs_ocr, ocr_attempts, indexed_at)
                     VALUES (?1, ?2, 'txt', '/docs', 128, ?3, ?4, 2, 0, 0, 1000)",
                    params![path, name, 1000 + i as i64, content],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();

        let resp = search(&db, "financial", SearchOptions::default()).unwrap();
        println!("2000-doc FTS5 search latency: {:.3} ms", resp.elapsed_ms);
        assert_eq!(resp.results.len(), 30);
        assert_eq!(resp.total_returned, 30);
        assert!(
            resp.elapsed_ms < 50.0,
            "Expected search over 2000 docs under 50ms, got {:.2}ms",
            resp.elapsed_ms
        );
    }
}
