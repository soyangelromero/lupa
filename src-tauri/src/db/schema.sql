PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA temp_store = MEMORY;
PRAGMA mmap_size = 268435456;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

INSERT OR IGNORE INTO schema_meta(key, value) VALUES ('schema_version', '1');

CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    ext TEXT NOT NULL DEFAULT '',
    parent_dir TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    mtime_secs INTEGER NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    layer_status INTEGER NOT NULL DEFAULT 1,
    needs_ocr INTEGER NOT NULL DEFAULT 0,
    ocr_attempts INTEGER NOT NULL DEFAULT 0,
    indexed_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
    name,
    path,
    content,
    content='files',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS files_ai AFTER INSERT ON files BEGIN
    INSERT INTO files_fts(rowid, name, path, content)
    VALUES (new.id, new.name, new.path, new.content);
END;

CREATE TRIGGER IF NOT EXISTS files_ad AFTER DELETE ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, path, content)
    VALUES ('delete', old.id, old.name, old.path, old.content);
END;

CREATE TRIGGER IF NOT EXISTS files_au AFTER UPDATE OF name, path, content ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, path, content)
    VALUES ('delete', old.id, old.name, old.path, old.content);
    INSERT INTO files_fts(rowid, name, path, content)
    VALUES (new.id, new.name, new.path, new.content);
END;

CREATE INDEX IF NOT EXISTS idx_files_ocr_lifo
    ON files(mtime_secs DESC)
    WHERE needs_ocr = 1 AND layer_status >= 0 AND layer_status < 3 AND ocr_attempts < 3;

CREATE INDEX IF NOT EXISTS idx_files_ext ON files(ext);
CREATE INDEX IF NOT EXISTS idx_files_parent ON files(parent_dir);
