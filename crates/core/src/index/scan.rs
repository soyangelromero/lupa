//! Coordinador: recorre carpetas y traduce los avisos del disco en cambios del
//! índice.

use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use ignore::WalkBuilder;
use ignore::gitignore::GitignoreBuilder;
use notify::EventKind;
use notify::event::{ModifyKind, RenameMode};

use super::watch::Watch;
use super::{Shared, Task};
use crate::config::Config;
use crate::kind::{Reader, classify};
use crate::store::{Known, NewFile, State};

/// Archivos por transacción: de uno en uno sería lentísimo, y todos a la vez
/// no enseñaría nada hasta el final.
const BATCH: usize = 300;

pub(super) struct Coordinator {
    shared: Arc<Shared>,
    tasks: Sender<Task>,
    watch: Option<Watch>,
}

impl Coordinator {
    pub fn new(shared: Arc<Shared>, tasks: Sender<Task>) -> Self {
        Self { shared, tasks, watch: None }
    }

    pub fn run(mut self, inbox: Receiver<Task>) {
        while let Ok(task) = inbox.recv() {
            if self.shared.stopping() {
                return;
            }
            let result = match task {
                Task::Scan => self.scan_all(),
                Task::Changes(events) => self.apply(events),
            };
            if let Err(err) = result {
                tracing::warn!("indexando: {err:#}");
            }
            self.shared.wake_workers();
            self.shared.changed();
        }
    }

    fn scan_all(&mut self) -> Result<()> {
        let config = self.shared.config();
        let roots = config.roots();
        self.shared.live().scanning = true;
        self.shared.changed();

        // Se empieza a vigilar antes de recorrer: lo que cambie mientras tanto
        // llegará como aviso.
        self.watch = Watch::new(self.tasks.clone())
            .inspect_err(|err| tracing::warn!("sin vigilancia de cambios: {err:#}"))
            .ok();

        let mut result = self.shared.store.retain_roots(&roots).map(drop);
        let mut missing = Vec::new();
        for root in &roots {
            if !root.is_dir() {
                // Puede ser un disco sin conectar: lo indexado se conserva.
                missing.push(root.clone());
                continue;
            }
            result = result.and(self.scan(&config, root, root));
        }

        let mut live = self.shared.live();
        live.scanning = false;
        live.missing = missing;
        live.watch_limited = self.watch.as_ref().is_some_and(|w| w.limited);
        result
    }

    /// Pone al día `folder`, que está dentro de la raíz `root`.
    fn scan(&mut self, config: &Config, root: &Path, folder: &Path) -> Result<()> {
        let epoch = self.shared.epoch.load(Ordering::Relaxed);
        let mut known = self.shared.store.known_under(&folder.to_string_lossy())?;
        let mut batch = Vec::with_capacity(BATCH);

        for entry in walker(config, root, folder) {
            if self.shared.stopping() || self.shared.epoch.load(Ordering::Relaxed) != epoch {
                return Ok(());
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::debug!("recorriendo {}: {err}", folder.display());
                    continue;
                }
            };
            let Some(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if let Some(watch) = &mut self.watch {
                    watch.add(entry.path(), entry.path() == root);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Some(meta) = entry.metadata().ok() else { continue };
            let Some(file) = describe(config, root, entry.path(), &meta) else { continue };
            if known.remove(&file.path).is_some_and(|k| is_same(&k, &file)) {
                continue;
            }
            batch.push(file);
            if batch.len() == BATCH {
                self.save(&mut batch)?;
            }
        }
        self.save(&mut batch)?;

        // Lo que quede en `known` ya no está en el disco.
        let gone: Vec<i64> = known.into_values().map(|k| k.id).collect();
        self.shared.store.delete(&gone)
    }

    fn save(&self, batch: &mut Vec<NewFile>) -> Result<()> {
        if !batch.is_empty() {
            self.shared.store.upsert(batch)?;
            batch.clear();
            self.shared.wake_workers();
            self.shared.changed();
        }
        Ok(())
    }

    fn apply(&mut self, events: Vec<notify_debouncer_full::DebouncedEvent>) -> Result<()> {
        let config = self.shared.config();
        let roots = config.roots();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for event in events {
            if self.shared.stopping() {
                return Ok(());
            }
            if let (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to]) =
                (&event.kind, &event.paths[..])
            {
                self.rename(&config, &roots, from, to)?;
                continue;
            }
            if matches!(event.kind, EventKind::Access(_)) {
                continue;
            }
            // En Windows, tocar un archivo también «modifica» su carpeta.
            // Recorrerla entera cada vez sería absurdo.
            let enter_folders = !matches!(
                event.kind,
                EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_))
            );
            for path in &event.paths {
                if seen.insert(path.clone()) {
                    self.refresh(&config, &roots, path, enter_folders)?;
                }
            }
        }
        Ok(())
    }

    fn refresh(
        &mut self,
        config: &Config,
        roots: &[PathBuf],
        path: &Path,
        enter_folders: bool,
    ) -> Result<()> {
        let Some(root) = roots.iter().find(|r| path.starts_with(r)) else { return Ok(()) };
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            // Si lo que falta es la raíz, será un disco desconectado.
            if path != root {
                if let Some(watch) = &mut self.watch {
                    watch.remove(path);
                }
                self.shared.store.delete_path(&path.to_string_lossy())?;
            }
            return Ok(());
        };
        if !is_allowed(config, root, path, meta.is_dir()) {
            return Ok(());
        }
        if meta.is_dir() {
            return if enter_folders { self.scan(config, root, path) } else { Ok(()) };
        }
        if meta.is_file()
            && let Some(file) = describe(config, root, path, &meta)
            && !self.shared.store.known(&file.path)?.is_some_and(|k| is_same(&k, &file))
        {
            self.save(&mut vec![file])?;
        }
        Ok(())
    }

    /// Cambios de nombre y traslados: se conserva el texto ya leído.
    fn rename(
        &mut self,
        config: &Config,
        roots: &[PathBuf],
        from: &Path,
        to: &Path,
    ) -> Result<()> {
        if let Some(root) = roots.iter().find(|r| to.starts_with(r))
            && let Ok(meta) = std::fs::symlink_metadata(to)
            && is_allowed(config, root, to, meta.is_dir())
        {
            let moved: Vec<(PathBuf, PathBuf)> = if meta.is_dir() {
                self.shared
                    .store
                    .known_under(&from.to_string_lossy())?
                    .into_keys()
                    .filter_map(|old| {
                        let old = PathBuf::from(old);
                        let new = to.join(old.strip_prefix(from).ok()?);
                        Some((old, new))
                    })
                    .collect()
            } else {
                vec![(from.to_owned(), to.to_owned())]
            };
            for (old, new) in moved {
                // Con otra extensión hay que leerlo de otra manera.
                if old.extension() == new.extension()
                    && let Ok(meta) = std::fs::symlink_metadata(&new)
                    && let Some(file) = describe(config, root, &new, &meta)
                {
                    self.shared.store.rename(&old.to_string_lossy(), &file)?;
                }
            }
        }
        self.refresh(config, roots, from, true)?;
        self.refresh(config, roots, to, true)
    }
}

fn is_same(known: &Known, file: &NewFile) -> bool {
    known.size == file.size && known.mtime == file.mtime
}

/// Ficha de un archivo, o `None` si está excluido.
fn describe(config: &Config, root: &Path, path: &Path, meta: &Metadata) -> Option<NewFile> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if config.is_excluded_file(&name, &ext) {
        return None;
    }
    let (kind, reader) = classify(&ext);
    let dir = path.parent()?;
    let base = root.parent().unwrap_or(root);
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    Some(NewFile {
        path: path.to_string_lossy().into_owned(),
        place: dir.strip_prefix(base).unwrap_or(dir).to_string_lossy().into_owned(),
        dir: dir.to_string_lossy().into_owned(),
        name,
        ext,
        kind,
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        mtime,
        state: match reader {
            Reader::None => State::NameOnly,
            Reader::Ocr => State::PendingOcr,
            _ => State::PendingText,
        },
    })
}

fn walker(config: &Config, root: &Path, folder: &Path) -> ignore::Walk {
    let rules = config.clone();
    WalkBuilder::new(folder)
        .standard_filters(false)
        .git_ignore(config.respect_gitignore)
        .git_exclude(config.respect_gitignore)
        .require_git(true)
        // Desde la raíz no se mira hacia arriba: si la carpeta personal es un
        // repositorio que lo ignora todo, no se indexaría nada.
        .parents(folder != root)
        .filter_entry(move |entry| {
            entry.depth() == 0
                || !entry.file_type().is_some_and(|t| t.is_dir())
                || !rules.is_excluded_dir(&entry.file_name().to_string_lossy())
        })
        .build()
}

/// Las mismas reglas que el recorrido, para una ruta suelta.
fn is_allowed(config: &Config, root: &Path, path: &Path, is_dir: bool) -> bool {
    let Ok(relative) = path.strip_prefix(root) else { return false };
    let folders = if is_dir { Some(relative) } else { relative.parent() };
    let excluded = folders
        .into_iter()
        .flat_map(Path::components)
        .any(|c| config.is_excluded_dir(&c.as_os_str().to_string_lossy()));
    !excluded && !(config.respect_gitignore && is_gitignored(root, path, is_dir))
}

fn is_gitignored(root: &Path, path: &Path, is_dir: bool) -> bool {
    let above: Vec<&Path> =
        path.ancestors().skip(1).take_while(|dir| dir.starts_with(root)).collect();
    let Some(repo) = above.iter().position(|dir| dir.join(".git").exists()) else {
        return false;
    };
    let mut builder = GitignoreBuilder::new(above[repo]);
    // De la raíz del repositorio hacia dentro: la regla más cercana manda.
    for dir in above[..=repo].iter().rev() {
        let file = dir.join(".gitignore");
        if file.is_file() {
            builder.add(file);
        }
    }
    builder
        .build()
        .is_ok_and(|rules| rules.matched_path_or_any_parents(path, is_dir).is_ignore())
}
