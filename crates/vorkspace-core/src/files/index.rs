//! Bounded, cancellable project listing shared by mentions and Quick Open.
use crate::shell_env::dirs_home;
use crate::shell_env::expand_home;
use crate::shell_env::path_to_js;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
const MAX_PROJECT_FILES: usize = 20_000;
const MAX_WALK_DIRS: usize = 4_000;

#[derive(Clone, Debug)]
pub struct ProjectFile {
    pub name: String,
    pub path: String,
    pub relative: String,
}

pub fn list_project_files(cwd: &str, cancel: &AtomicBool) -> Result<Vec<ProjectFile>, String> {
    let mut files = Vec::new();
    visit_project_files(&expand_home(Path::new(cwd)), cancel, |path, relative| {
        files.push(ProjectFile {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path_to_js(path),
            relative: relative.to_string(),
        });
        true
    })?;
    Ok(files)
}

/// Search consumes paths immediately. Quick Open retains the same bounded listing.
pub(crate) fn visit_project_files(
    root: &Path,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&Path, &str) -> bool,
) -> Result<bool, String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() || !is_indexable_root(root) {
        return Ok(false);
    }
    let home = dirs_home().map(PathBuf::from);
    let mut rules = super::IgnoreRules::default();
    // Siblings reuse their parent's matchers. Only the current branch stays live.
    let mut dirs = vec![(root.to_owned(), 0)];
    let mut seen = 1;
    let mut files = 0;
    let mut limited = false;
    while let Some((dir, depth)) = dirs.pop() {
        if cancelled() {
            break;
        }
        let reader = match std::fs::read_dir(&dir) {
            Ok(reader) => reader,
            Err(error) if dir == root => return Err(format!("{}: {error}", dir.display())),
            Err(_) => continue,
        };
        rules.truncate(depth);
        rules.load(&dir);
        for entry in reader.flatten() {
            if cancelled() {
                return Ok(false);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if matches!(name, ".DS_Store" | ".git") || (kind.is_dir() && skip_walk_dir_name(name)) {
                continue;
            }
            let path = entry.path();
            if rules.matches(&path, kind.is_dir()) {
                continue;
            }
            if kind.is_dir() {
                if is_private_dir(&path, home.as_deref()) {
                    continue;
                }
                if seen >= MAX_WALK_DIRS {
                    limited = true;
                    continue;
                }
                dirs.push((path, rules.depth()));
                seen += 1;
            } else if let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) {
                if files == MAX_PROJECT_FILES || !visit(&path, relative) {
                    return Ok(true);
                }
                files += 1;
            }
        }
    }
    Ok(limited)
}
fn skip_walk_dir_name(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | "target"
            | "dist"
            | "build"
            | "out"
            | ".next"
            | ".nuxt"
            | ".output"
            | ".cache"
            | ".turbo"
            | ".parcel-cache"
            | ".vercel"
            | ".svelte-kit"
            | "coverage"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".tox"
            | ".mypy_cache"
            | ".pytest_cache"
            | ".gradle"
            | ".idea"
            | "Pods"
            | "vendor"
            | "bower_components"
            | ".yarn"
            | ".pnpm-store"
    )
}

/// Directories the OS guards behind a consent prompt. macOS pops "would like to
/// access data from other apps" the first time a process reads another app's
/// container, and the grant is per-folder — so a walk that brushes past a few of
/// them prompts again on every launch. Nothing in here is a user project, so the
/// indexer treats them as if they did not exist.
fn is_private_dir(path: &Path, home: Option<&Path>) -> bool {
    path.extension().is_some_and(|ext| ext == "app")
        || path == Path::new("/Library")
        || path == Path::new("/System")
        || (home.is_some()
            && path.parent() == home
            && matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some("Library" | ".Trash")
            ))
}

/// Roots too broad to index. Walking a home or volume root is never useful for
/// Quick Open — it buries project files under tens of thousands of dotfiles and
/// caches — and it is the one thing guaranteed to reach a private dir.
pub(crate) fn is_indexable_root(root: &Path) -> bool {
    let home = dirs_home().map(PathBuf::from);
    if root.parent().is_none()
        || home.as_deref() == Some(root)
        || is_private_dir(root, home.as_deref())
    {
        return false;
    }
    !["/Users", "/Applications", "/Volumes", "/home"]
        .into_iter()
        .any(|path| root == Path::new(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_listing_respects_exclusions_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(root.join("visible.txt"), "context").unwrap();
        std::fs::write(root.join("ignored.txt"), "ignore").unwrap();
        std::fs::write(root.join("build"), "ordinary file").unwrap();
        std::fs::create_dir(root.join("vendor")).unwrap();
        std::fs::write(root.join("vendor/dep"), "skipped directory").unwrap();
        let files = list_project_files(root.to_str().unwrap(), &AtomicBool::new(false)).unwrap();
        assert!(files.iter().any(|file| file.relative == "visible.txt"));
        assert!(files.iter().any(|file| file.relative == "build"));
        assert!(!files.iter().any(|file| file.relative == "ignored.txt"));
        assert!(!files.iter().any(|file| file.relative == "vendor/dep"));
        let cancel = AtomicBool::new(true);
        assert!(list_project_files(root.to_str().unwrap(), &cancel)
            .unwrap()
            .is_empty());
    }
}
