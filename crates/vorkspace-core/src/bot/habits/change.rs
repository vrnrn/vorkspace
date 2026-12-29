//! An optional, bounded file observation on the existing Habit schedule.
//! Hashes are cursors, not permission to replay a provider action.
use crate::files::FileSnapshot;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

mod writes;

pub const MAX_FILE_BYTES: u64 = 256 * 1024;

impl FileSnapshot {
    fn valid(&self) -> bool {
        self.digest.len() == 64
            && self.digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            && self.bytes <= MAX_FILE_BYTES
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub project: String,
    pub path: String,
    #[serde(default)]
    pub baseline: Option<FileSnapshot>,
    #[serde(default)]
    pub pending: Option<FileSnapshot>,
    #[serde(default)]
    pub in_flight: Option<FileSnapshot>,
    #[serde(default)]
    pub blocked: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_check_at: Option<u64>,
    #[serde(default)]
    pub last_handled_at: Option<u64>,
    /// The input of the last scheduled turn changed during its predecessor.
    #[serde(default)]
    pub(super) changed_during_run: bool,
    #[serde(default)]
    pub checks: u64,
    #[serde(default)]
    pub skipped: u64,
    #[serde(default)]
    pub attempts: u64,
    #[serde(default)]
    pub handled: u64,
}

impl FileChange {
    pub fn new(project: String, path: String) -> Result<Self, String> {
        let result = Self {
            project,
            path: path.trim().into(),
            baseline: None,
            pending: None,
            in_flight: None,
            blocked: None,
            last_error: None,
            last_check_at: None,
            last_handled_at: None,
            changed_during_run: false,
            checks: 0,
            skipped: 0,
            attempts: 0,
            handled: 0,
        };
        result.validate()?;
        Ok(result)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !Path::new(&self.project).is_absolute() || self.project.len() > 4096 {
            return Err("Choose a shared folder for the file condition".into());
        }
        let path = Path::new(&self.path);
        if self.path.is_empty()
            || self.path.len() > 512
            || self.path.contains(['\\', '\0'])
            || self.path.split('/').any(|part| part.is_empty() || part.starts_with('.'))
            || path.components().any(|part| {
                !matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.'))
            })
        {
            return Err("Use a file path relative to the shared folder, without hidden folders, dot files or ..".into());
        }
        for snapshot in [&self.baseline, &self.pending, &self.in_flight]
            .into_iter()
            .flatten()
        {
            if !snapshot.valid() {
                return Err("The file condition has an invalid saved snapshot".into());
            }
        }
        Ok(())
    }

    pub fn assigned_project<'a>(&self, projects: &'a [String]) -> Result<&'a str, String> {
        projects
            .iter()
            .find(|project| {
                crate::files::path_key(project) == crate::files::path_key(&self.project)
            })
            .map(String::as_str)
            .ok_or_else(|| "This file’s folder is no longer shared".into())
    }

    /// Persist this observation with the claim. A read error never changes the
    /// baseline; the next existing scheduled occurrence provides the backoff.
    pub(super) fn observe(&mut self, projects: &[String], now: u64) -> bool {
        self.checks = self.checks.saturating_add(1);
        self.last_check_at = Some(now);
        let snapshot = self
            .assigned_project(projects)
            .and_then(|project| read_with_time(project, &self.path, now));
        let (snapshot, modified) = match snapshot {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.last_error = Some(error.chars().take(500).collect());
                return false;
            }
        };
        self.last_error = None;
        let Some(baseline) = &self.baseline else {
            self.baseline = Some(snapshot);
            self.pending = None;
            self.skipped = self.skipped.saturating_add(1);
            return false;
        };
        if baseline.digest == snapshot.digest {
            self.changed_during_run = false;
            self.pending = None;
            self.skipped = self.skipped.saturating_add(1);
            return false;
        }
        // A script can write the file without ever naming it in the tool
        // request. Do not swallow an unrecognized edit. Let it trigger once,
        // then ask for review if that run also generates its next input.
        let overlaps = self
            .last_handled_at
            .zip(modified)
            .is_some_and(|(end, modified)| {
                modified.duration_since(UNIX_EPOCH).is_ok_and(|time| {
                    (baseline.observed_at..=end).contains(&(time.as_millis() as u64))
                })
            });
        self.pending = Some(snapshot.clone());
        if overlaps && self.changed_during_run {
            self.blocked = Some(
                "The file changed during two runs in a row. This Habit may be triggering itself. Check what writes to the file before retrying.".into(),
            );
            return false;
        }
        self.changed_during_run = overlaps;
        self.in_flight = Some(snapshot);
        true
    }

    /// A qualifying write must still be the latest version when the runner
    /// settles. Later changes, even before the report, belong to the next check.
    pub fn written_during(
        &self,
        projects: &[String],
        now: u64,
        wrote: impl FnOnce(SystemTime) -> bool,
    ) -> Option<FileSnapshot> {
        let claimed = self.in_flight.as_ref()?;
        let project = self.assigned_project(projects).ok()?;
        let (snapshot, modified) = read_with_time(project, &self.path, now).ok()?;
        (snapshot.digest != claimed.digest && wrote(modified?)).then_some(snapshot)
    }

    pub(super) fn finish(
        &mut self,
        success: bool,
        at: u64,
        error: Option<&str>,
        output: Option<FileSnapshot>,
    ) {
        // Manual runs do not move the file cursor or resolve an uncertain run.
        let Some(snapshot) = self.in_flight.take() else {
            return;
        };
        if success {
            // Clear the work that launched the run, but compare future checks
            // against its own output when the runner witnessed a write.
            if self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.digest == snapshot.digest)
            {
                self.pending = None;
            }
            self.baseline = Some(if let Some(output) = output.filter(FileSnapshot::valid) {
                self.changed_during_run = false;
                output
            } else {
                snapshot
            });
            self.blocked = None;
            self.last_handled_at = Some(at);
            self.handled = self.handled.saturating_add(1);
        } else {
            self.pending = Some(snapshot);
            self.blocked = Some(
                error
                    .unwrap_or("This change's provider run did not finish successfully")
                    .chars()
                    .take(500)
                    .collect(),
            );
        }
    }

    pub fn status(&self) -> &'static str {
        if self.in_flight.is_some() {
            "Handling a change"
        } else if self.blocked.is_some() {
            "Needs your review before retrying"
        } else if self.last_error.is_some() {
            "Could not check the file"
        } else if self.baseline.is_none() {
            "Waiting for the first baseline"
        } else {
            "Waiting for a change"
        }
    }
}

#[cfg(test)]
fn read(project: &str, relative: &str, now: u64) -> Result<FileSnapshot, String> {
    read_with_time(project, relative, now).map(|(snapshot, _)| snapshot)
}

fn read_with_time(
    project: &str,
    relative: &str,
    now: u64,
) -> Result<(FileSnapshot, Option<SystemTime>), String> {
    // Hold directory descriptors and open every component without following
    // symlinks. Replacing a parent folder cannot redirect a later path lookup.
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/")
        .map_err(|error| format!("Folder unavailable: {error}"))?;
    let project_parts: Vec<_> = Path::new(project)
        .components()
        .filter(|part| !matches!(part, Component::RootDir))
        .collect();
    let parts: Vec<_> = project_parts
        .iter()
        .copied()
        .chain(Path::new(relative).components())
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let Component::Normal(name) = part else {
            return Err("Invalid file path".into());
        };
        let name =
            CString::new(name.to_string_lossy().as_bytes()).map_err(|_| "Invalid file path")?;
        let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        if index + 1 < parts.len() {
            flags |= libc::O_DIRECTORY;
        }
        // SAFETY: the CString and directory descriptor remain valid for the call;
        // ownership of each successful descriptor immediately moves into File.
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(format!(
                "Cannot open the file or one of its folders: {}. File conditions do not follow symlinked files or folders.",
                std::io::Error::last_os_error()
            ));
        }
        file = unsafe { File::from_raw_fd(fd) };
    }
    let before = file.metadata().map_err(|error| error.to_string())?;
    if !before.is_file() || before.len() > MAX_FILE_BYTES {
        return Err("Choose a regular text file of at most 256 KiB".into());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let after = file.metadata().map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES
        || bytes.len() as u64 != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err(
            "The file changed while being checked; it will be checked again on schedule".into(),
        );
    }
    if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        return Err("Choose a UTF-8 text file".into());
    }
    Ok((
        FileSnapshot {
            digest: format!("{:x}", Sha256::digest(&bytes)),
            bytes: bytes.len() as u64,
            observed_at: now,
        },
        after.modified().ok(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn file_reads_are_bounded_text_and_reject_unsafe_paths_and_links() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let root = root.to_str().unwrap();
        for path in [
            "",
            "../other",
            "/tmp/file",
            ".env",
            "build/../file",
            "build/./file",
            "build/.git/file",
            "build\\file",
        ] {
            assert!(FileChange::new(root.into(), path.into()).is_err(), "{path}");
        }
        std::fs::write(project.path().join("status"), "").unwrap();
        assert_eq!(read(root, "status", 1).unwrap().bytes, 0);
        std::fs::write(
            project.path().join("status"),
            vec![b'x'; MAX_FILE_BYTES as usize + 1],
        )
        .unwrap();
        assert!(read(root, "status", 1).unwrap_err().contains("256 KiB"));
        std::fs::write(project.path().join("status"), b"binary\0data").unwrap();
        assert!(read(root, "status", 1).unwrap_err().contains("UTF-8"));
        assert!(read(root, "missing", 1).is_err());
        std::fs::create_dir(project.path().join("folder")).unwrap();
        assert!(read(root, "folder", 1).is_err());
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("status"), "outside").unwrap();
        symlink(outside.path().join("status"), project.path().join("link")).unwrap();
        symlink(outside.path(), project.path().join("directory-link")).unwrap();
        assert!(read(root, "link", 1).is_err());
        assert!(read(root, "directory-link/status", 1).is_err());
    }

    #[test]
    fn replacing_or_removing_a_project_never_follows_its_new_symlink() {
        let parent = tempfile::tempdir().unwrap();
        let project = parent.path().canonicalize().unwrap().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("status"), "original").unwrap();
        let root = project.to_str().unwrap();
        let baseline = read(root, "status", 1).unwrap();
        std::fs::rename(&project, project.with_file_name("moved")).unwrap();
        assert!(read(root, "status", 2).is_err());
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("status"), "outside").unwrap();
        symlink(outside.path(), &project).unwrap();
        assert!(read(root, "status", 3).is_err());
        let mut condition = FileChange::new(root.into(), "status".into()).unwrap();
        condition.baseline = Some(baseline.clone());
        assert!(!condition.observe(&[root.into()], 3));
        assert_eq!(condition.baseline, Some(baseline));
        assert!(condition.last_error.is_some());
        assert!(!condition.observe(&[], 4));
        assert!(condition
            .last_error
            .as_ref()
            .unwrap()
            .contains("no longer shared"));
    }
}
