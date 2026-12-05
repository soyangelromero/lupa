use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, WaitTimeoutResult};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, DEFAULT_MAX_OCR_FILE_BYTES};
use crate::db::queries::{FileRecord, LayerStatus};
use crate::db::Database;
use crate::error::AppResult;
use crate::extractors::{truncate_to_max_chars, MAX_INDEXED_CHARS};
use crate::ocr::OcrEngine;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OcrStatus {
    pub engine_available: bool,
    pub running: bool,
    pub paused: bool,
    pub active_workers: usize,
    pub concurrency: usize,
    pub processed_count: u64,
    pub failed_count: u64,
    pub pending_count: i64,
    pub current_file: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Default)]
struct WakeState {
    has_work: bool,
    paused: bool,
    shutdown: bool,
}

#[derive(Clone)]
pub struct OcrService {
    engine: Arc<dyn OcrEngine>,
    db: Database,
    inter_item_delay: Duration,
    wake: Arc<(Mutex<WakeState>, Condvar)>,
    max_ocr_file_bytes: Arc<AtomicU64>,
    in_flight: Arc<Mutex<HashSet<i64>>>,
    status: Arc<RwLock<OcrStatus>>,
    workers: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl OcrService {
    pub fn new(db: Database) -> Self {
        Self::with_engine(db, crate::ocr::default_engine())
    }

    pub fn with_engine(db: Database, engine: Arc<dyn OcrEngine>) -> Self {
        Self {
            engine,
            db,
            inter_item_delay: Duration::from_millis(100),
            wake: Arc::new((Mutex::new(WakeState::default()), Condvar::new())),
            max_ocr_file_bytes: Arc::new(AtomicU64::new(DEFAULT_MAX_OCR_FILE_BYTES)),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            status: Arc::new(RwLock::new(OcrStatus::default())),
            workers: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_inter_item_delay(mut self, delay: Duration) -> Self {
        self.inter_item_delay = delay;
        self
    }

    pub fn start(&self, config: AppConfig) {
        self.stop();
        self.max_ocr_file_bytes
            .store(config.max_ocr_file_bytes, Ordering::Relaxed);

        if !self.engine.is_available() {
            self.update_status(|s| {
                s.engine_available = false;
                s.running = false;
                s.concurrency = 0;
                s.active_workers = 0;
                s.current_file = None;
            });
            return;
        }

        let concurrency = config.ocr_concurrency.clamp(1, 4);
        {
            let (lock, cvar) = &*self.wake;
            let mut wake = lock_mutex(lock);
            wake.shutdown = false;
            wake.has_work = true;
            cvar.notify_all();
        }

        self.update_status(|s| {
            s.engine_available = true;
            s.running = true;
            s.concurrency = concurrency;
        });

        let mut spawned = Vec::with_capacity(concurrency);
        for idx in 0..concurrency {
            let db = self.db.clone();
            let engine = Arc::clone(&self.engine);
            let inter_item_delay = self.inter_item_delay;
            let wake = Arc::clone(&self.wake);
            let max_ocr_file_bytes = Arc::clone(&self.max_ocr_file_bytes);
            let in_flight = Arc::clone(&self.in_flight);
            let status = Arc::clone(&self.status);

            let res = std::thread::Builder::new()
                .name(format!("lupa-ocr-{idx}"))
                .spawn(move || {
                    worker_loop(
                        db,
                        engine,
                        inter_item_delay,
                        wake,
                        max_ocr_file_bytes,
                        in_flight,
                        status,
                    );
                });

            match res {
                Ok(handle) => spawned.push(handle),
                Err(err) => {
                    tracing::warn!("Failed to spawn OCR worker lupa-ocr-{idx}: {err}");
                    self.update_status(|s| {
                        s.last_error = Some(format!("Failed to spawn OCR worker: {err}"));
                    });
                }
            }
        }

        let actual_spawned = spawned.len();
        {
            let mut workers = lock_mutex(&self.workers);
            *workers = spawned;
        }

        if actual_spawned == 0 {
            self.update_status(|s| {
                s.running = false;
                s.concurrency = 0;
            });
        } else if actual_spawned != concurrency {
            self.update_status(|s| {
                s.concurrency = actual_spawned;
            });
        }
    }

    pub fn notify_new_work(&self) {
        let (lock, cvar) = &*self.wake;
        let mut wake = lock_mutex(lock);
        wake.has_work = true;
        cvar.notify_all();
    }

    pub fn pause(&self) -> OcrStatus {
        {
            let (lock, cvar) = &*self.wake;
            let mut wake = lock_mutex(lock);
            wake.paused = true;
            cvar.notify_all();
        }
        self.update_status(|s| {
            s.paused = true;
        });
        self.get_status()
    }

    pub fn resume(&self) -> OcrStatus {
        {
            let (lock, cvar) = &*self.wake;
            let mut wake = lock_mutex(lock);
            wake.paused = false;
            wake.has_work = true;
            cvar.notify_all();
        }
        self.update_status(|s| {
            s.paused = false;
        });
        self.get_status()
    }

    pub fn reload_config(&self, config: AppConfig) -> OcrStatus {
        self.stop();
        self.max_ocr_file_bytes
            .store(config.max_ocr_file_bytes, Ordering::Relaxed);
        self.start(config);
        self.get_status()
    }

    pub fn get_status(&self) -> OcrStatus {
        let mut snapshot = self.read_status();
        snapshot.pending_count = self
            .db
            .get_stats()
            .map(|s| s.pending_ocr_files)
            .unwrap_or(0);
        snapshot
    }

    pub fn stop(&self) {
        {
            let (lock, cvar) = &*self.wake;
            let mut wake = lock_mutex(lock);
            wake.shutdown = true;
            cvar.notify_all();
        }

        let handles = {
            let mut workers = lock_mutex(&self.workers);
            std::mem::take(&mut *workers)
        };

        for handle in handles {
            if handle.join().is_err() {
                tracing::warn!("OCR worker thread panicked during shutdown");
            }
        }

        self.update_status(|s| {
            s.running = false;
            s.active_workers = 0;
            s.current_file = None;
        });
    }

    fn read_status(&self) -> OcrStatus {
        match self.status.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn update_status<F>(&self, f: F)
    where
        F: FnOnce(&mut OcrStatus),
    {
        update_status_arc(&self.status, f);
    }
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn wait_timeout_unpoisoned<'a, T>(
    cvar: &Condvar,
    guard: MutexGuard<'a, T>,
    duration: Duration,
) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
    match cvar.wait_timeout(guard, duration) {
        Ok(res) => res,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn update_status_arc<F>(status: &RwLock<OcrStatus>, f: F)
where
    F: FnOnce(&mut OcrStatus),
{
    match status.write() {
        Ok(mut guard) => f(&mut guard),
        Err(poisoned) => {
            let mut guard = poisoned.into_inner();
            f(&mut guard);
        }
    }
}

struct InFlightGuard {
    id: i64,
    in_flight: Arc<Mutex<HashSet<i64>>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut set = lock_mutex(&self.in_flight);
        set.remove(&self.id);
    }
}

struct ActiveWorkerGuard {
    status: Arc<RwLock<OcrStatus>>,
    file_name: String,
}

impl ActiveWorkerGuard {
    fn new(status: Arc<RwLock<OcrStatus>>, file_name: String) -> Self {
        update_status_arc(&status, |s| {
            s.active_workers += 1;
            s.current_file = Some(file_name.clone());
        });
        Self { status, file_name }
    }
}

impl Drop for ActiveWorkerGuard {
    fn drop(&mut self) {
        update_status_arc(&self.status, |s| {
            s.active_workers = s.active_workers.saturating_sub(1);
            if s.active_workers == 0
                || s.current_file.as_deref() == Some(self.file_name.as_str())
            {
                s.current_file = None;
            }
        });
    }
}

fn claim_next_pending(
    db: &Database,
    in_flight: &Arc<Mutex<HashSet<i64>>>,
) -> AppResult<Option<(FileRecord, InFlightGuard)>> {
    let mut guard = lock_mutex(in_flight);
    let limit = guard.len().saturating_add(4);
    let candidates = db.next_pending_ocr(limit)?;
    for record in candidates {
        if !guard.contains(&record.id) {
            let id = record.id;
            guard.insert(id);
            return Ok(Some((
                record,
                InFlightGuard {
                    id,
                    in_flight: Arc::clone(in_flight),
                },
            )));
        }
    }
    Ok(None)
}

fn worker_loop(
    db: Database,
    engine: Arc<dyn OcrEngine>,
    inter_item_delay: Duration,
    wake: Arc<(Mutex<WakeState>, Condvar)>,
    max_ocr_file_bytes: Arc<AtomicU64>,
    in_flight: Arc<Mutex<HashSet<i64>>>,
    status: Arc<RwLock<OcrStatus>>,
) {
    crate::ocr::init_worker_thread();

    loop {
        {
            let (lock, cvar) = &*wake;
            let mut guard = lock_mutex(lock);
            if guard.shutdown {
                break;
            }
            if guard.paused {
                let _ = wait_timeout_unpoisoned(cvar, guard, Duration::from_secs(5));
                continue;
            }
            // Clear has_work before querying SQLite so any notify_new_work() arriving
            // concurrently with claim_next_pending is not lost.
            guard.has_work = false;
        }

        let claimed = match claim_next_pending(&db, &in_flight) {
            Ok(item) => item,
            Err(err) => {
                tracing::warn!("Failed to query next pending OCR item: {err}");
                update_status_arc(&status, |s| {
                    s.last_error = Some(err.to_string());
                });
                None
            }
        };

        let Some((record, in_flight_guard)) = claimed else {
            let (lock, cvar) = &*wake;
            let guard = lock_mutex(lock);
            if guard.shutdown {
                break;
            }
            if !guard.has_work && !guard.paused {
                let _ = wait_timeout_unpoisoned(cvar, guard, Duration::from_secs(5));
            }
            continue;
        };

        let path = PathBuf::from(&record.path);
        if !path.exists() {
            let _ = db.delete_file_by_path(&record.path);
            drop(in_flight_guard);
            continue;
        }

        let size = std::fs::metadata(&path)
            .map(|m| m.len())
            .unwrap_or_else(|_| u64::try_from(record.size_bytes).unwrap_or(0));
        if size > max_ocr_file_bytes.load(Ordering::Relaxed) {
            let _ = db.update_file_content(record.id, "", LayerStatus::Metadata.as_i32(), false);
            drop(in_flight_guard);
            continue;
        }

        let active_guard = ActiveWorkerGuard::new(Arc::clone(&status), record.name.clone());

        let ocr_result = std::panic::catch_unwind(AssertUnwindSafe(|| engine.extract_text(&path)));
        match ocr_result {
            Ok(Ok(text)) => {
                let truncated = truncate_to_max_chars(&text, MAX_INDEXED_CHARS);
                match db.update_file_content(
                    record.id,
                    &truncated,
                    LayerStatus::OcrDone.as_i32(),
                    false,
                ) {
                    Ok(()) => {
                        update_status_arc(&status, |s| {
                            s.processed_count += 1;
                            s.last_error = None;
                        });
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Failed to store OCR result for {}: {err}",
                            path.display()
                        );
                        let _ = db.mark_file_error(record.id, true);
                        update_status_arc(&status, |s| {
                            s.failed_count += 1;
                            s.last_error = Some(err.to_string());
                        });
                    }
                }
            }
            Ok(Err(err)) => {
                tracing::warn!("OCR failed for {}: {err}", path.display());
                let _ = db.mark_file_error(record.id, true);
                update_status_arc(&status, |s| {
                    s.failed_count += 1;
                    s.last_error = Some(err.to_string());
                });
            }
            Err(_) => {
                tracing::warn!("OCR panicked on {}", path.display());
                let _ = db.mark_file_error(record.id, true);
                update_status_arc(&status, |s| {
                    s.failed_count += 1;
                    s.last_error = Some(format!("OCR panicked on {}", path.display()));
                });
            }
        }

        drop(active_guard);
        drop(in_flight_guard);

        if !inter_item_delay.is_zero() {
            let (lock, cvar) = &*wake;
            let mut guard = lock_mutex(lock);
            let deadline = Instant::now() + inter_item_delay;
            while !guard.shutdown {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let (next_guard, timeout_res) = wait_timeout_unpoisoned(cvar, guard, remaining);
                guard = next_guard;
                if timeout_res.timed_out() {
                    break;
                }
            }
            if guard.shutdown {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tempfile::tempdir;

    use crate::db::queries::{FileMetadataInput, UpsertOutcome};
    use crate::error::AppError;
    use crate::search::{search, SearchOptions};

    struct MockOcrEngine {
        available: AtomicBool,
        delay: Duration,
        responses: Mutex<HashMap<PathBuf, AppResult<String>>>,
        processed: Mutex<Vec<PathBuf>>,
        active: AtomicUsize,
        max_concurrent: AtomicUsize,
    }

    impl MockOcrEngine {
        fn new(available: bool) -> Self {
            Self {
                available: AtomicBool::new(available),
                delay: Duration::ZERO,
                responses: Mutex::new(HashMap::new()),
                processed: Mutex::new(Vec::new()),
                active: AtomicUsize::new(0),
                max_concurrent: AtomicUsize::new(0),
            }
        }

        fn with_delay(mut self, delay: Duration) -> Self {
            self.delay = delay;
            self
        }

        fn set_response(&self, path: PathBuf, result: AppResult<String>) {
            self.responses.lock().unwrap().insert(path, result);
        }

        fn processed_paths(&self) -> Vec<PathBuf> {
            self.processed.lock().unwrap().clone()
        }

        fn max_concurrent(&self) -> usize {
            self.max_concurrent.load(Ordering::SeqCst)
        }
    }

    impl OcrEngine for MockOcrEngine {
        fn extract_text(&self, path: &Path) -> AppResult<String> {
            let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_concurrent.fetch_max(current, Ordering::SeqCst);

            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }

            self.processed.lock().unwrap().push(path.to_path_buf());
            let result = self
                .responses
                .lock()
                .unwrap()
                .get(path)
                .map(|res| match res {
                    Ok(text) => Ok(text.clone()),
                    Err(err) => Err(AppError::Ocr(err.to_string())),
                })
                .unwrap_or_else(|| Ok(format!("text from {}", path.display())));

            self.active.fetch_sub(1, Ordering::SeqCst);
            result
        }

        fn is_available(&self) -> bool {
            self.available.load(Ordering::SeqCst)
        }
    }

    fn insert_pending_image(db: &Database, path: &Path, mtime_secs: i64) -> i64 {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_lowercase();
        let parent_dir = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size_bytes = fs::metadata(path)
            .map(|m| m.len() as i64)
            .unwrap_or(128);

        let input = FileMetadataInput {
            path: path.to_string_lossy().into_owned(),
            name,
            ext,
            parent_dir,
            size_bytes,
            mtime_secs,
            needs_ocr: true,
        };

        match db.upsert_file_metadata(&input).unwrap() {
            UpsertOutcome::Inserted(id) | UpsertOutcome::Updated(id) => id,
            UpsertOutcome::Unchanged(id) => id,
        }
    }

    fn wait_until<F>(timeout: Duration, condition: F)
    where
        F: Fn() -> bool,
    {
        let deadline = Instant::now() + timeout;
        while !condition() {
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for OCR worker condition"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn lifo_queue_processes_newest_first_and_updates_fts5() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();

        let p100 = dir.path().join("scan_100.png");
        let p300 = dir.path().join("scan_300.png");
        let p200 = dir.path().join("scan_200.png");
        fs::write(&p100, b"png-100").unwrap();
        fs::write(&p300, b"png-300").unwrap();
        fs::write(&p200, b"png-200").unwrap();

        insert_pending_image(&db, &p100, 100);
        insert_pending_image(&db, &p300, 300);
        insert_pending_image(&db, &p200, 200);

        let engine = Arc::new(MockOcrEngine::new(true));
        engine.set_response(
            p100.clone(),
            Ok("Receipt 100 archivo historico".to_string()),
        );
        engine.set_response(
            p300.clone(),
            Ok("Factura reciente 300 presupuesto Q4".to_string()),
        );
        engine.set_response(
            p200.clone(),
            Ok("Contrato 200 firmado en oficina".to_string()),
        );

        let service = OcrService::with_engine(db.clone(), engine.clone())
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 1,
            ..AppConfig::default()
        };
        service.start(config);

        wait_until(Duration::from_secs(5), || {
            let stats = db.get_stats().unwrap();
            stats.ocr_done_files == 3 && stats.pending_ocr_files == 0
        });
        service.stop();

        let order = engine.processed_paths();
        assert_eq!(order, vec![p300.clone(), p200.clone(), p100.clone()]);

        let resp = search(&db, "presupuesto", SearchOptions::default()).unwrap();
        assert_eq!(resp.results.len(), 1);
        assert_eq!(resp.results[0].name, "scan_300.png");
        assert!(resp.results[0]
            .content_snippet
            .contains("<mark>presupuesto</mark>"));

        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn concurrency_cap_prevents_duplicates_and_limits_parallelism() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();
        let engine = Arc::new(MockOcrEngine::new(true).with_delay(Duration::from_millis(25)));

        let mut paths = Vec::new();
        for i in 0..6 {
            let p = dir.path().join(format!("img_{i}.png"));
            fs::write(&p, format!("bytes-{i}")).unwrap();
            insert_pending_image(&db, &p, 1000 + i as i64);
            engine.set_response(p.clone(), Ok(format!("OCR text {i}")));
            paths.push(p);
        }

        let service = OcrService::with_engine(db.clone(), engine.clone())
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 2,
            ..AppConfig::default()
        };
        service.start(config);

        wait_until(Duration::from_secs(5), || {
            let stats = db.get_stats().unwrap();
            stats.ocr_done_files == 6 && stats.pending_ocr_files == 0
        });
        service.stop();

        assert!(
            engine.max_concurrent() <= 2,
            "Expected max_concurrent <= 2, got {}",
            engine.max_concurrent()
        );

        let processed = engine.processed_paths();
        assert_eq!(processed.len(), 6);
        let unique: HashSet<PathBuf> = processed.into_iter().collect();
        assert_eq!(unique.len(), 6);

        for p in paths {
            let rec = db
                .get_file_by_path(&p.to_string_lossy())
                .unwrap()
                .unwrap();
            assert_eq!(rec.layer_status, LayerStatus::OcrDone.as_i32());
            assert!(!rec.needs_ocr);
        }
    }

    #[test]
    fn corrupt_image_hits_retry_cap_without_starving_valid_images() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();

        let corrupt_path = dir.path().join("corrupt.png");
        let valid_path = dir.path().join("valid.png");
        fs::write(&corrupt_path, b"not-an-image").unwrap();
        fs::write(&valid_path, b"valid-image").unwrap();

        // Newer mtime on corrupt image so LIFO tries it first.
        insert_pending_image(&db, &valid_path, 100);
        insert_pending_image(&db, &corrupt_path, 500);

        let engine = Arc::new(MockOcrEngine::new(true));
        engine.set_response(
            corrupt_path.clone(),
            Err(AppError::Ocr("corrupt image header".to_string())),
        );
        engine.set_response(valid_path.clone(), Ok("Readable valid scan".to_string()));

        let service = OcrService::with_engine(db.clone(), engine)
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 1,
            ..AppConfig::default()
        };
        service.start(config);

        wait_until(Duration::from_secs(5), || {
            let stats = db.get_stats().unwrap();
            stats.ocr_done_files == 1 && stats.error_files == 1 && stats.pending_ocr_files == 0
        });

        let status = service.get_status();
        assert_eq!(status.processed_count, 1);
        assert_eq!(status.failed_count, 3);
        service.stop();

        let corrupt_rec = db
            .get_file_by_path(&corrupt_path.to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(corrupt_rec.ocr_attempts, 3);
        assert_eq!(corrupt_rec.layer_status, LayerStatus::SkippedOrError.as_i32());

        let valid_rec = db
            .get_file_by_path(&valid_path.to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(valid_rec.layer_status, LayerStatus::OcrDone.as_i32());
        assert_eq!(valid_rec.content, "Readable valid scan");
    }

    #[test]
    fn missing_file_on_disk_is_removed_cleanly_without_error() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();

        let ghost_path = dir.path().join("deleted_before_ocr.png");
        fs::write(&ghost_path, b"temp").unwrap();
        insert_pending_image(&db, &ghost_path, 250);
        fs::remove_file(&ghost_path).unwrap();

        let engine = Arc::new(MockOcrEngine::new(true));
        let service = OcrService::with_engine(db.clone(), engine.clone())
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 1,
            ..AppConfig::default()
        };
        service.start(config);

        wait_until(Duration::from_secs(5), || {
            db.get_file_by_path(&ghost_path.to_string_lossy())
                .unwrap()
                .is_none()
        });

        let status = service.get_status();
        assert_eq!(status.failed_count, 0);
        assert_eq!(status.processed_count, 0);
        assert_eq!(status.pending_count, 0);
        assert!(engine.processed_paths().is_empty());
        service.stop();
    }

    #[test]
    fn pause_and_resume_lifecycle() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();
        let engine = Arc::new(MockOcrEngine::new(true));

        let service = OcrService::with_engine(db.clone(), engine.clone())
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 1,
            ..AppConfig::default()
        };

        let paused_status = service.pause();
        assert!(paused_status.paused);
        service.start(config);

        let img_path = dir.path().join("paused_item.png");
        fs::write(&img_path, b"img").unwrap();
        insert_pending_image(&db, &img_path, 100);
        engine.set_response(img_path.clone(), Ok("Resumed text".to_string()));
        service.notify_new_work();

        std::thread::sleep(Duration::from_millis(60));
        let mid_status = service.get_status();
        assert!(mid_status.paused);
        assert_eq!(mid_status.pending_count, 1);
        assert_eq!(mid_status.processed_count, 0);
        assert!(engine.processed_paths().is_empty());

        let resumed_status = service.resume();
        assert!(!resumed_status.paused);

        wait_until(Duration::from_secs(5), || {
            let stats = db.get_stats().unwrap();
            stats.ocr_done_files == 1 && stats.pending_ocr_files == 0
        });

        service.stop();
        let stopped_status = service.get_status();
        assert!(!stopped_status.running);
        assert_eq!(stopped_status.active_workers, 0);
        assert_eq!(stopped_status.current_file, None);
    }

    #[test]
    fn unavailable_engine_does_not_spawn_or_burn_retries() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();

        let img_path = dir.path().join("queued.png");
        fs::write(&img_path, b"img").unwrap();
        insert_pending_image(&db, &img_path, 100);

        let engine = Arc::new(MockOcrEngine::new(false));
        let service = OcrService::with_engine(db.clone(), engine.clone())
            .with_inter_item_delay(Duration::ZERO);
        let config = AppConfig {
            ocr_concurrency: 2,
            ..AppConfig::default()
        };
        service.start(config);

        let status = service.get_status();
        assert!(!status.engine_available);
        assert!(!status.running);
        assert_eq!(status.concurrency, 0);
        assert_eq!(status.pending_count, 1);

        std::thread::sleep(Duration::from_millis(50));
        let rec = db
            .get_file_by_path(&img_path.to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(rec.ocr_attempts, 0);
        assert_eq!(rec.layer_status, LayerStatus::Metadata.as_i32());
        assert!(engine.processed_paths().is_empty());
        service.stop();
    }
}
