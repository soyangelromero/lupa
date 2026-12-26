//! Índice en SQLite. `files` guarda los metadatos, `docs` el texto, y dos
//! tablas FTS5 lo hacen buscable: `fts` por palabras y `names` por trozos del
//! nombre.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};

use crate::kind::Kind;

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE files (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    dir TEXT NOT NULL,
    name TEXT NOT NULL,
    ext TEXT NOT NULL,
    kind INTEGER NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    state INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX files_state ON files(state, mtime DESC);
CREATE INDEX files_mtime ON files(mtime DESC);
CREATE INDEX files_ext ON files(ext, mtime DESC);
CREATE INDEX files_kind ON files(kind, mtime DESC);

-- `place` es la carpeta contada desde la raíz indexada. Con la ruta completa,
-- buscar tu nombre de usuario devolvería todos los archivos.
CREATE TABLE docs (
    id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    place TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT ''
);
CREATE VIRTUAL TABLE fts USING fts5(
    name, place, body, content='docs', content_rowid='id',
    tokenize='unicode61 remove_diacritics 2', prefix='2 3'
);
CREATE VIRTUAL TABLE names USING fts5(
    name, content='docs', content_rowid='id',
    tokenize='trigram remove_diacritics 1'
);
CREATE VIRTUAL TABLE vocab USING fts5vocab(fts, 'row');

CREATE TRIGGER docs_ai AFTER INSERT ON docs BEGIN
    INSERT INTO fts(rowid, name, place, body) VALUES (new.id, new.name, new.place, new.body);
    INSERT INTO names(rowid, name) VALUES (new.id, new.name);
END;
CREATE TRIGGER docs_ad AFTER DELETE ON docs BEGIN
    INSERT INTO fts(fts, rowid, name, place, body)
        VALUES ('delete', old.id, old.name, old.place, old.body);
    INSERT INTO names(names, rowid, name) VALUES ('delete', old.id, old.name);
END;
CREATE TRIGGER docs_au AFTER UPDATE ON docs BEGIN
    INSERT INTO fts(fts, rowid, name, place, body)
        VALUES ('delete', old.id, old.name, old.place, old.body);
    INSERT INTO fts(rowid, name, place, body) VALUES (new.id, new.name, new.place, new.body);
END;
CREATE TRIGGER docs_au_name AFTER UPDATE ON docs WHEN old.name <> new.name BEGIN
    INSERT INTO names(names, rowid, name) VALUES ('delete', old.id, old.name);
    INSERT INTO names(rowid, name) VALUES (new.id, new.name);
END;

-- Aparte y por ruta: sobrevive a reindexar el archivo.
CREATE TABLE opens (
    path TEXT PRIMARY KEY,
    count INTEGER NOT NULL,
    last INTEGER NOT NULL
);
";

/// En qué punto está cada archivo. Vive en disco: si Lupa se cierra a medias,
/// lo pendiente sigue pendiente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum State {
    PendingText = 0,
    PendingOcr = 1,
    Text = 2,
    Ocr = 3,
    NameOnly = 4,
    Failed = 5,
}

impl State {
    pub fn from_i64(value: i64) -> State {
        match value {
            0 => State::PendingText,
            1 => State::PendingOcr,
            2 => State::Text,
            3 => State::Ocr,
            5 => State::Failed,
            _ => State::NameOnly,
        }
    }
}

/// Intentos por archivo. Se apuntan antes de empezar, así que un documento que
/// tumbe el programa tampoco se reintenta sin fin.
const MAX_ATTEMPTS: i64 = 3;

#[derive(Debug, Clone)]
pub struct NewFile {
    pub path: String,
    pub dir: String,
    pub place: String,
    pub name: String,
    pub ext: String,
    pub kind: Kind,
    pub size: i64,
    pub mtime: i64,
    pub state: State,
}

/// Lo justo para saber si un archivo cambió desde la última vez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    pub id: i64,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: i64,
    pub path: PathBuf,
    pub ext: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub files: u64,
    /// Archivos cuyo contenido se puede buscar.
    pub readable: u64,
    pub pending_text: u64,
    pub pending_ocr: u64,
    pub failed: u64,
}

#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
}

/// Conexión de lectura prestada; vuelve sola a la reserva.
pub struct ReadGuard<'a> {
    conn: Option<Connection>,
    pool: &'a Mutex<Vec<Connection>>,
}

impl Deref for ReadGuard<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("solo se vacía al soltarla")
    }
}

impl Drop for ReadGuard<'_> {
    fn drop(&mut self) {
        let mut pool = lock(self.pool);
        if let Some(conn) = self.conn.take()
            && pool.len() < 4
        {
            pool.push(conn);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Las transacciones se deshacen solas en un pánico: el dato sigue sano.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let writer = match open_writer(path) {
            Ok(conn) => conn,
            // Bloqueado o sin permisos no es lo mismo que roto: solo se borra lo
            // que de verdad no se puede leer.
            Err(err) if !is_unusable(&err) => return Err(err),
            Err(err) => {
                tracing::warn!("índice inservible, se vuelve a crear: {err:#}");
                for suffix in ["", "-wal", "-shm"] {
                    let mut file = path.as_os_str().to_owned();
                    file.push(suffix);
                    let _ = std::fs::remove_file(file);
                }
                open_writer(path).context("no se pudo crear el índice")?
            }
        };
        Ok(Store {
            inner: Arc::new(Inner {
                path: path.to_owned(),
                writer: Mutex::new(writer),
                readers: Mutex::default(),
            }),
        })
    }

    pub fn read(&self) -> Result<ReadGuard<'_>> {
        let pooled = lock(&self.inner.readers).pop();
        let conn = match pooled {
            Some(conn) => conn,
            None => open_reader(&self.inner.path)?,
        };
        Ok(ReadGuard { conn: Some(conn), pool: &self.inner.readers })
    }

    pub fn write<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = lock(&self.inner.writer);
        let tx = conn.deref_mut().transaction()?;
        let out = work(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Todo lo indexado bajo una carpeta, por ruta.
    pub fn known_under(&self, dir: &str) -> Result<HashMap<String, Known>> {
        let (from, to) = prefix_range(dir);
        let conn = self.read()?;
        let mut stmt = conn
            .prepare_cached("SELECT path, id, size, mtime FROM files WHERE path >= ?1 AND path < ?2")?;
        let rows = stmt.query_map([from, to], |r| {
            Ok((r.get(0)?, Known { id: r.get(1)?, size: r.get(2)?, mtime: r.get(3)? }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn known(&self, path: &str) -> Result<Option<Known>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare_cached("SELECT id, size, mtime FROM files WHERE path = ?1")?;
        Ok(stmt
            .query_row([path], |r| Ok(Known { id: r.get(0)?, size: r.get(1)?, mtime: r.get(2)? }))
            .optional()?)
    }

    /// Añade archivos nuevos o cambiados. El texto anterior de los cambiados
    /// se conserva hasta que esté listo el nuevo.
    pub fn upsert(&self, files: &[NewFile]) -> Result<()> {
        self.write(|tx| {
            let mut file = tx.prepare_cached(
                "INSERT INTO files(path, dir, name, ext, kind, size, mtime, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(path) DO UPDATE SET
                    kind = ?5, size = ?6, mtime = ?7, state = ?8, attempts = 0
                 RETURNING id",
            )?;
            let mut doc = tx.prepare_cached(
                "INSERT INTO docs(id, name, place) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO NOTHING",
            )?;
            for f in files {
                let id: i64 = file.query_row(
                    params![
                        f.path, f.dir, f.name, f.ext, f.kind as i64, f.size, f.mtime, f.state as i64
                    ],
                    |r| r.get(0),
                )?;
                doc.execute(params![id, f.name, f.place])?;
            }
            Ok(())
        })
    }

    pub fn delete(&self, ids: &[i64]) -> Result<()> {
        for chunk in ids.chunks(500) {
            self.write(|tx| {
                let mut stmt = tx.prepare_cached("DELETE FROM files WHERE id = ?1")?;
                for id in chunk {
                    stmt.execute([id])?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Borra un archivo o, si era una carpeta, todo lo que contenía.
    pub fn delete_path(&self, path: &str) -> Result<usize> {
        let (from, to) = prefix_range(path);
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM files WHERE path = ?1 OR (path >= ?2 AND path < ?3)",
                [path, &from, &to],
            )?)
        })
    }

    /// Mueve un archivo conservando su texto: repetir el OCR de un PDF largo
    /// por cambiarle el nombre sería un desperdicio.
    pub fn rename(&self, from: &str, to: &NewFile) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM files WHERE path = ?1", [&to.path])?;
            let id: Option<i64> = tx
                .query_row(
                    "UPDATE files SET path = ?2, dir = ?3, name = ?4 WHERE path = ?1 RETURNING id",
                    [from, &to.path, &to.dir, &to.name],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = id {
                tx.execute(
                    "UPDATE docs SET name = ?2, place = ?3 WHERE id = ?1",
                    params![id, to.name, to.place],
                )?;
            }
            tx.execute("UPDATE OR REPLACE opens SET path = ?2 WHERE path = ?1", [from, &to.path])?;
            Ok(())
        })
    }

    /// Olvida lo que ya no pertenece a ninguna carpeta indexada.
    pub fn retain_roots(&self, roots: &[PathBuf]) -> Result<usize> {
        let ranges: Vec<_> = roots.iter().map(|r| prefix_range(&r.to_string_lossy())).collect();
        let stale: Vec<i64> = {
            let conn = self.read()?;
            let mut stmt = conn.prepare("SELECT id, path FROM files")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut stale = Vec::new();
            for row in rows {
                let (id, path) = row?;
                if !ranges.iter().any(|(from, to)| path >= *from && path < *to) {
                    stale.push(id);
                }
            }
            stale
        };
        self.delete(&stale)?;
        Ok(stale.len())
    }

    /// Toma trabajo pendiente, lo más reciente primero, saltando lo que otros
    /// hilos ya tienen entre manos.
    pub fn claim(&self, state: State, busy: &[i64]) -> Result<Option<Job>> {
        let found = {
            let conn = self.read()?;
            let mut stmt = conn.prepare_cached(
                "SELECT id, path, ext, size FROM files WHERE state = ?1
                 ORDER BY mtime DESC LIMIT ?2",
            )?;
            let jobs = stmt.query_map(params![state as i64, busy.len() as i64 + 1], |r| {
                Ok(Job {
                    id: r.get(0)?,
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    ext: r.get(2)?,
                    size: r.get::<_, i64>(3)?.max(0) as u64,
                })
            })?;
            jobs.collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .find(|j| !busy.contains(&j.id))
        };
        let Some(job) = found else { return Ok(None) };
        self.write(|tx| {
            tx.execute("UPDATE files SET attempts = attempts + 1 WHERE id = ?1", [job.id])?;
            Ok(())
        })?;
        Ok(Some(job))
    }

    /// `body` a `None` deja el texto que hubiera.
    pub fn finish(&self, id: i64, state: State, body: Option<&str>) -> Result<()> {
        self.write(|tx| {
            // El siguiente paso (el OCR) empieza con sus propios intentos.
            tx.execute(
                "UPDATE files SET state = ?2, attempts = 0 WHERE id = ?1",
                params![id, state as i64],
            )?;
            if let Some(body) = body {
                tx.execute(
                    "UPDATE docs SET body = ?2 WHERE id = ?1 AND body <> ?2",
                    params![id, body],
                )?;
            }
            Ok(())
        })
    }

    pub fn fail(&self, id: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE files SET state = ?2 WHERE id = ?1 AND attempts >= ?3",
                params![id, State::Failed as i64, MAX_ATTEMPTS],
            )?;
            Ok(())
        })
    }

    /// Devuelve a la cola trabajo que se interrumpió al cerrar, sin contarlo
    /// como intento fallido.
    pub fn release(&self, ids: &[i64]) -> Result<()> {
        self.write(|tx| {
            for id in ids {
                tx.execute(
                    "UPDATE files SET attempts = MAX(attempts - 1, 0) WHERE id = ?1",
                    [id],
                )?;
            }
            Ok(())
        })
    }

    /// Vacía el índice; el historial de aperturas se conserva.
    pub fn clear(&self) -> Result<()> {
        self.write(|tx| Ok(tx.execute_batch("DELETE FROM files;")?))
    }

    /// Al arrancar: lo que agotó los intentos sin llegar a terminar tumbó el
    /// programa; se aparta.
    pub fn quarantine_crashers(&self) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE files SET state = ?1 WHERE state IN (0, 1) AND attempts >= ?2",
                params![State::Failed as i64, MAX_ATTEMPTS],
            )?;
            Ok(())
        })
    }

    /// Vuelve a poner en cola todo lo que falló.
    pub fn retry_failed(&self) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE files SET state = CASE kind WHEN ?1 THEN 1 ELSE 0 END, attempts = 0
                 WHERE state = ?2",
                params![Kind::Image as i64, State::Failed as i64],
            )?;
            Ok(())
        })
    }

    pub fn body(&self, id: i64) -> Result<String> {
        let conn = self.read()?;
        Ok(conn
            .query_row("SELECT body FROM docs WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }

    pub fn record_open(&self, path: &str, now: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO opens(path, count, last) VALUES (?1, 1, ?2)
                 ON CONFLICT(path) DO UPDATE SET count = count + 1, last = ?2",
                params![path, now],
            )?;
            Ok(())
        })
    }

    pub fn counts(&self) -> Result<Counts> {
        let conn = self.read()?;
        let mut stmt = conn.prepare_cached("SELECT state, COUNT(*) FROM files GROUP BY state")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u64)))?;
        let mut counts = Counts::default();
        for row in rows {
            let (state, n) = row?;
            counts.files += n;
            match State::from_i64(state) {
                State::PendingText => counts.pending_text += n,
                State::PendingOcr => counts.pending_ocr += n,
                State::Text | State::Ocr => counts.readable += n,
                State::Failed => counts.failed += n,
                State::NameOnly => {}
            }
        }
        Ok(counts)
    }

    pub fn optimize(&self) {
        let _ = lock(&self.inner.writer).execute_batch("PRAGMA optimize;");
    }
}

fn is_unusable(err: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    match err.downcast_ref::<rusqlite::Error>() {
        Some(err) => matches!(err.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)),
        None => err.is::<UnknownVersion>(),
    }
}

#[derive(Debug)]
struct UnknownVersion(i64);

impl std::fmt::Display for UnknownVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "versión de índice desconocida: {}", self.0)
    }
}

impl std::error::Error for UnknownVersion {}

fn open_writer(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA journal_size_limit = 16777216;",
    )?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        SCHEMA_VERSION => {}
        0 => {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        other => return Err(UnknownVersion(other).into()),
    }
    Ok(conn)
}

pub(crate) fn open_reader(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 268435456;",
    )?;
    Ok(conn)
}

/// Rango de rutas contenidas en `dir`. Aprovecha el índice, cosa que `LIKE` no
/// haría, y no tiene comodines que escapar.
fn prefix_range(dir: &str) -> (String, String) {
    let base = dir.trim_end_matches(MAIN_SEPARATOR);
    let after = char::from(MAIN_SEPARATOR as u8 + 1);
    (format!("{base}{MAIN_SEPARATOR}"), format!("{base}{after}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn file(path: &str, state: State) -> NewFile {
        let p = Path::new(path);
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dir = p.parent().unwrap().to_string_lossy().into_owned();
        NewFile {
            path: path.into(),
            place: dir.clone(),
            dir,
            kind: crate::kind::classify(&ext).0,
            name,
            ext,
            size: 10,
            mtime: 100,
            state,
        }
    }

    pub(crate) fn temp() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("index.db")).unwrap();
        (dir, store)
    }

    fn check_integrity(store: &Store) {
        store
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO fts(fts, rank) VALUES ('integrity-check', 1);
                     INSERT INTO names(names, rank) VALUES ('integrity-check', 1);",
                )?;
                Ok(())
            })
            .unwrap();
    }

    fn sep(path: &str) -> String {
        path.replace('/', std::path::MAIN_SEPARATOR_STR)
    }

    #[test]
    fn deleting_a_folder_spares_its_siblings() {
        let (_dir, store) = temp();
        let paths = ["/r/a/1.txt", "/r/a/b/2.txt", "/r/ab/3.txt", "/r/a_/4.txt"].map(sep);
        store.upsert(&paths.each_ref().map(|p| file(p, State::PendingText))).unwrap();
        assert_eq!(store.delete_path(&sep("/r/a")).unwrap(), 2);
        assert!(store.known(&paths[2]).unwrap().is_some());
        assert!(store.known(&paths[3]).unwrap().is_some());
        check_integrity(&store);
    }

    #[test]
    fn pending_work_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let store = Store::open(&path).unwrap();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.claim(State::PendingText, &[]).unwrap().unwrap().path, Path::new("/r/a.txt"));
    }

    #[test]
    fn files_that_crash_are_set_aside() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.pdf", State::PendingText)]).unwrap();
        let id = store.claim(State::PendingText, &[]).unwrap().unwrap().id;
        store.release(&[id]).unwrap();
        for _ in 0..2 {
            store.claim(State::PendingText, &[]).unwrap().unwrap();
        }
        store.quarantine_crashers().unwrap();
        assert_eq!(store.counts().unwrap().pending_text, 1, "aún le queda un intento");
        store.claim(State::PendingText, &[]).unwrap().unwrap();
        store.quarantine_crashers().unwrap();
        assert_eq!(store.counts().unwrap().failed, 1);
        store.retry_failed().unwrap();
        assert_eq!(store.counts().unwrap().pending_text, 1);
    }

    #[test]
    fn claim_skips_busy_files() {
        let (_dir, store) = temp();
        store
            .upsert(&[file("/r/a.txt", State::PendingText), file("/r/b.txt", State::PendingText)])
            .unwrap();
        let first = store.claim(State::PendingText, &[]).unwrap().unwrap();
        let second = store.claim(State::PendingText, &[first.id]).unwrap().unwrap();
        assert_ne!(first.id, second.id);
        assert!(store.claim(State::PendingText, &[first.id, second.id]).unwrap().is_none());
    }

    #[test]
    fn renaming_keeps_the_text() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        let id = store.known("/r/a.txt").unwrap().unwrap().id;
        store.finish(id, State::Text, Some("contenido")).unwrap();
        store.rename("/r/a.txt", &file("/r/b.txt", State::PendingText)).unwrap();
        assert!(store.known("/r/a.txt").unwrap().is_none());
        assert_eq!(store.known("/r/b.txt").unwrap().unwrap().id, id);
        assert_eq!(store.body(id).unwrap(), "contenido");
        check_integrity(&store);
    }

    #[test]
    fn corrupt_index_is_rebuilt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        std::fs::write(&path, "esto no es una base de datos, ni de lejos").unwrap();
        assert_eq!(Store::open(&path).unwrap().counts().unwrap(), Counts::default());
    }

    #[test]
    fn dropped_roots_are_forgotten() {
        let (_dir, store) = temp();
        let paths = ["/a/1.txt", "/b/2.txt"].map(sep);
        store.upsert(&paths.each_ref().map(|p| file(p, State::PendingText))).unwrap();
        assert_eq!(store.retain_roots(&[PathBuf::from(sep("/a"))]).unwrap(), 1);
        assert!(store.known(&paths[0]).unwrap().is_some());
    }
}
