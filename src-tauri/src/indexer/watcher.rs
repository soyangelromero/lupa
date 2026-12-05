use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use notify::RecursiveMode;
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};

use crate::config::AppConfig;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::indexer::scanner;

enum WatcherMsg {
    Paths(Vec<PathBuf>),
    Shutdown,
}

pub struct WatcherHandle {
    debouncer: Option<Debouncer<notify::RecommendedWatcher>>,
    tx: Option<Sender<WatcherMsg>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pub watched_dirs: Vec<String>,
}

impl WatcherHandle {
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        drop(self.debouncer.take());
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(WatcherMsg::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_watcher(db: Database, config: AppConfig) -> AppResult<WatcherHandle> {
    start_watcher_with_notifier(db, config, None)
}

pub fn start_watcher_with_notifier(
    db: Database,
    config: AppConfig,
    notifier: Option<crate::indexer::WorkNotifier>,
) -> AppResult<WatcherHandle> {
    let (tx, rx) = mpsc::channel::<WatcherMsg>();
    let callback_tx = tx.clone();

    let mut debouncer = new_debouncer(
        Duration::from_millis(300),
        move |res: DebounceEventResult| match res {
            Ok(events) => {
                let mut seen = HashSet::with_capacity(events.len());
                let mut paths = Vec::with_capacity(events.len());
                for event in events {
                    if seen.insert(event.path.clone()) {
                        paths.push(event.path);
                    }
                }
                if !paths.is_empty() {
                    let _ = callback_tx.send(WatcherMsg::Paths(paths));
                }
            }
            Err(err) => {
                tracing::warn!("File watcher error: {err:?}");
            }
        },
    )
    .map_err(|e| AppError::Io(std::io::Error::other(e.to_string())))?;

    let mut watched_dirs = Vec::new();
    for dir_str in &config.watch_dirs {
        let p = Path::new(dir_str);
        if !p.exists() || !p.is_dir() {
            tracing::warn!("Watch dir missing or not a directory: {dir_str}");
            continue;
        }
        match debouncer.watcher().watch(p, RecursiveMode::Recursive) {
            Ok(()) => watched_dirs.push(dir_str.clone()),
            Err(err) => {
                tracing::warn!("Failed to watch {dir_str}: {err}");
            }
        }
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = Arc::clone(&shutdown);
    let worker_config = config;

    let worker = std::thread::Builder::new()
        .name("lupa-watcher".into())
        .spawn(move || {
            while let Ok(msg) = rx.recv() {
                match msg {
                    WatcherMsg::Shutdown => break,
                    WatcherMsg::Paths(paths) => {
                        for path in paths {
                            if worker_shutdown.load(Ordering::Relaxed) {
                                return;
                            }
                            if scanner::is_path_excluded(&path, &worker_config) {
                                continue;
                            }
                            if !path.exists() {
                                let path_str = path.to_string_lossy().into_owned();
                                if let Err(err) =
                                    db.delete_missing_paths_under(&path_str, &HashSet::new())
                                {
                                    tracing::warn!(
                                        "Failed deleting missing path {path_str}: {err}"
                                    );
                                }
                            } else if path.is_file() {
                                match scanner::index_single_file(&db, &path, &worker_config) {
                                    Ok(
                                        scanner::SingleFileOutcome::Inserted
                                        | scanner::SingleFileOutcome::Updated,
                                    ) => {
                                        if let Some(ref notify) = notifier {
                                            notify();
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        tracing::warn!(
                                            "Watcher failed indexing {}: {err}",
                                            path.display()
                                        );
                                    }
                                }
                            } else if path.is_dir() {
                                match scanner::scan_directory_incremental(
                                    &db,
                                    &path,
                                    &worker_config,
                                    &worker_shutdown,
                                ) {
                                    Ok(report) => {
                                        if report.queued_for_ocr > 0 {
                                            if let Some(ref notify) = notifier {
                                                notify();
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!(
                                            "Watcher failed scanning dir {}: {err}",
                                            path.display()
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        })
        .map_err(AppError::Io)?;

    Ok(WatcherHandle {
        debouncer: Some(debouncer),
        tx: Some(tx),
        shutdown,
        worker: Some(worker),
        watched_dirs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Instant;
    use tempfile::tempdir;

    #[test]
    fn watcher_handles_create_modify_and_delete() {
        let dir = tempdir().unwrap();
        let db = Database::open_in_memory().unwrap();
        let config = AppConfig {
            watch_dirs: vec![dir.path().to_string_lossy().into_owned()],
            ..AppConfig::default()
        };

        let mut handle = start_watcher(db.clone(), config).unwrap();
        assert_eq!(handle.watched_dirs.len(), 1);
        std::thread::sleep(Duration::from_millis(100));

        let file_path = dir.path().join("hello.txt");
        fs::write(&file_path, "contenido dinamico watcher").unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let resp = crate::search::search(&db, "dinamico", Default::default()).unwrap();
            if resp.results.len() == 1 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for created file to be indexed"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        fs::write(&file_path, "texto actualizado en vivo").unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let resp = crate::search::search(&db, "actualizado", Default::default()).unwrap();
            if resp.results.len() == 1 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for modified file to be reindexed"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        fs::remove_file(&file_path).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let resp = crate::search::search(&db, "actualizado", Default::default()).unwrap();
            if resp.results.is_empty() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for deleted file to be removed from index"
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        db.verify_fts_integrity().unwrap();
        handle.stop();
    }

    #[test]
    fn watcher_skips_missing_watch_dirs_without_failing() {
        let db = Database::open_in_memory().unwrap();
        let config = AppConfig {
            watch_dirs: vec!["/nonexistent/lupa/watch/dir/12345".to_string()],
            ..AppConfig::default()
        };

        let mut handle = start_watcher(db, config).unwrap();
        assert!(handle.watched_dirs.is_empty());
        handle.stop();
    }
}
