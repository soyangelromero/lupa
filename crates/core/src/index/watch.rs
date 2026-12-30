//! Vigilancia de cambios en disco.
//!
//! En Linux cada carpeta vigilada consume un recurso limitado del sistema, así
//! que se vigilan una a una y solo las que se indexan: así `node_modules` no
//! gasta nada. En Windows basta con vigilar cada raíz entera.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::Result;
use notify::{ErrorKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use super::Task;

const PER_FOLDER: bool = cfg!(target_os = "linux");

pub(super) struct Watch {
    debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
    folders: HashSet<PathBuf>,
    pub limited: bool,
}

impl Watch {
    pub fn new(tasks: Sender<Task>) -> Result<Watch> {
        let debouncer =
            new_debouncer(Duration::from_millis(600), None, move |result: DebounceEventResult| {
                match result {
                    Ok(events) => {
                        let _ = tasks.send(Task::Changes(events));
                    }
                    Err(errors) => {
                        for err in errors {
                            tracing::warn!("vigilancia: {err}");
                        }
                    }
                }
            })?;
        Ok(Watch { debouncer, folders: HashSet::new(), limited: false })
    }

    /// Se llama con cada carpeta que se recorre; `is_root` marca las elegidas
    /// por el usuario.
    pub fn add(&mut self, folder: &Path, is_root: bool) {
        if self.limited || (!PER_FOLDER && !is_root) || self.folders.contains(folder) {
            return;
        }
        let mode = if PER_FOLDER { RecursiveMode::NonRecursive } else { RecursiveMode::Recursive };
        match self.debouncer.watch(folder, mode) {
            Ok(()) => {
                self.folders.insert(folder.to_owned());
            }
            Err(err) if matches!(err.kind, ErrorKind::MaxFilesWatch) => {
                tracing::warn!("límite de carpetas vigiladas alcanzado");
                self.limited = true;
            }
            Err(err) => tracing::warn!("no se puede vigilar {}: {err}", folder.display()),
        }
    }

    /// Deja de vigilar una carpeta y lo que tuviera dentro.
    pub fn remove(&mut self, folder: &Path) {
        let gone: Vec<PathBuf> =
            self.folders.iter().filter(|f| f.starts_with(folder)).cloned().collect();
        for path in gone {
            // Si ya no existe, el sistema la soltó por su cuenta.
            let _ = self.debouncer.unwatch(&path);
            self.folders.remove(&path);
        }
    }
}
