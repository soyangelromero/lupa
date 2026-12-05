//! Filesystem crawler and incremental watcher pipeline (Hito 3).
//!
//! Responsible for initial directory traversal with `ignore` respect/exclusion rules,
//! reconciling deleted paths, and debounced `notify` incremental updates into SQLite.

pub mod scanner;
pub mod watcher;

pub use scanner::ScanReport;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use watcher::WatcherHandle;

pub type WorkNotifier = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexerStatus {
    pub is_scanning: bool,
    pub watcher_active: bool,
    pub watched_dirs: Vec<String>,
    pub last_scan: Option<ScanReport>,
    pub last_error: Option<String>,
}

#[derive(Clone)]
pub struct IndexerService {
    db: Database,
    scanning: Arc<AtomicBool>,
    cancel_scan: Arc<AtomicBool>,
    status: Arc<RwLock<IndexerStatus>>,
    watcher: Arc<Mutex<Option<WatcherHandle>>>,
    scan_thread: Arc<Mutex<Option<JoinHandle<()>>>>,
    ocr_notifier: Option<WorkNotifier>,
}

impl IndexerService {
    pub fn new(db: Database) -> Self {
        Self::with_ocr_notifier(db, None)
    }

    pub fn with_ocr_notifier(db: Database, notifier: Option<WorkNotifier>) -> Self {
        Self {
            db,
            scanning: Arc::new(AtomicBool::new(false)),
            cancel_scan: Arc::new(AtomicBool::new(false)),
            status: Arc::new(RwLock::new(IndexerStatus::default())),
            watcher: Arc::new(Mutex::new(None)),
            scan_thread: Arc::new(Mutex::new(None)),
            ocr_notifier: notifier,
        }
    }

    pub fn start(&self, config: AppConfig) {
        self.start_watcher_with_config(&config);
        if let Err(err) = self.spawn_scan(config) {
            tracing::warn!("Failed to spawn initial background scan: {err}");
        }
    }

    pub fn trigger_rescan(&self, config: AppConfig) -> AppResult<IndexerStatus> {
        self.spawn_scan(config)?;
        Ok(self.get_status())
    }

    pub fn reload_config(&self, config: AppConfig) -> AppResult<IndexerStatus> {
        self.cancel_scan.store(true, Ordering::SeqCst);

        let prev_scan = {
            let mut guard = self
                .scan_thread
                .lock()
                .map_err(|e| AppError::LockPoisoned(format!("Scan thread lock poisoned: {e}")))?;
            guard.take()
        };
        if let Some(handle) = prev_scan {
            let _ = handle.join();
        }

        let prev_watcher = {
            let mut guard = self
                .watcher
                .lock()
                .map_err(|e| AppError::LockPoisoned(format!("Watcher lock poisoned: {e}")))?;
            guard.take()
        };
        if let Some(mut handle) = prev_watcher {
            handle.stop();
        }

        self.start_watcher_with_config(&config);
        self.spawn_scan(config)?;
        Ok(self.get_status())
    }

    pub fn get_status(&self) -> IndexerStatus {
        match self.status.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    pub fn stop(&self) {
        self.cancel_scan.store(true, Ordering::SeqCst);

        let prev_watcher = match self.watcher.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(mut handle) = prev_watcher {
            handle.stop();
        }

        let prev_scan = match self.scan_thread.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(handle) = prev_scan {
            let _ = handle.join();
        }

        self.update_status(|s| {
            s.watcher_active = false;
            s.is_scanning = false;
        });
    }

    fn update_status<F>(&self, f: F)
    where
        F: FnOnce(&mut IndexerStatus),
    {
        match self.status.write() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                f(&mut guard);
            }
        }
    }

    fn start_watcher_with_config(&self, config: &AppConfig) {
        match watcher::start_watcher_with_notifier(
            self.db.clone(),
            config.clone(),
            self.ocr_notifier.clone(),
        ) {
            Ok(handle) => {
                let watched_dirs = handle.watched_dirs.clone();
                let prev_watcher = match self.watcher.lock() {
                    Ok(mut guard) => guard.replace(handle),
                    Err(poisoned) => poisoned.into_inner().replace(handle),
                };
                if let Some(mut old) = prev_watcher {
                    old.stop();
                }
                self.update_status(|s| {
                    s.watcher_active = true;
                    s.watched_dirs = watched_dirs;
                    s.last_error = None;
                });
            }
            Err(err) => {
                tracing::warn!("Failed to start file watcher: {err}");
                self.update_status(|s| {
                    s.watcher_active = false;
                    s.watched_dirs.clear();
                    s.last_error = Some(err.to_string());
                });
            }
        }
    }

    fn spawn_scan(&self, config: AppConfig) -> AppResult<()> {
        if self
            .scanning
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(());
        }

        let prev_handle = {
            let mut guard = self
                .scan_thread
                .lock()
                .map_err(|e| AppError::LockPoisoned(format!("Scan thread lock poisoned: {e}")))?;
            guard.take()
        };
        if let Some(handle) = prev_handle {
            let _ = handle.join();
        }

        self.cancel_scan.store(false, Ordering::SeqCst);
        self.update_status(|s| {
            s.is_scanning = true;
        });

        let db = self.db.clone();
        let scanning = Arc::clone(&self.scanning);
        let cancel_scan = Arc::clone(&self.cancel_scan);
        let status = Arc::clone(&self.status);
        let ocr_notifier = self.ocr_notifier.clone();

        let spawn_result = std::thread::Builder::new()
            .name("lupa-scanner".into())
            .spawn(move || {
                let result = scanner::scan_all_roots(&db, &config, &cancel_scan);

                if let Ok(ref report) = result {
                    if report.queued_for_ocr > 0 {
                        if let Some(ref notify) = ocr_notifier {
                            notify();
                        }
                    }
                } else if let Err(ref err) = result {
                    tracing::warn!("Background scan failed: {err}");
                }

                let apply_update = |s: &mut IndexerStatus| {
                    s.is_scanning = false;
                    match &result {
                        Ok(report) => {
                            s.last_scan = Some(report.clone());
                            s.last_error = None;
                        }
                        Err(err) => {
                            s.last_error = Some(err.to_string());
                        }
                    }
                };

                match status.write() {
                    Ok(mut guard) => apply_update(&mut guard),
                    Err(poisoned) => {
                        let mut guard = poisoned.into_inner();
                        apply_update(&mut guard);
                    }
                }

                scanning.store(false, Ordering::SeqCst);
            });

        match spawn_result {
            Ok(handle) => {
                let mut guard = self
                    .scan_thread
                    .lock()
                    .map_err(|e| AppError::LockPoisoned(format!("Scan thread lock poisoned: {e}")))?;
                *guard = Some(handle);
                Ok(())
            }
            Err(err) => {
                self.update_status(|s| {
                    s.is_scanning = false;
                    s.last_error = Some(err.to_string());
                });
                self.scanning.store(false, Ordering::SeqCst);
                Err(AppError::Io(err))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    #[test]
    fn indexer_service_start_scans_and_stops_cleanly() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("service_test.txt");
        fs::write(&file_path, "contenido inicial del servicio indexador").unwrap();

        let db = Database::open_in_memory().unwrap();
        let config = AppConfig {
            watch_dirs: vec![dir.path().to_string_lossy().into_owned()],
            ..AppConfig::default()
        };

        let service = IndexerService::new(db.clone());
        service.start(config);

        let deadline = Instant::now() + Duration::from_secs(5);
        let final_status = loop {
            let status = service.get_status();
            if status.last_scan.is_some() && !status.is_scanning {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for initial scan to complete; status={status:?}"
            );
            std::thread::sleep(Duration::from_millis(25));
        };

        assert!(final_status.watcher_active);
        assert!(!final_status.is_scanning);
        assert!(final_status.last_scan.is_some());
        assert_eq!(
            final_status.watched_dirs,
            vec![dir.path().to_string_lossy().into_owned()]
        );

        let search_resp = crate::search::search(&db, "indexador", Default::default()).unwrap();
        assert_eq!(search_resp.results.len(), 1);
        assert_eq!(search_resp.results[0].name, "service_test.txt");

        service.stop();
        let stopped_status = service.get_status();
        assert!(!stopped_status.watcher_active);
        assert!(!stopped_status.is_scanning);
    }

    #[test]
    fn indexer_service_reload_config_and_trigger_rescan() {
        let dir1 = tempdir().unwrap();
        let dir2 = tempdir().unwrap();
        fs::write(dir1.path().join("first.txt"), "primer archivo").unwrap();
        fs::write(dir2.path().join("second.txt"), "segundo archivo recargado").unwrap();

        let db = Database::open_in_memory().unwrap();
        let config1 = AppConfig {
            watch_dirs: vec![dir1.path().to_string_lossy().into_owned()],
            ..AppConfig::default()
        };

        let service = IndexerService::new(db.clone());
        service.start(config1.clone());

        let deadline = Instant::now() + Duration::from_secs(5);
        while service.get_status().last_scan.is_none() || service.get_status().is_scanning {
            assert!(Instant::now() < deadline, "Timed out on initial scan");
            std::thread::sleep(Duration::from_millis(25));
        }

        let config2 = AppConfig {
            watch_dirs: vec![dir2.path().to_string_lossy().into_owned()],
            ..AppConfig::default()
        };
        service.reload_config(config2.clone()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let reloaded_status = loop {
            let status = service.get_status();
            if status.watched_dirs == vec![dir2.path().to_string_lossy().into_owned()]
                && !status.is_scanning
                && status.last_scan.is_some()
            {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for reload_config scan; status={status:?}"
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(reloaded_status.watcher_active);

        let search_resp = crate::search::search(&db, "recargado", Default::default()).unwrap();
        assert_eq!(search_resp.results.len(), 1);
        assert_eq!(search_resp.results[0].name, "second.txt");

        fs::write(dir2.path().join("third.txt"), "tercer archivo rescan").unwrap();
        service.trigger_rescan(config2).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = service.get_status();
            let resp = crate::search::search(&db, "rescan", Default::default()).unwrap();
            if !status.is_scanning && resp.results.len() == 1 {
                break;
            }
            assert!(Instant::now() < deadline, "Timed out on trigger_rescan");
            std::thread::sleep(Duration::from_millis(25));
        }

        service.stop();
    }
}
