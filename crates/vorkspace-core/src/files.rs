//! Read-only file discovery and opening local paths with macOS.
pub mod document;
mod exclusions;
mod index;
use exclusions::IgnoreRules;
pub use exclusions::RULE_FILES;
pub(crate) use index::visit_project_files;
pub use index::{list_project_files, ProjectFile};
mod paths;

use std::path::Path;
use std::process::Command;

use crate::shell_env::expand_home;
use crate::shell_env::path_to_js;
pub use paths::{display_path, is_equal_or_inside, join_path, parent_path, path_key};

/// Identity of observed file contents, without the file path or contents.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSnapshot {
    pub digest: String,
    pub bytes: u64,
    pub observed_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub ignored: bool,
}

/// Immediate children of `path` (project tree). Folders first, then natural name order.
pub fn list_dir(project: &Path, path: &Path) -> Result<Vec<DirEntry>, String> {
    let dir = expand_home(path);
    let reader = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let root = expand_home(project);
    let mut rules = IgnoreRules::default();
    if let Ok(relative) = dir.strip_prefix(&root) {
        let mut current = root;
        rules.load(&current);
        for part in relative.components() {
            current.push(part);
            rules.load(&current);
        }
    }
    let mut out = Vec::new();
    for ent in reader {
        let Ok(ent) = ent else { continue };
        let name = ent.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == ".DS_Store" {
            continue;
        }
        let path = ent.path();
        let is_dir = ent
            .file_type()
            .map(|t| t.is_dir() || (t.is_symlink() && path.is_dir()))
            .unwrap_or_else(|_| path.is_dir());
        out.push(DirEntry {
            ignored: name == ".git" || rules.matches(&path, is_dir),
            name: name.to_string(),
            path: path_to_js(&path),
            is_dir,
        });
    }

    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| compare_natural_names(&a.name, &b.name))
    });
    Ok(out)
}

/// Case-insensitive order where digit runs compare by numeric value.
pub(crate) fn compare_natural_names(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let a_start = i;
            let b_start = j;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let a_digits = &a[a_start..i];
            let b_digits = &b[b_start..j];
            let a_value = a_digits
                .iter()
                .position(|digit| *digit != b'0')
                .map_or(&a_digits[a_digits.len()..], |start| &a_digits[start..]);
            let b_value = b_digits
                .iter()
                .position(|digit| *digit != b'0')
                .map_or(&b_digits[b_digits.len()..], |start| &b_digits[start..]);
            let order = a_value
                .len()
                .cmp(&b_value.len())
                .then_with(|| a_value.cmp(b_value));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = a[i].to_ascii_lowercase().cmp(&b[j].to_ascii_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

/// Open a local file with its registered application. Run off the UI thread.
pub fn open_path_with_default_app(path: &Path) -> Result<(), String> {
    let path = std::path::absolute(expand_home(path)).map_err(|error| error.to_string())?;
    std::fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut command = Command::new("/usr/bin/open");
    command.arg(&path);
    crate::process::configure_child(&mut command);
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if reason.is_empty() {
            "No application could open this file.".into()
        } else {
            reason
        })
    }
}

/// Show `path` in Finder. Run off the UI thread.
pub fn reveal_path(path: &Path) -> Result<(), String> {
    let path = std::path::absolute(expand_home(path)).map_err(|error| error.to_string())?;
    std::fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut command = Command::new("/usr/bin/open");
    command.arg("-R").arg(&path);
    crate::process::configure_child(&mut command);
    let status = command.status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Could not reveal in Finder.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
