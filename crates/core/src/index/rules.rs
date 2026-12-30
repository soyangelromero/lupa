//! Qué se salta Lupa. El recorrido y la vigilancia preguntan aquí los dos: así
//! un archivo está o no está en el índice, llegue por donde llegue.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::Config;

/// Reglas de una raíz. Recuerda lo que lee de cada carpeta, así que solo vale
/// para una pasada: en la siguiente las reglas pueden haber cambiado.
pub(super) struct Rules {
    config: Arc<Config>,
    root: PathBuf,
    folders: HashMap<PathBuf, Folder>,
}

#[derive(Clone, Default)]
struct Folder {
    skipped: bool,
    in_repo: bool,
    /// La más cercana primero, que es la que manda.
    rules: Vec<Arc<Gitignore>>,
}

impl Rules {
    pub fn new(config: Arc<Config>, root: &Path) -> Rules {
        Rules { config, root: root.to_owned(), folders: HashMap::new() }
    }

    /// `true` si esa ruta no se indexa. La raíz la eligió el usuario: vale
    /// siempre, y lo que haya por encima de ella no cuenta.
    pub fn skips(&mut self, path: &Path, is_dir: bool) -> bool {
        if path == self.root {
            return false;
        }
        let Some(parent) = path.parent().filter(|p| p.starts_with(&self.root)) else {
            return true;
        };
        let folder = self.folder(parent);
        folder.skipped || self.matches(&folder, path, is_dir)
    }

    fn matches(&self, folder: &Folder, path: &Path, is_dir: bool) -> bool {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if is_dir && self.config.is_excluded_dir(&name) {
            return true;
        }
        for rules in &folder.rules {
            match rules.matched(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }

    fn folder(&mut self, dir: &Path) -> Folder {
        if let Some(known) = self.folders.get(dir) {
            return known.clone();
        }
        let mut folder = match dir.parent() {
            Some(parent) if dir != self.root => {
                let mut folder = self.folder(parent);
                folder.skipped = folder.skipped || self.matches(&folder, dir, true);
                folder
            }
            _ => Folder::default(),
        };
        if self.config.respect_gitignore && !folder.skipped {
            let git = dir.join(".git");
            if git.exists() {
                // Un repositorio dentro de otro solo obedece a sus propias reglas.
                folder.in_repo = true;
                folder.rules = load(dir, &exclude_file(&git)).into_iter().collect();
            }
            if folder.in_repo
                && let Some(rules) = load(dir, &dir.join(".gitignore"))
            {
                folder.rules.insert(0, rules);
            }
        }
        self.folders.insert(dir.to_owned(), folder.clone());
        folder
    }
}

/// Las reglas se cuentan desde `base`, no desde donde esté guardado el archivo.
fn load(base: &Path, file: &Path) -> Option<Arc<Gitignore>> {
    if !file.is_file() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(base);
    if let Some(err) = builder.add(file) {
        tracing::debug!("{}: {err}", file.display());
    }
    builder.build().ok().filter(|rules| !rules.is_empty()).map(Arc::new)
}

/// En un árbol de trabajo aparte, `.git` es un archivo que dice dónde está el
/// repositorio.
fn exclude_file(git: &Path) -> PathBuf {
    let place = |file: PathBuf, prefix: &str| {
        let text = std::fs::read_to_string(&file).ok()?;
        Some(file.parent()?.join(text.trim().strip_prefix(prefix)?.trim()))
    };
    let own = place(git.to_owned(), "gitdir:").unwrap_or_else(|| git.to_owned());
    let common = place(own.join("commondir"), "").unwrap_or(own);
    common.join("info").join("exclude")
}

/// Si `path` contiene reglas, la carpeta que hay que volver a mirar cuando
/// cambia.
pub(super) fn scope(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    match path.file_name()?.to_str()? {
        ".gitignore" | ".git" => Some(parent),
        "exclude" if parent.ends_with(".git/info") => parent.parent()?.parent(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn follows_git_precedence() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("docs");
        let at = |path: &str| root.join(path);
        fs::create_dir_all(at("repo/.git/info")).unwrap();
        fs::create_dir_all(at("repo/sub")).unwrap();
        fs::create_dir_all(at("repo/dentro/.git")).unwrap();
        // Por encima de la raíz elegida no se mira.
        fs::create_dir(tmp.path().join(".git")).unwrap();
        fs::write(tmp.path().join(".gitignore"), "*\n").unwrap();
        fs::write(at("repo/.git/info/exclude"), "excluido.txt\n/ancla.txt\n").unwrap();
        fs::write(at("repo/.gitignore"), "*.log\ncerrada/\n").unwrap();
        fs::write(at("repo/sub/.gitignore"), "!vale.log\n/solo.txt\n").unwrap();

        let mut rules = Rules::new(Arc::new(Config::default()), &root);
        let mut skips = |path: &str| rules.skips(&root.join(path), false);
        assert!(!skips("suelto.log"), "fuera de un repositorio no hay reglas");
        assert!(skips("repo/excluido.txt") && skips("repo/sub/excluido.txt"));
        assert!(skips("repo/ancla.txt") && !skips("repo/sub/ancla.txt"));
        assert!(skips("repo/sub/x.log") && !skips("repo/sub/vale.log"));
        assert!(skips("repo/sub/solo.txt") && !skips("repo/solo.txt"));
        assert!(skips("repo/cerrada/a.txt"), "tampoco lo de dentro");
        assert!(!skips("repo/dentro/x.log"), "otro repositorio, otras reglas");
        assert!(skips("repo/.git/config"));
    }

    #[test]
    fn worktrees_share_the_exclude_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("a/.git/info")).unwrap();
        fs::create_dir_all(root.join("a/.git/worktrees/b")).unwrap();
        fs::write(root.join("a/.git/info/exclude"), "secreto.txt\n").unwrap();
        fs::write(root.join("a/.git/worktrees/b/commondir"), "../..\n").unwrap();
        fs::create_dir(root.join("b")).unwrap();
        fs::write(root.join("b/.git"), "gitdir: ../a/.git/worktrees/b\n").unwrap();
        let mut rules = Rules::new(Arc::new(Config::default()), root);
        assert!(rules.skips(&root.join("b/secreto.txt"), false));
        assert!(!rules.skips(&root.join("b/otro.txt"), false));
    }
}
