//! CLI discovery, installation locking and bounded subprocess calls.
mod discovery;
use crate::{kind::Kind, process};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::AtomicBool, Arc, OnceLock, RwLock},
    time::Duration,
};

// Shared with detached runners so an update waits for active CLI processes.
pub(crate) fn install_lock(kind: Kind) -> io::Result<File> {
    let dir = crate::shell_env::home()
        .ok_or_else(|| io::Error::other("No home directory"))?
        .join("Library/Caches/Vorkspace");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(dir.join(format!("{}.lock", kind.id())))
}

pub(crate) fn in_use(kind: Kind) -> Result<Option<File>, String> {
    // An unavailable cache also disables installation. Keep the CLI usable.
    let Ok(file) = install_lock(kind) else {
        return Ok(None);
    };
    file.try_lock_shared()
        .map_err(|_| format!("{} is updating. Try again shortly.", kind.label()))?;
    Ok(Some(file))
}

fn paths() -> &'static RwLock<HashMap<String, String>> {
    static PATHS: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    PATHS.get_or_init(Default::default)
}
pub fn initialize(overrides: &HashMap<String, String>) {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        *paths().write().unwrap() = overrides.clone();
    });
}
pub fn configured(kind: Kind) -> Option<PathBuf> {
    paths()
        .read()
        .unwrap()
        .get(kind.id())
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
}
/// What a CLI command printed before it exited by itself.
pub(crate) struct Finished {
    pub success: bool,
    pub out: String,
    pub err: String,
}
pub fn output(
    binary: &Path,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<String, String> {
    let mut command = Command::new(binary);
    crate::shell_env::apply_gui_env(&mut command);
    command.args(args).current_dir(cwd);
    let done = finish(command, timeout, &AtomicBool::new(false))?;
    if done.success {
        Ok(done.out)
    } else {
        Err(format!("{} {}", done.err, done.out).trim().to_owned())
    }
}
/// Run a short command to its end, stopping it at the timeout or when `cancel` is set.
pub(crate) fn finish(
    mut command: Command,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Finished, String> {
    let (closed, shutdown) = io::pipe().map_err(|e| e.to_string())?;
    let closed = Arc::new(closed);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::isolate(&mut command);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let registration = process::register(child.id());
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut result = Vec::new();
            let mut chunk = [0; 4096];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                result.extend_from_slice(&chunk[..n]);
                if result.len() > 65536 {
                    result.drain(..result.len() - 65536);
                }
            }
            String::from_utf8_lossy(&result).trim().to_owned()
        })
    };
    let stdout = read(Box::new(process::Output::new(
        child.stdout.take().unwrap(),
        closed.clone(),
    )));
    let stderr = read(Box::new(process::Output::new(
        child.stderr.take().unwrap(),
        closed,
    )));
    let exited = process::wait_unless_cancelled(&child, timeout, cancel);
    let status = process::terminate(&mut child, &registration);
    drop(shutdown);
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    if !exited {
        return Err("CLI command timed out".into());
    }
    Ok(Finished {
        success: status.map_err(|e| e.to_string())?.success(),
        out,
        err,
    })
}
#[derive(Clone, Debug)]
pub struct Inspection {
    pub path: PathBuf,
    pub version: String,
}
pub fn inspect(kind: Kind, path: Option<&str>) -> Result<Inspection, String> {
    if !kind.is_supported() {
        return Err("Unknown provider.".into());
    }
    let path = match path.filter(|s| !s.trim().is_empty()) {
        Some(p) => {
            let p = PathBuf::from(p);
            if !p.is_absolute() {
                return Err("Enter an absolute path to the CLI executable.".into());
            }
            p
        }
        None => resolve_auto(kind).ok_or("CLI could not be resolved")?,
    };
    if !path.is_file() {
        return Err("CLI executable does not exist.".into());
    }
    let cwd = crate::shell_env::dirs_home()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let version = output(&path, &["--version".into()], &cwd, Duration::from_secs(10))?;
    if kind == Kind::Codex
        && !regex::Regex::new(r"^codex-cli\s+\d+\.\d+\.\d+")
            .unwrap()
            .is_match(&version)
    {
        return Err("Codex CLI returned an invalid version.".into());
    }
    Ok(Inspection { path, version })
}

/// GUI apps may not inherit the login shell PATH. Try the same common user and
/// system install locations as harness.rs, plus Claude's versioned native install.
/// An explicit override wins and errors at launch rather than silently falling back.
pub fn resolve(kind: Kind) -> Option<PathBuf> {
    if !kind.is_supported() {
        return None;
    }
    if let Some(path) = configured(kind) {
        return Some(path);
    }
    resolve_auto(kind)
}
pub fn resolve_auto(kind: Kind) -> Option<PathBuf> {
    if !kind.is_supported() {
        return None;
    }
    let key = format!("VORKSPACE_{}_BINARY", kind.id().to_uppercase());
    if let Some(path) = std::env::var_os(key).filter(|s| !s.is_empty()) {
        return Some(path.into());
    }
    candidates(kind)
        .into_iter()
        .find(|path| discovery::matches(kind, path))
}
/// Executables with this CLI's name, in the order they are tried.
pub(crate) fn candidates(kind: Kind) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> =
        Some(std::ffi::OsString::from(crate::shell_env::gui_search_path()))
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join(kind.id()))
            .collect();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for dir in [
            ".local/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".cargo/bin",
            "n/bin",
        ] {
            candidates.push(home.join(dir).join(kind.id()));
        }
        if kind == Kind::Claude {
            candidates.push(home.join(".claude/local/claude"));
            let dir = home.join(".local/share/claude/versions");
            let mut versions: Vec<_> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            versions.sort_by_key(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .split('.')
                    .map(|s| s.parse::<u32>().unwrap_or(0))
                    .collect::<Vec<_>>()
            });
            candidates.extend(versions.into_iter().rev());
        }
    }
    for dir in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/snap/bin",
    ] {
        candidates.push(Path::new(dir).join(kind.id()));
    }
    candidates.retain(|path| executable(path));
    candidates
}
/// An explicit path can bypass discovery. Check it before offering it in setup.
pub(crate) fn usable_binary(kind: Kind, path: &Path) -> bool {
    executable(path) && discovery::matches(kind, path)
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn output_keeps_parent_diagnostics_without_waiting_for_detached_writers() {
        let python = crate::shell_env::resolve_gui_binary("python3").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let script = r#"
import os, pathlib, time
root = pathlib.Path.cwd()
read_ready, write_ready = os.pipe()
if os.fork() == 0:
    os.close(read_ready)
    os.setsid()
    os.write(write_ready, b'1')
    os.close(write_ready)
    until = time.monotonic() + 10
    while root.exists() and not (root / 'release').exists() and time.monotonic() < until:
        time.sleep(0.01)
    os._exit(0)
os.close(write_ready)
assert os.read(read_ready, 1) == b'1'
os.write(1, b'installer stdout\n')
os.write(2, b'installer stderr\n')
os._exit(17)
"#;
            let result = output(
                &python,
                &["-c".into(), script.into()],
                &cwd,
                Duration::from_secs(3),
            );
            tx.send(result).unwrap();
        });
        let result = rx.recv_timeout(Duration::from_secs(3));
        std::fs::write(dir.path().join("release"), "").unwrap();
        worker.join().unwrap();
        assert_eq!(
            result.expect("detached writer kept output capture open"),
            Err("installer stderr installer stdout".into())
        );
    }

    #[test]
    fn validates_executable_and_provider_version_before_saving() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("CLI with spaces");
        std::fs::write(&path, "#!/bin/sh\nprintf 'codex-cli 1.2.3\\n'\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            inspect(Kind::Codex, path.to_str()).unwrap().version,
            "codex-cli 1.2.3"
        );
        assert!(inspect(Kind::Codex, Some("relative/path"))
            .unwrap_err()
            .contains("absolute"));
        std::fs::write(&path, "#!/bin/sh\nprintf '1.10.3\\n'\n").unwrap();
        assert!(inspect(Kind::Codex, path.to_str())
            .unwrap_err()
            .contains("invalid version"));
    }

    #[test]
    fn unsupported_provider_never_executes_a_configured_binary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("retired-cli");
        let marker = dir.path().join("executed");
        std::fs::write(&path, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(inspect(Kind::Unsupported, path.to_str())
            .unwrap_err()
            .contains("Unknown provider"));
        assert!(!marker.exists());
    }
}
