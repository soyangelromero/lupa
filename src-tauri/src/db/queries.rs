use std::collections::HashSet;

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::db::{unix_now_secs, Database};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum LayerStatus {
    SkippedOrError = -1,
    Metadata = 1,
    NativeText = 2,
    OcrDone = 3,
}

impl LayerStatus {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMetadataInput {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub parent_dir: String,
    pub size_bytes: i64,
    pub mtime_secs: i64,
    pub needs_ocr: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileRecord {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub parent_dir: String,
    pub size_bytes: i64,
    pub mtime_secs: i64,
    pub content: String,
    pub layer_status: i32,
    pub needs_ocr: bool,
    pub ocr_attempts: i32,
    pub indexed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FilePreview {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub parent_dir: String,
    pub size_bytes: i64,
    pub mtime_secs: i64,
    pub layer_status: i32,
    pub content: String,
    pub truncated: bool,
    pub total_chars: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexStats {
    pub total_files: i64,
    pub metadata_only_files: i64,
    pub native_text_files: i64,
    pub ocr_done_files: i64,
    pub pending_ocr_files: i64,
    pub error_files: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    Inserted(i64),
    Updated(i64),
    Unchanged(i64),
}

fn row_to_file_record(row: &Row<'_>) -> rusqlite::Result<FileRecord> {
    let needs_ocr_int: i64 = row.get(9)?;
    Ok(FileRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        name: row.get(2)?,
        ext: row.get(3)?,
        parent_dir: row.get(4)?,
        size_bytes: row.get(5)?,
        mtime_secs: row.get(6)?,
        content: row.get(7)?,
        layer_status: row.get(8)?,
        needs_ocr: needs_ocr_int != 0,
        ocr_attempts: row.get(10)?,
        indexed_at: row.get(11)?,
    })
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

impl Database {
    pub fn upsert_file_metadata(&self, input: &FileMetadataInput) -> AppResult<UpsertOutcome> {
        let now = unix_now_secs();
        let needs_ocr_i64: i64 = if input.needs_ocr { 1 } else { 0 };
        let normalized_ext = input.ext.trim_start_matches('.').to_lowercase();

        self.with_writer(|conn| {
            let existing: Option<(i64, i64, i64, i32)> = conn
                .query_row(
                    "SELECT id, size_bytes, mtime_secs, layer_status FROM files WHERE path = ?1",
                    params![input.path],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;

            match existing {
                Some((id, existing_size, existing_mtime, existing_status))
                    if existing_size == input.size_bytes
                        && existing_mtime == input.mtime_secs
                        && existing_status >= 1 =>
                {
                    Ok(UpsertOutcome::Unchanged(id))
                }
                Some((id, _, _, _)) => {
                    conn.execute(
                        "UPDATE files
                         SET name = ?1,
                             ext = ?2,
                             parent_dir = ?3,
                             size_bytes = ?4,
                             mtime_secs = ?5,
                             content = '',
                             layer_status = 1,
                             needs_ocr = ?6,
                             ocr_attempts = 0,
                             indexed_at = ?7
                         WHERE id = ?8",
                        params![
                            input.name,
                            normalized_ext,
                            input.parent_dir,
                            input.size_bytes,
                            input.mtime_secs,
                            needs_ocr_i64,
                            now,
                            id
                        ],
                    )?;
                    Ok(UpsertOutcome::Updated(id))
                }
                None => {
                    conn.execute(
                        "INSERT INTO files (
                            path, name, ext, parent_dir, size_bytes, mtime_secs,
                            content, layer_status, needs_ocr, ocr_attempts, indexed_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', 1, ?7, 0, ?8)",
                        params![
                            input.path,
                            input.name,
                            normalized_ext,
                            input.parent_dir,
                            input.size_bytes,
                            input.mtime_secs,
                            needs_ocr_i64,
                            now
                        ],
                    )?;
                    Ok(UpsertOutcome::Inserted(conn.last_insert_rowid()))
                }
            }
        })
    }

    pub fn update_file_content(
        &self,
        id: i64,
        content: &str,
        layer_status: i32,
        needs_ocr: bool,
    ) -> AppResult<()> {
        let now = unix_now_secs();
        let needs_ocr_i64: i64 = if needs_ocr { 1 } else { 0 };

        self.with_writer(|conn| {
            let affected = conn.execute(
                "UPDATE files
                 SET content = ?1,
                     layer_status = ?2,
                     needs_ocr = ?3,
                     indexed_at = ?4
                 WHERE id = ?5",
                params![content, layer_status, needs_ocr_i64, now, id],
            )?;
            if affected == 0 {
                return Err(AppError::NotFound(format!("File id {id} not found")));
            }
            Ok(())
        })
    }

    pub fn mark_file_error(&self, id: i64, is_ocr: bool) -> AppResult<()> {
        let now = unix_now_secs();

        self.with_writer(|conn| {
            let affected = if is_ocr {
                conn.execute(
                    "UPDATE files
                     SET ocr_attempts = ocr_attempts + 1,
                         layer_status = CASE WHEN ocr_attempts + 1 >= 3 THEN -1 ELSE layer_status END,
                         indexed_at = ?1
                     WHERE id = ?2",
                    params![now, id],
                )?
            } else {
                conn.execute(
                    "UPDATE files
                     SET layer_status = -1,
                         indexed_at = ?1
                     WHERE id = ?2",
                    params![now, id],
                )?
            };

            if affected == 0 {
                return Err(AppError::NotFound(format!("File id {id} not found")));
            }
            Ok(())
        })
    }

    pub fn next_pending_ocr(&self, limit: usize) -> AppResult<Vec<FileRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, path, name, ext, parent_dir, size_bytes, mtime_secs,
                        content, layer_status, needs_ocr, ocr_attempts, indexed_at
                 FROM files
                 WHERE needs_ocr = 1 AND layer_status >= 0 AND layer_status < 3 AND ocr_attempts < 3
                 ORDER BY mtime_secs DESC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit_i64], row_to_file_record)?;
            let mut results = Vec::new();
            for row in rows {
                results.push(row?);
            }
            Ok(results)
        })
    }

    pub fn delete_file_by_path(&self, path: &str) -> AppResult<bool> {
        self.with_writer(|conn| {
            let deleted = conn.execute("DELETE FROM files WHERE path = ?1", params![path])?;
            Ok(deleted > 0)
        })
    }

    pub fn delete_missing_paths_under(
        &self,
        root_dir: &str,
        existing_paths: &HashSet<String>,
    ) -> AppResult<usize> {
        let trimmed = if root_dir == "/" || root_dir == "\\" {
            root_dir
        } else {
            root_dir.trim_end_matches(['/', '\\'])
        };
        let escaped = escape_like(trimmed);
        let slash_pattern = if trimmed == "/" {
            "/%".to_string()
        } else {
            format!("{escaped}/%")
        };
        let backslash_pattern = if trimmed == "\\" {
            "\\%".to_string()
        } else {
            format!("{escaped}\\\\%")
        };

        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            let to_delete: Vec<i64> = {
                let mut stmt = tx.prepare(
                    "SELECT id, path FROM files
                     WHERE path = ?1 OR path LIKE ?2 ESCAPE '\\' OR path LIKE ?3 ESCAPE '\\'",
                )?;
                let rows = stmt.query_map(
                    params![trimmed, slash_pattern, backslash_pattern],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                )?;

                let mut ids = Vec::new();
                for row in rows {
                    let (id, path) = row?;
                    if !existing_paths.contains(&path) {
                        ids.push(id);
                    }
                }
                ids
            };

            let mut deleted_count = 0usize;
            {
                let mut del_stmt = tx.prepare("DELETE FROM files WHERE id = ?1")?;
                for id in to_delete {
                    deleted_count += del_stmt.execute(params![id])?;
                }
            }
            tx.commit()?;
            Ok(deleted_count)
        })
    }

    pub fn get_file_by_path(&self, path: &str) -> AppResult<Option<FileRecord>> {
        self.with_reader(|conn| {
            conn.query_row(
                "SELECT id, path, name, ext, parent_dir, size_bytes, mtime_secs,
                        content, layer_status, needs_ocr, ocr_attempts, indexed_at
                 FROM files
                 WHERE path = ?1",
                params![path],
                row_to_file_record,
            )
            .optional()
            .map_err(AppError::from)
        })
    }

    pub fn get_file_by_id(&self, id: i64) -> AppResult<Option<FileRecord>> {
        self.with_reader(|conn| {
            conn.query_row(
                "SELECT id, path, name, ext, parent_dir, size_bytes, mtime_secs,
                        content, layer_status, needs_ocr, ocr_attempts, indexed_at
                 FROM files
                 WHERE id = ?1",
                params![id],
                row_to_file_record,
            )
            .optional()
            .map_err(AppError::from)
        })
    }

    pub fn get_file_preview(&self, id: i64, max_chars: usize) -> AppResult<Option<FilePreview>> {
        self.with_reader(|conn| {
            let record = conn
                .query_row(
                    "SELECT id, path, name, ext, parent_dir, size_bytes, mtime_secs,
                            content, layer_status, needs_ocr, ocr_attempts, indexed_at
                     FROM files
                     WHERE id = ?1",
                    params![id],
                    row_to_file_record,
                )
                .optional()?;

            Ok(record.map(|rec| {
                let total_chars = rec.content.chars().count();
                let truncated = total_chars > max_chars;
                let content = if truncated {
                    rec.content.chars().take(max_chars).collect()
                } else {
                    rec.content
                };

                FilePreview {
                    id: rec.id,
                    path: rec.path,
                    name: rec.name,
                    ext: rec.ext,
                    parent_dir: rec.parent_dir,
                    size_bytes: rec.size_bytes,
                    mtime_secs: rec.mtime_secs,
                    layer_status: rec.layer_status,
                    content,
                    truncated,
                    total_chars,
                }
            }))
        })
    }

    pub fn get_stats(&self) -> AppResult<IndexStats> {
        self.with_reader(|conn| {
            conn.query_row(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN layer_status = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN layer_status = 2 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN layer_status = 3 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN needs_ocr = 1 AND layer_status >= 0 AND layer_status < 3 AND ocr_attempts < 3 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN layer_status < 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(size_bytes), 0)
                 FROM files",
                [],
                |row| {
                    Ok(IndexStats {
                        total_files: row.get(0)?,
                        metadata_only_files: row.get(1)?,
                        native_text_files: row.get(2)?,
                        ocr_done_files: row.get(3)?,
                        pending_ocr_files: row.get(4)?,
                        error_files: row.get(5)?,
                        total_bytes: row.get(6)?,
                    })
                },
            )
            .map_err(AppError::from)
        })
    }

    pub fn verify_fts_integrity(&self) -> AppResult<()> {
        self.with_writer(|conn| {
            conn.execute(
                "INSERT INTO files_fts(files_fts) VALUES('integrity-check')",
                [],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_meta(path: &str, name: &str, mtime_secs: i64, needs_ocr: bool) -> FileMetadataInput {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_string())
            .unwrap_or_default();
        FileMetadataInput {
            path: path.to_string(),
            name: name.to_string(),
            ext,
            parent_dir: "/docs".to_string(),
            size_bytes: 1024,
            mtime_secs,
            needs_ocr,
        }
    }

    #[test]
    fn schema_fts5_and_integrity_check_pass() {
        let db = Database::open_in_memory().unwrap();
        db.verify_fts_integrity().unwrap();

        let version: String = db
            .with_reader(|conn| {
                conn.query_row(
                    "SELECT value FROM schema_meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get(0),
                )
                .map_err(AppError::from)
            })
            .unwrap();
        assert_eq!(version, "1");
    }

    #[test]
    fn upsert_idempotency_and_update_reset() {
        let db = Database::open_in_memory().unwrap();
        let meta = sample_meta("/docs/report.pdf", "report.pdf", 100, true);

        let first = db.upsert_file_metadata(&meta).unwrap();
        let id = match first {
            UpsertOutcome::Inserted(id) => id,
            other => panic!("Expected Inserted, got {other:?}"),
        };

        db.update_file_content(id, "extracted text", LayerStatus::NativeText.as_i32(), false)
            .unwrap();

        // Unchanged metadata should return Unchanged and preserve content
        let second = db.upsert_file_metadata(&meta).unwrap();
        assert_eq!(second, UpsertOutcome::Unchanged(id));
        let stored = db.get_file_by_path("/docs/report.pdf").unwrap().unwrap();
        assert_eq!(stored.content, "extracted text");
        assert_eq!(stored.layer_status, 2);

        // Changed mtime resets layer_status to 1 and clears content
        let updated_meta = FileMetadataInput {
            mtime_secs: 200,
            ..meta
        };
        let third = db.upsert_file_metadata(&updated_meta).unwrap();
        assert_eq!(third, UpsertOutcome::Updated(id));

        let reset = db.get_file_by_path("/docs/report.pdf").unwrap().unwrap();
        assert_eq!(reset.content, "");
        assert_eq!(reset.layer_status, 1);
        assert!(reset.needs_ocr);
        assert_eq!(reset.ocr_attempts, 0);
        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn content_update_delete_and_integrity_check() {
        let db = Database::open_in_memory().unwrap();
        let m1 = sample_meta("/docs/a.txt", "a.txt", 10, false);
        let m2 = sample_meta("/docs/b.txt", "b.txt", 20, false);
        let m3 = sample_meta("/docs_other/c.txt", "c.txt", 30, false);

        let id1 = match db.upsert_file_metadata(&m1).unwrap() {
            UpsertOutcome::Inserted(id) => id,
            _ => panic!("expected insert"),
        };
        let id2 = match db.upsert_file_metadata(&m2).unwrap() {
            UpsertOutcome::Inserted(id) => id,
            _ => panic!("expected insert"),
        };
        let _id3 = db.upsert_file_metadata(&m3).unwrap();

        db.update_file_content(id1, "alpha content", 2, false)
            .unwrap();
        db.update_file_content(id2, "beta content", 2, false)
            .unwrap();
        db.verify_fts_integrity().unwrap();

        assert!(db.delete_file_by_path("/docs/a.txt").unwrap());
        assert!(!db.delete_file_by_path("/docs/a.txt").unwrap());

        let mut existing = HashSet::new();
        existing.insert("/docs/kept.txt".to_string());
        let deleted = db.delete_missing_paths_under("/docs", &existing).unwrap();
        assert_eq!(deleted, 1);

        // Ensure sibling prefix `/docs_other/c.txt` was NOT touched
        assert!(db.get_file_by_path("/docs_other/c.txt").unwrap().is_some());
        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn lifo_ocr_ordering_and_retry_cap() {
        let db = Database::open_in_memory().unwrap();
        let old_id = match db
            .upsert_file_metadata(&sample_meta("/docs/old.png", "old.png", 100, true))
            .unwrap()
        {
            UpsertOutcome::Inserted(id) => id,
            _ => panic!("expected insert"),
        };
        let mid_id = match db
            .upsert_file_metadata(&sample_meta("/docs/mid.png", "mid.png", 200, true))
            .unwrap()
        {
            UpsertOutcome::Inserted(id) => id,
            _ => panic!("expected insert"),
        };
        let new_id = match db
            .upsert_file_metadata(&sample_meta("/docs/new.png", "new.png", 300, true))
            .unwrap()
        {
            UpsertOutcome::Inserted(id) => id,
            _ => panic!("expected insert"),
        };
        let _non_ocr = db
            .upsert_file_metadata(&sample_meta("/docs/note.txt", "note.txt", 400, false))
            .unwrap();

        let pending = db.next_pending_ocr(10).unwrap();
        let ids: Vec<i64> = pending.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![new_id, mid_id, old_id]);

        // Fail new_id 3 times -> excluded by retry cap (ocr_attempts >= 3 and layer_status = -1)
        db.mark_file_error(new_id, true).unwrap();
        assert_eq!(db.next_pending_ocr(10).unwrap().len(), 3);
        db.mark_file_error(new_id, true).unwrap();
        assert_eq!(db.next_pending_ocr(10).unwrap().len(), 3);
        db.mark_file_error(new_id, true).unwrap();

        let after_cap = db.next_pending_ocr(10).unwrap();
        let after_ids: Vec<i64> = after_cap.iter().map(|r| r.id).collect();
        assert_eq!(after_ids, vec![mid_id, old_id]);

        let failed = db.get_file_by_path("/docs/new.png").unwrap().unwrap();
        assert_eq!(failed.ocr_attempts, 3);
        assert_eq!(failed.layer_status, -1);

        let stats = db.get_stats().unwrap();
        assert_eq!(stats.total_files, 4);
        assert_eq!(stats.pending_ocr_files, 2);
        assert_eq!(stats.error_files, 1);
    }

    #[test]
    fn file_backed_wal_concurrent_reader_writer() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("lupa.db");
        let db = Database::open(&db_path).unwrap();

        let writer_db = db.clone();
        let reader_db = db.clone();

        let writer_handle = std::thread::spawn(move || {
            for i in 0..50 {
                let meta = sample_meta(
                    &format!("/docs/f_{i}.txt"),
                    &format!("f_{i}.txt"),
                    1000 + i,
                    false,
                );
                let UpsertOutcome::Inserted(id) = writer_db.upsert_file_metadata(&meta).unwrap()
                else {
                    panic!("expected insert");
                };
                writer_db
                    .update_file_content(id, &format!("document body {i}"), 2, false)
                    .unwrap();
            }
        });

        let reader_handle = std::thread::spawn(move || {
            for _ in 0..50 {
                let stats = reader_db.get_stats().unwrap();
                assert!(stats.total_files <= 50);
            }
        });

        writer_handle.join().unwrap();
        reader_handle.join().unwrap();

        let final_stats = db.get_stats().unwrap();
        assert_eq!(final_stats.total_files, 50);
        assert_eq!(final_stats.native_text_files, 50);
        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn multibyte_utf8_preview_truncation_is_boundary_safe() {
        let db = Database::open_in_memory().unwrap();
        let meta = sample_meta("/docs/unicode.txt", "unicode.txt", 50, false);
        let UpsertOutcome::Inserted(id) = db.upsert_file_metadata(&meta).unwrap() else {
            panic!("expected insert");
        };

        let text = "Café 🚀 日本語テスト";
        db.update_file_content(id, text, 2, false).unwrap();

        let preview = db.get_file_preview(id, 6).unwrap().unwrap();
        assert_eq!(preview.content, "Café 🚀");
        assert!(preview.truncated);
        assert_eq!(preview.total_chars, text.chars().count());

        let full = db.get_file_preview(id, 100).unwrap().unwrap();
        assert_eq!(full.content, text);
        assert!(!full.truncated);
    }

    #[test]
    fn get_file_by_id_returns_some_when_found_and_none_when_missing() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.get_file_by_id(9999).unwrap().is_none());

        let meta = sample_meta("/docs/findme.pdf", "findme.pdf", 123, true);
        let UpsertOutcome::Inserted(id) = db.upsert_file_metadata(&meta).unwrap() else {
            panic!("expected insert");
        };

        let found = db.get_file_by_id(id).unwrap().unwrap();
        assert_eq!(found.id, id);
        assert_eq!(found.path, "/docs/findme.pdf");
        assert_eq!(found.name, "findme.pdf");
        assert_eq!(found.ext, "pdf");
        assert!(found.needs_ocr);

        assert!(db.get_file_by_id(id + 100).unwrap().is_none());
    }
}
