//! Índice en SQLite. `files` guarda los metadatos, `docs` el texto, y dos
//! tablas FTS5 lo hacen buscable: `fts` por palabras y `names` por trozos del
//! nombre.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};

use crate::kind::Kind;
use crate::paths;
use crate::text::fold;

/// Cada paso lleva el índice a la versión siguiente. Los publicados no se
/// tocan: hay índices hechos con ellos.
const SCHEMA: &[&str] = &[SCHEMA_1, SCHEMA_2];

const SCHEMA_1: &str = "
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

/// - `nanos` completa `mtime`, que va en segundos. Vacío en lo que viene de la
///   0.2.0, hasta que se vuelve a pasar por ese archivo.
/// - `version` cambia con cada contenido nuevo y no se repite nunca, ni al
///   vaciar el índice; `id` sí se reutiliza.
const SCHEMA_2: &str = "
ALTER TABLE files ADD COLUMN nanos INTEGER;
ALTER TABLE files ADD COLUMN version INTEGER NOT NULL DEFAULT 0;
CREATE TABLE versions (last INTEGER NOT NULL);
INSERT INTO versions VALUES (0);
CREATE TABLE ocr_pages (
    file INTEGER REFERENCES files(id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(file, page)
) WITHOUT ROWID;
CREATE TRIGGER reset_pages AFTER UPDATE OF version ON files BEGIN
    DELETE FROM ocr_pages WHERE file = old.id;
END;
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
    /// Como la escribe [`paths::to_text`].
    pub path: String,
    pub dir: String,
    pub place: String,
    pub name: String,
    pub ext: String,
    pub kind: Kind,
    pub size: i64,
    pub mtime: i64,
    pub nanos: i64,
    pub state: State,
}

/// Una versión concreta de un archivo del índice. Si el archivo cambia, o su
/// `id` pasa a ser de otro, deja de existir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub id: i64,
    pub version: i64,
}

/// Lo justo para saber si un archivo cambió desde la última vez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    pub key: Key,
    pub size: i64,
    pub mtime: i64,
    pub nanos: Option<i64>,
    /// Está en la cola y nadie ha empezado a leerlo.
    pub untouched: bool,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub key: Key,
    pub path: PathBuf,
    pub ext: String,
    pub size: u64,
}

/// Un trabajo terminado. `body` a `None` deja el texto que hubiera.
#[derive(Debug, Clone)]
pub struct Finished {
    pub key: Key,
    pub state: State,
    pub body: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub files: u64,
    /// Archivos cuyo contenido se puede buscar.
    pub readable: u64,
    pub pending_text: u64,
    pub pending_ocr: u64,
    pub failed: u64,
    pub failed_pages: u64,
}

#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    /// Antes que `writer`: se cierran en este orden, y la última en salir es la
    /// que recoge el diario.
    readers: Mutex<Vec<Connection>>,
    /// `None` si se abrió solo para consultar.
    writer: Option<Mutex<Connection>>,
    revision: AtomicU64,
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
    /// Abre el índice para mantenerlo: lo crea si falta y pone al día el de una
    /// versión anterior.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let writer = match open_writer(path) {
            Ok(conn) => conn,
            // Bloqueado, sin permisos o de una versión más nueva no es lo mismo
            // que roto: solo se aparta lo que de verdad no se puede leer.
            Err(err) if !is_corrupt(&err) => return Err(err),
            Err(err) => {
                let backup = with_suffix(path, ".bak");
                tracing::warn!("índice dañado, se aparta en {}: {err:#}", backup.display());
                set_aside(path, &backup).context("no se pudo apartar el índice dañado")?;
                open_writer(path).context("no se pudo crear el índice")?
            }
        };
        Ok(Store::new(path, Some(writer)))
    }

    /// Abre el índice solo para consultarlo: ni lo crea, ni lo pone al día, ni
    /// lo repara.
    pub fn open_read_only(path: &Path) -> Result<Store> {
        let store = Store::new(path, None);
        let version = {
            let conn = store.read()?;
            schema_version(&conn).context("no se pudo leer el índice")?
        };
        // Las consultas solo usan lo que ya había en la primera versión.
        check_version(version)?;
        if version == 0 {
            bail!("el índice está sin terminar; abre Lupa una vez");
        }
        Ok(store)
    }

    fn new(path: &Path, writer: Option<Connection>) -> Store {
        Store {
            inner: Arc::new(Inner {
                path: path.to_owned(),
                writer: writer.map(Mutex::new),
                revision: AtomicU64::new(0),
                readers: Mutex::default(),
            }),
        }
    }

    /// Sube cada vez que cambia algo que se puede buscar.
    pub fn revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Relaxed)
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
        let out = self.note(work)?;
        self.inner.revision.fetch_add(1, Ordering::Relaxed);
        Ok(out)
    }

    /// Como `write`, para apuntes que no cambian ninguna búsqueda.
    fn note<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let writer = self.inner.writer.as_ref().context("índice abierto solo para consultar")?;
        let mut conn = lock(writer);
        let tx = conn.deref_mut().transaction()?;
        let out = work(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Todo lo indexado bajo una carpeta, por ruta.
    pub fn known_under(&self, dir: &Path) -> Result<HashMap<String, Known>> {
        let (from, to) = prefix_range(dir);
        let conn = self.read()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {KNOWN}, path FROM files WHERE path >= ?1 AND path < ?2"
        ))?;
        let rows = stmt.query_map([from, to], |r| Ok((r.get("path")?, known(r)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn known(&self, path: &str) -> Result<Option<Known>> {
        let conn = self.read()?;
        let mut stmt =
            conn.prepare_cached(&format!("SELECT {KNOWN} FROM files WHERE path = ?1"))?;
        Ok(stmt.query_row([path], known).optional()?)
    }

    /// Completa la fecha de lo que se indexó solo con los segundos.
    pub fn complete_times(&self, times: &[(Key, i64)]) -> Result<()> {
        self.note(|tx| {
            let mut stmt =
                tx.prepare_cached("UPDATE files SET nanos = ?3 WHERE id = ?1 AND version = ?2")?;
            for (key, nanos) in times {
                stmt.execute([key.id, key.version, *nanos])?;
            }
            Ok(())
        })
    }

    /// Añade archivos nuevos o cambiados. El texto anterior de los cambiados
    /// se conserva hasta que esté listo el nuevo.
    pub fn upsert(&self, files: &[NewFile]) -> Result<()> {
        self.write(|tx| {
            let mut version =
                tx.prepare_cached("UPDATE versions SET last = last + 1 RETURNING last")?;
            let mut file = tx.prepare_cached(
                "INSERT INTO files(path, dir, name, ext, kind, size, mtime, state, nanos, version)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(path) DO UPDATE SET
                    kind = ?5, size = ?6, mtime = ?7, state = ?8, nanos = ?9, version = ?10,
                    attempts = 0
                 RETURNING id",
            )?;
            let mut doc = tx.prepare_cached(
                "INSERT INTO docs(id, name, place) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO NOTHING",
            )?;
            for f in files {
                let version: i64 = version.query_row([], |r| r.get(0))?;
                let id: i64 = file.query_row(
                    params![
                        f.path,
                        f.dir,
                        f.name,
                        f.ext,
                        f.kind as i64,
                        f.size,
                        f.mtime,
                        f.state as i64,
                        f.nanos,
                        version
                    ],
                    |r| r.get(0),
                )?;
                doc.execute(params![id, f.name, f.place])?;
            }
            Ok(())
        })
    }

    pub fn delete(&self, keys: &[Key]) -> Result<()> {
        for chunk in keys.chunks(500) {
            self.write(|tx| {
                let mut stmt =
                    tx.prepare_cached("DELETE FROM files WHERE id = ?1 AND version = ?2")?;
                for key in chunk {
                    stmt.execute([key.id, key.version])?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Borra un archivo o, si era una carpeta, todo lo que contenía.
    pub fn delete_path(&self, path: &Path) -> Result<usize> {
        let (from, to) = prefix_range(path);
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM files WHERE path = ?1 OR (path >= ?2 AND path < ?3)",
                [&paths::to_text(path), &from, &to],
            )?)
        })
    }

    /// Mueve un archivo conservando su texto: repetir el OCR de un PDF largo
    /// por cambiarle el nombre sería un desperdicio. `false` si no se conocía.
    pub fn rename(&self, from: &Path, to: &NewFile) -> Result<bool> {
        let from = paths::to_text(from);
        self.write(|tx| {
            let id: Option<i64> = tx
                .query_row("SELECT id FROM files WHERE path = ?1", [&from], |r| r.get(0))
                .optional()?;
            let Some(id) = id else { return Ok(false) };
            tx.execute("DELETE FROM files WHERE path = ?1 AND id <> ?2", params![to.path, id])?;
            tx.execute(
                "UPDATE files SET path = ?2, dir = ?3, name = ?4 WHERE id = ?1",
                params![id, to.path, to.dir, to.name],
            )?;
            tx.execute(
                "UPDATE docs SET name = ?2, place = ?3 WHERE id = ?1",
                params![id, to.name, to.place],
            )?;
            tx.execute("UPDATE OR REPLACE opens SET path = ?2 WHERE path = ?1", [&from, &to.path])?;
            Ok(true)
        })
    }

    /// Olvida lo que ya no pertenece a ninguna carpeta indexada.
    pub fn retain_roots(&self, roots: &[PathBuf]) -> Result<usize> {
        let ranges: Vec<_> = roots.iter().map(|r| prefix_range(r)).collect();
        let stale: Vec<Key> = {
            let conn = self.read()?;
            let mut stmt = conn.prepare("SELECT id, version, path FROM files")?;
            let rows = stmt.query_map([], |r| {
                Ok((Key { id: r.get(0)?, version: r.get(1)? }, r.get::<_, String>(2)?))
            })?;
            let mut stale = Vec::new();
            for row in rows {
                let (key, path) = row?;
                if !ranges.iter().any(|(from, to)| path >= *from && path < *to) {
                    stale.push(key);
                }
            }
            stale
        };
        self.delete(&stale)?;
        Ok(stale.len())
    }

    /// Toma trabajo pendiente, lo más reciente primero, saltando lo que otros
    /// hilos ya tienen entre manos.
    pub fn claim(&self, state: State, busy: &[Key]) -> Result<Option<Job>> {
        loop {
            let Some(job) = self.next_pending(state, busy)? else { return Ok(None) };
            let taken = self.note(|tx| {
                Ok(tx.execute(
                    "UPDATE files SET attempts = attempts + 1 WHERE id = ?1 AND version = ?2",
                    [job.key.id, job.key.version],
                )?)
            })?;
            // Si cambió justo ahora, se mira la cola otra vez.
            if taken == 1 {
                return Ok(Some(job));
            }
        }
    }

    fn next_pending(&self, state: State, busy: &[Key]) -> Result<Option<Job>> {
        let conn = self.read()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, version, path, ext, size FROM files WHERE state = ?1
             ORDER BY mtime DESC LIMIT ?2",
        )?;
        let jobs = stmt.query_map(params![state as i64, busy.len() as i64 + 1], |r| {
            Ok(Job {
                key: Key { id: r.get(0)?, version: r.get(1)? },
                path: paths::from_text(&r.get::<_, String>(2)?),
                ext: r.get(3)?,
                size: r.get::<_, i64>(4)?.max(0) as u64,
            })
        })?;
        let jobs = jobs.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(jobs.into_iter().find(|job| !busy.contains(&job.key)))
    }

    /// `false` si el archivo cambió, se movió o desapareció desde que se tomó el
    /// trabajo: seguir con él no sirve de nada. Se puede preguntar a mitad.
    pub fn is_current(&self, job: &Job) -> Result<bool> {
        let conn = self.read()?;
        let mut stmt = conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM files WHERE id = ?1 AND version = ?2 AND path = ?3)",
        )?;
        let path = paths::to_text(&job.path);
        Ok(stmt.query_row(params![job.key.id, job.key.version, path], |r| r.get(0))?)
    }

    pub fn has_pending(&self, state: State) -> Result<bool> {
        let conn = self.read()?;
        let mut stmt =
            conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM files WHERE state = ?1)")?;
        Ok(stmt.query_row([state as i64], |r| r.get(0))?)
    }

    /// Guarda lo leído, todo junto. De los archivos que hayan cambiado mientras
    /// tanto no toca nada. Devuelve cuántos ha guardado.
    pub fn finish_all(&self, done: &[Finished]) -> Result<usize> {
        self.write(|tx| {
            // El siguiente paso (el OCR) empieza con sus propios intentos.
            let mut file = tx.prepare_cached(
                "UPDATE files SET state = ?3, attempts = 0 WHERE id = ?1 AND version = ?2",
            )?;
            let mut doc =
                tx.prepare_cached("UPDATE docs SET body = ?2 WHERE id = ?1 AND body <> ?2")?;
            let mut saved = 0;
            for Finished { key, state, body } in done {
                let current = file.execute(params![key.id, key.version, *state as i64])? == 1;
                if current && let Some(body) = body {
                    doc.execute(params![key.id, body])?;
                }
                saved += usize::from(current);
            }
            Ok(saved)
        })
    }

    #[cfg(test)]
    pub(crate) fn finish(&self, key: Key, state: State, body: Option<&str>) -> Result<bool> {
        let done = Finished { key, state, body: body.map(str::to_owned) };
        Ok(self.finish_all(&[done])? == 1)
    }

    /// Una página ya leída puede estar vacía. Solo se infieren las pendientes
    /// del texto digital la primera vez, también al migrar de la versión 1.
    pub(crate) fn pending_pages(&self, key: Key, body: &str) -> Result<Vec<usize>> {
        self.note(|tx| {
            let start: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND version=?2 AND state=1)
                AND NOT EXISTS(SELECT 1 FROM ocr_pages WHERE file=?1)",
                [key.id, key.version],
                |r| r.get(0),
            )?;
            if start {
                let mut insert = tx.prepare("INSERT INTO ocr_pages(file,page) VALUES (?,?)")?;
                for page in
                    crate::extract::pdf::pages_without_text(body).take(crate::ocr::MAX_PDF_PAGES)
                {
                    insert.execute(params![key.id, page as i64])?;
                }
            }
            let mut stmt =
                tx.prepare("SELECT page FROM ocr_pages WHERE file=? AND attempts<? ORDER BY page")?;
            Ok(stmt
                .query_map([key.id, MAX_ATTEMPTS], |r| r.get::<_, u32>(0).map(|i| i as usize))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Confirma el cuerpo y el progreso juntos. Devuelve si queda trabajo.
    pub(crate) fn save_page(&self, key: Key, page: usize, body: Option<&str>) -> Result<bool> {
        self.write(|tx| {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE id=? AND version=?)",
                [key.id, key.version],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(false);
            }
            if let Some(body) = body {
                let count = body.split('\x0c').count();
                tx.execute(
                    "UPDATE docs SET body=?2 WHERE id=?1 AND body<>?2",
                    params![key.id, body],
                )?;
                tx.execute(
                    "DELETE FROM ocr_pages WHERE file=? AND (page=? OR page>=?)",
                    params![key.id, page as i64, count as i64],
                )?;
            } else {
                tx.execute(
                    "UPDATE ocr_pages SET attempts=attempts+1 WHERE file=? AND page=?",
                    params![key.id, page as i64],
                )?;
            }
            let min: Option<i64> =
                tx.query_row("SELECT min(attempts) FROM ocr_pages WHERE file=?", [key.id], |r| {
                    r.get(0)
                })?;
            let state = match min {
                None => State::Ocr,
                Some(n) if n >= MAX_ATTEMPTS => State::Failed,
                _ => return Ok(true),
            };
            tx.execute(
                "UPDATE files SET state=?,attempts=0 WHERE id=?",
                params![state as i64, key.id],
            )?;
            Ok(false)
        })
    }

    pub fn fail(&self, key: Key) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE files SET state = ?3 WHERE id = ?1 AND version = ?2 AND attempts >= ?4",
                params![key.id, key.version, State::Failed as i64, MAX_ATTEMPTS],
            )?;
            Ok(())
        })
    }

    /// El archivo no está donde decía el trabajo. Si es que se movió, vuelve a
    /// la cola en su sitio nuevo.
    pub fn discard(&self, job: &Job) -> Result<()> {
        let deleted = self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM files WHERE id = ?1 AND version = ?2 AND path = ?3",
                params![job.key.id, job.key.version, paths::to_text(&job.path)],
            )?)
        })?;
        if deleted == 0 { self.release(&[job.key]) } else { Ok(()) }
    }

    /// Devuelve a la cola trabajo que se interrumpió, sin contarlo como intento
    /// fallido.
    pub fn release(&self, keys: &[Key]) -> Result<()> {
        self.note(|tx| {
            for key in keys {
                tx.execute(
                    "UPDATE files SET attempts = MAX(attempts - 1, 0)
                     WHERE id = ?1 AND version = ?2",
                    [key.id, key.version],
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
                "UPDATE ocr_pages SET attempts=0 WHERE file IN (SELECT id FROM files WHERE state=?)",
                [State::Failed as i64],
            )?;
            tx.execute(
                "UPDATE files SET state = CASE WHEN kind=?1 OR EXISTS(
                     SELECT 1 FROM ocr_pages WHERE file=files.id
                 ) THEN 1 ELSE 0 END, attempts = 0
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
        self.note(|tx| {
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
        if counts.failed > 0 && self.inner.writer.is_some() {
            counts.failed_pages = conn.query_row(
                "SELECT count(*) FROM ocr_pages JOIN files ON file=id WHERE state=?",
                [State::Failed as i64],
                |r| r.get::<_, i64>(0),
            )? as u64;
        }
        Ok(counts)
    }

    pub fn optimize(&self) {
        if let Some(writer) = &self.inner.writer {
            let _ = lock(writer).execute_batch("PRAGMA optimize;");
        }
    }
}

/// Un PDF que espera al OCR ya se empezó a leer; una imagen (`kind` 3), no.
const KNOWN: &str = "id, version, size, mtime, nanos,
    attempts = 0 AND state = CASE kind WHEN 3 THEN 1 ELSE 0 END";

fn known(row: &rusqlite::Row) -> rusqlite::Result<Known> {
    Ok(Known {
        key: Key { id: row.get(0)?, version: row.get(1)? },
        size: row.get(2)?,
        mtime: row.get(3)?,
        nanos: row.get(4)?,
        untouched: row.get(5)?,
    })
}

fn is_corrupt(err: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    err.downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code)
        .is_some_and(|code| matches!(code, DatabaseCorrupt | NotADatabase))
}

/// El índice es de una Lupa posterior a esta. No se toca.
#[derive(Debug)]
pub struct NewerIndex(i64);

impl std::fmt::Display for NewerIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "el índice es de una versión más nueva de Lupa (esquema {}, y esta entiende hasta el \
             {}); actualiza Lupa para usarlo",
            self.0,
            SCHEMA.len()
        )
    }
}

impl std::error::Error for NewerIndex {}

fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Devuelve cuántos pasos de [`SCHEMA`] tiene ya dados.
fn check_version(version: i64) -> Result<usize> {
    match usize::try_from(version) {
        Ok(done) if done <= SCHEMA.len() => Ok(done),
        _ => Err(NewerIndex(version).into()),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Se guarda una sola copia: la siguiente ocupa su lugar.
fn set_aside(path: &Path, backup: &Path) -> std::io::Result<()> {
    // El diario va con ella: puede tener lo último que se escribió.
    let _ = std::fs::remove_file(with_suffix(backup, "-wal"));
    let _ = std::fs::rename(with_suffix(path, "-wal"), with_suffix(backup, "-wal"));
    let _ = std::fs::remove_file(with_suffix(path, "-shm"));
    std::fs::rename(path, backup)
}

fn open_writer(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    // Antes que nada, y sin escribir: un índice más nuevo se queda como está.
    check_version(schema_version(&conn)?)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA wal_autocheckpoint = 4000;
         PRAGMA journal_size_limit = 16777216;",
    )?;
    let tx = conn.transaction()?;
    let done = check_version(schema_version(&tx)?)?;
    if done < SCHEMA.len() {
        for step in &SCHEMA[done..] {
            tx.execute_batch(step)?;
        }
        tx.pragma_update(None, "user_version", SCHEMA.len() as i64)?;
    }
    tx.commit()?;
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
    // Compara como el resto de la búsqueda; `lower` y `LIKE` no saben de tildes.
    conn.create_scalar_function(
        "name_has",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let (name, wanted) = (ctx.get_raw(0).as_str()?, ctx.get_raw(1).as_str()?);
            Ok(fold(name).contains(wanted))
        },
    )?;
    Ok(conn)
}

/// Rango de rutas contenidas en `dir`. Aprovecha el índice, cosa que `LIKE` no
/// haría, y no tiene comodines que escapar.
fn prefix_range(dir: &Path) -> (String, String) {
    let dir = paths::to_text(dir);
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
            nanos: 0,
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
        assert_eq!(store.delete_path(Path::new(&sep("/r/a"))).unwrap(), 2);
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
        assert_eq!(
            store.claim(State::PendingText, &[]).unwrap().unwrap().path,
            Path::new("/r/a.txt")
        );
    }

    #[test]
    fn files_that_crash_are_set_aside() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.pdf", State::PendingText)]).unwrap();
        let key = store.claim(State::PendingText, &[]).unwrap().unwrap().key;
        store.release(&[key]).unwrap();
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
        let second = store.claim(State::PendingText, &[first.key]).unwrap().unwrap();
        assert_ne!(first.key, second.key);
        assert!(store.claim(State::PendingText, &[first.key, second.key]).unwrap().is_none());
    }

    #[test]
    fn renaming_keeps_the_text() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        let key = store.known("/r/a.txt").unwrap().unwrap().key;
        store.finish(key, State::Text, Some("contenido")).unwrap();
        let from = Path::new("/r/a.txt");
        assert!(store.rename(from, &file("/r/b.txt", State::PendingText)).unwrap());
        assert!(store.known("/r/a.txt").unwrap().is_none());
        assert_eq!(store.known("/r/b.txt").unwrap().unwrap().key, key);
        assert_eq!(store.body(key.id).unwrap(), "contenido");
        check_integrity(&store);
    }

    #[test]
    fn renaming_the_unknown_keeps_what_was_there() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        let moved = store.rename(Path::new("/r/tmp.txt"), &file("/r/a.txt", State::PendingText));
        assert!(!moved.unwrap());
        assert!(store.known("/r/a.txt").unwrap().is_some());
    }

    #[test]
    fn late_results_never_reach_another_file() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/foto.png", State::PendingOcr)]).unwrap();
        let old = store.claim(State::PendingOcr, &[]).unwrap().unwrap();
        assert!(store.is_current(&old).unwrap());

        // Se borra y otro archivo hereda su número de fila.
        store.delete_path(&old.path).unwrap();
        store.upsert(&[file("/r/otro.txt", State::PendingText)]).unwrap();
        let new = store.claim(State::PendingText, &[]).unwrap().unwrap();
        assert_eq!(old.key.id, new.key.id, "la prueba necesita que coincidan");
        assert!(!store.is_current(&old).unwrap());

        assert!(!store.finish(old.key, State::Ocr, Some("texto de la foto")).unwrap());
        store.delete(&[old.key]).unwrap();
        store.discard(&old).unwrap();
        for _ in 0..5 {
            store.fail(old.key).unwrap();
            store.release(&[old.key]).unwrap();
        }
        assert_eq!(store.body(new.key.id).unwrap(), "");
        assert_eq!(attempts(&store), 1, "el intento del nuevo sigue contado");
        assert_eq!(store.counts().unwrap().pending_text, 1);
        assert!(store.finish(new.key, State::Text, Some("propio")).unwrap());
    }

    #[test]
    fn late_results_never_overwrite_an_edit_or_a_rebuild() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        let old = store.claim(State::PendingText, &[]).unwrap().unwrap();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        assert!(!store.finish(old.key, State::Text, Some("viejo")).unwrap());

        // La versión nueva se puede leer aunque aún se esté con la vieja.
        let edited = store.claim(State::PendingText, &[old.key]).unwrap().unwrap();
        store.clear().unwrap();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        assert!(!store.finish(edited.key, State::Text, Some("viejo")).unwrap());
        assert_eq!(attempts(&store), 0);
        assert_eq!(store.counts().unwrap().pending_text, 1);
    }

    #[test]
    fn a_file_moved_while_reading_goes_back_to_the_queue() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.png", State::PendingOcr)]).unwrap();
        let job = store.claim(State::PendingOcr, &[]).unwrap().unwrap();
        store.rename(&job.path, &file("/r/b.png", State::PendingOcr)).unwrap();
        assert!(!store.is_current(&job).unwrap());
        store.discard(&job).unwrap();
        assert_eq!(attempts(&store), 0);
        let again = store.claim(State::PendingOcr, &[]).unwrap().unwrap();
        assert_eq!(again.path, Path::new("/r/b.png"));
    }

    fn attempts(store: &Store) -> i64 {
        let conn = store.read().unwrap();
        conn.query_row("SELECT attempts FROM files", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn only_what_can_be_searched_moves_the_revision() {
        let (_dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        let seen = store.revision();
        let job = store.claim(State::PendingText, &[]).unwrap().unwrap();
        store.record_open("/r/a.txt", 5).unwrap();
        assert_eq!(store.revision(), seen);
        store.finish(job.key, State::Text, Some("algo")).unwrap();
        assert!(store.revision() > seen);
    }

    #[test]
    fn corrupt_index_is_set_aside_and_rebuilt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        for text in ["esto no es una base de datos, ni de lejos", "y esto tampoco, para nada"] {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(with_suffix(&path, suffix));
            }
            std::fs::write(&path, text).unwrap();
            assert!(Store::open_read_only(&path).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "consultar no repara");
            assert_eq!(Store::open(&path).unwrap().counts().unwrap(), Counts::default());
            assert_eq!(std::fs::read_to_string(dir.path().join("index.db.bak")).unwrap(), text);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "una copia como mucho");
    }

    #[test]
    fn newer_index_is_left_alone() {
        let (dir, store) = temp();
        store.upsert(&[file("/r/a.txt", State::PendingText)]).unwrap();
        store.record_open("/r/a.txt", 5).unwrap();
        store.write(|tx| Ok(tx.pragma_update(None, "user_version", 99)?)).unwrap();
        drop(store);
        let path = dir.path().join("index.db");
        let before = std::fs::read(&path).unwrap();
        for opened in [Store::open(&path), Store::open_read_only(&path)] {
            assert!(opened.err().unwrap().is::<NewerIndex>());
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn read_only_neither_creates_nor_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        assert!(Store::open_read_only(&path).is_err());
        assert!(!path.exists());

        std::fs::write(&path, INDEX_V1).unwrap();
        let store = Store::open_read_only(&path).unwrap();
        assert_eq!(store.counts().unwrap().files, 3);
        let found = crate::search::search(&store, &crate::Query::parse("camion"), 5).unwrap();
        assert_eq!(found.hits[0].name, "papel.png");
        assert!(store.clear().is_err());
        drop(store);
        assert_eq!(std::fs::read(&path).unwrap(), INDEX_V1);
    }

    /// Hecho con Lupa 0.2.0: un documento, una imagen leída por el OCR, un
    /// archivo dañado y una entrada en el historial.
    const INDEX_V1: &[u8] = include_bytes!("../testdata/index-v1.db");

    #[test]
    fn index_from_0_2_0_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        std::fs::write(&path, INDEX_V1).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(schema_version(&store.read().unwrap()).unwrap(), 2);
        assert_eq!(
            store
                .read()
                .unwrap()
                .query_row("SELECT count(*) FROM ocr_pages", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );

        let counts = store.counts().unwrap();
        assert_eq!((counts.files, counts.readable, counts.failed), (3, 2, 1));
        assert_eq!((counts.pending_text, counts.pending_ocr), (0, 0), "nada se vuelve a leer");
        let image = store.known("/ejemplo/docs/papel.png").unwrap().unwrap();
        assert!(store.body(image.key.id).unwrap().contains("Mañana llegará el camión"));
        assert_eq!((image.mtime, image.nanos), (1_767_254_400, None));
        let opened: i64 = store
            .read()
            .unwrap()
            .query_row("SELECT count FROM opens WHERE path LIKE '%cuentas.txt'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(opened, 3);
        check_integrity(&store);

        store.complete_times(&[(image.key, 700)]).unwrap();
        assert_eq!(store.known("/ejemplo/docs/papel.png").unwrap().unwrap().nanos, Some(700));
        drop(store);
        assert_eq!(
            Store::open(&path).unwrap().counts().unwrap(),
            counts,
            "y solo se migra una vez"
        );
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
