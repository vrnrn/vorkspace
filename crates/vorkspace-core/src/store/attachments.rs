//! Private composer attachment ownership and conservative cold-start collection.
use super::{local_submissions::pid_alive, Store};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use std::io::Write;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
const ATTACHMENT_DIRECTORY: &str = "composer-attachments";
const ATTACHMENT_PUBLICATION_GRACE: Duration = Duration::from_secs(60 * 60);
const ATTACHMENT_COLLECTION_BUDGET: Duration = Duration::from_millis(250);
impl Store {
    /// Admit the UI before it can hold a cached path. A second instance skips collection.
    pub fn start_attachment_cache(&self) -> Result<(), String> {
        let Some(root) = self.data_dir() else {
            return Ok(());
        };
        let instance = uuid::Uuid::new_v4().to_string();
        let register = |conn| {
            register_attachment_process(conn, &instance, std::process::id(), pid_alive)
                .map_err(|e| e.to_string())
        };
        if !root.join(ATTACHMENT_DIRECTORY).is_dir() {
            register(&self.conn)?;
            return Ok(());
        }

        // Sample on the collector's own connection before foreground writes can
        // move a file from a saved draft into an in-flight submission. Any commit
        // by another connection, including another startup, cancels collection.
        let conn = crate::database::open(&self.path, crate::database::Access::Existing)?;
        let baseline = data_version(&conn).map_err(|e| e.to_string())?;
        if !register(&conn)? {
            return Ok(());
        }
        let root = root.to_path_buf();
        let cutoff = SystemTime::now();
        let _ = std::thread::Builder::new()
            .name("composer-attachment-gc".into())
            .spawn(move || {
                if let Err(error) = collect_cached_attachments(&conn, &root, cutoff, baseline) {
                    eprintln!("Composer attachment cleanup deferred: {error}");
                }
            });
        Ok(())
    }
    pub fn cache_attachment(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let root = self.data_dir().ok_or("Attachment storage is unavailable")?;
        cache_attachment(root, name, bytes)
    }
}
fn cache_attachment(root: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if bytes.len() > crate::composer::MAX_EMBED_BYTES as usize {
        return Err("Composer attachment exceeds 20 MiB".into());
    }
    let directory = root.join(ATTACHMENT_DIRECTORY);
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    if std::fs::symlink_metadata(&directory)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Attachment cache must not be a symlink".into());
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let basename = name.rsplit(['/', '\\']).next().unwrap_or("attachment");
    let mut size = 0;
    let name: String = basename
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':'))
        .take_while(|c| {
            size += c.len_utf8();
            size <= 120
        })
        .collect();
    let name = if name.trim_matches('.').is_empty() {
        "attachment"
    } else {
        &name
    };
    let path = directory.join(format!("{}-{name}", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
    let result = (|| {
        let mut file = options.open(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        // A durable path needs both the file contents and its directory
        // entry, including first creation of the cache directory itself.
        std::fs::File::open(&directory)?.sync_all()?;
        std::fs::File::open(root)?.sync_all()?;
        Ok::<_, std::io::Error>(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&path);
        return Err(error.to_string());
    }
    Ok(path)
}

fn data_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA data_version", [], |row| row.get(0))
}

fn register_attachment_process(
    conn: &Connection,
    instance: &str,
    pid: u32,
    alive: impl Fn(u32) -> bool,
) -> rusqlite::Result<bool> {
    // Every store gets an independent lease, including same-process opens.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let owners = tx
        .prepare("SELECT owner_instance, owner_pid FROM composer_attachment_processes")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut live_owner = false;
    for (owner, owner_pid) in owners {
        if alive(owner_pid) {
            live_owner = true;
        } else {
            tx.execute(
                "DELETE FROM composer_attachment_processes WHERE owner_instance = ?1",
                [owner],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO composer_attachment_processes(owner_instance, owner_pid) VALUES (?1, ?2)",
        params![instance, pid],
    )?;
    tx.commit()?;
    Ok(!live_owner)
}

fn collect_cached_attachments(
    conn: &Connection,
    root: &Path,
    cutoff: SystemTime,
    baseline: i64,
) -> rusqlite::Result<usize> {
    if data_version(conn)? != baseline {
        return Ok(0);
    }
    let read = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
    let collection =
        match scan_attachment_collection(&read, root, cutoff, ATTACHMENT_COLLECTION_BUDGET) {
            Ok(collection) => collection,
            Err(error) => {
                eprintln!("Composer attachment cleanup deferred: {error}");
                None
            }
        };
    read.commit()?;
    let Some(collection) = collection else {
        return Ok(0);
    };
    if Instant::now() >= collection.deadline {
        return Ok(0);
    }
    // Hold the writer only for the final version check and unlink.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let removed = if data_version(&tx)? == baseline {
        collection.remove_unreferenced()
    } else {
        0
    };
    tx.commit()?;
    Ok(removed)
}

#[derive(Debug)]
struct AttachmentCandidate {
    path: PathBuf,
    uuid: String,
}

#[derive(Debug)]
struct AttachmentCollection {
    directory: PathBuf,
    candidates: Vec<AttachmentCandidate>,
    deadline: Instant,
}

impl AttachmentCollection {
    fn remove_unreferenced(self) -> usize {
        let Ok(metadata) = std::fs::symlink_metadata(&self.directory) else {
            return 0;
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return 0;
        }
        let mut removed = 0;
        for candidate in self.candidates {
            if Instant::now() >= self.deadline {
                break;
            }
            match std::fs::remove_file(&candidate.path) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => eprintln!(
                    "Composer attachment cleanup deferred for {}: {error}",
                    candidate.path.display()
                ),
            }
        }
        removed
    }
}

fn scan_attachment_collection(
    conn: &Connection,
    root: &Path,
    now: SystemTime,
    budget: Duration,
) -> Result<Option<AttachmentCollection>, String> {
    let deadline = Instant::now() + budget;
    struct ProgressBudget<'a>(&'a Connection);
    impl Drop for ProgressBudget<'_> {
        fn drop(&mut self) {
            let _ = self.0.progress_handler(0, None::<fn() -> bool>);
        }
    }
    conn.progress_handler(1000, Some(move || Instant::now() >= deadline))
        .map_err(|error| error.to_string())?;
    let _progress = ProgressBudget(conn);
    let directory = root.join(ATTACHMENT_DIRECTORY);
    match std::fs::symlink_metadata(&directory) {
        Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut candidates = Vec::new();
    for entry in entries {
        check_collection_budget(deadline)?;
        let entry = entry.map_err(|error| error.to_string())?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(uuid) = name
            .get(..36)
            .filter(|uuid| uuid::Uuid::parse_str(uuid).is_ok())
        else {
            continue;
        };
        if name.as_bytes().get(36) != Some(&b'-') {
            continue;
        }
        // Never follow directory entries or symlinks outside this owned cache.
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map_err(|error| error.to_string())?;
        if now.duration_since(modified).unwrap_or_default() < ATTACHMENT_PUBLICATION_GRACE {
            continue;
        }
        candidates.push(AttachmentCandidate {
            path: entry.path(),
            uuid: uuid.to_owned(),
        });
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let ids = candidates
        .iter()
        .map(|candidate| candidate.uuid.as_str())
        .collect::<HashSet<_>>();
    let mut referenced = HashSet::new();
    // One streaming pass, independent of candidate count. All durable text
    // owners participate, including saved turns, Bot blocks,
    // receipts and Bot artifacts.
    // Scanning raw strings also retains references in malformed recovery rows.
    let mut statement = conn
        .prepare("SELECT payload FROM attachment_sources")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        check_collection_budget(deadline)?;
        let raw = row
            .get_ref(0)
            .map_err(|e| e.to_string())?
            .as_str()
            .map_err(|e| e.to_string())?;
        collect_attachment_references(raw, &ids, &mut referenced, deadline)?;
        if referenced.len() == ids.len() {
            return Ok(None);
        }
    }
    // No files are removed until every reference source has been inspected.
    check_collection_budget(deadline)?;
    candidates.retain(|candidate| !referenced.contains(&candidate.uuid));
    Ok((!candidates.is_empty()).then_some(AttachmentCollection {
        directory,
        candidates,
        deadline,
    }))
}

fn collect_attachment_references(
    raw: &str,
    candidates: &HashSet<&str>,
    referenced: &mut HashSet<String>,
    deadline: Instant,
) -> Result<(), String> {
    let mut start = 0;
    while start < raw.len() {
        check_collection_budget(deadline)?;
        let mut end = (start + 64 * 1024).min(raw.len());
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        let chunk = &raw[start..end];
        for (offset, _) in chunk.match_indices(ATTACHMENT_DIRECTORY) {
            let tail = &raw.as_bytes()[start + offset + ATTACHMENT_DIRECTORY.len()..];
            // Paths emitted by this module have a UUID immediately after the cache
            // directory. Also tolerate JSON-escaped separators and URL separators.
            for token in tail[..tail.len().min(64)].windows(36) {
                if token[8] != b'-' || token[13] != b'-' || token[18] != b'-' || token[23] != b'-' {
                    continue;
                }
                if let Ok(uuid) = std::str::from_utf8(token) {
                    if candidates.contains(uuid) {
                        referenced.insert(uuid.to_owned());
                    }
                }
            }
        }
        if end == raw.len() {
            break;
        }
        start = end - 64;
        while !raw.is_char_boundary(start) {
            start += 1;
        }
    }
    Ok(())
}

fn check_collection_budget(deadline: Instant) -> Result<(), String> {
    if Instant::now() >= deadline {
        Err("Attachment cleanup scan budget exceeded; all files preserved".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
