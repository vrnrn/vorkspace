//! CLI discovery and provider process environment.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::{
    io::{self, Read},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

pub(crate) const OPERATOR_ENV: [&str; 3] = [
    "VORKSPACE_APP_ENDPOINT",
    "VORKSPACE_APP_TOKEN",
    "VORKSPACE_APP_SESSION",
];

pub fn home() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|path| path.is_absolute())
        .or_else(|| {
            passwd_identity()
                .map(|identity| PathBuf::from(&identity.home))
                .filter(|path| path.is_absolute())
        })
}

const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(5);

static LOGIN_SHELL_ENV: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

pub(crate) fn dirs_home() -> Option<String> {
    home().map(|path| path.to_string_lossy().into_owned())
}

pub(crate) fn expand_home(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        return dirs_home()
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = dirs_home() {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

pub(crate) fn path_to_js(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

struct PasswdIdentity {
    home: String,
    user: String,
    shell: String,
    full_name: String,
}

fn passwd_identity() -> Option<PasswdIdentity> {
    let uid = unsafe { libc::getuid() };
    let mut buf = vec![0u8; 4096];
    let mut pwd = unsafe { std::mem::zeroed::<libc::passwd>() };
    let mut result = std::ptr::null_mut::<libc::passwd>();
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            &mut pwd,
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() {
        return None;
    }
    unsafe {
        let user = std::ffi::CStr::from_ptr(pwd.pw_name)
            .to_string_lossy()
            .into_owned();
        let home = std::ffi::CStr::from_ptr(pwd.pw_dir)
            .to_string_lossy()
            .into_owned();
        let shell = std::ffi::CStr::from_ptr(pwd.pw_shell)
            .to_string_lossy()
            .into_owned();
        let full_name = if pwd.pw_gecos.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(pwd.pw_gecos)
                .to_string_lossy()
                .into_owned()
        };
        if user.is_empty() || home.is_empty() {
            return None;
        }
        Some(PasswdIdentity {
            home,
            user,
            shell,
            full_name,
        })
    }
}

/// The first name on the macOS account, as a suggestion the user can edit.
pub fn account_first_name() -> Option<String> {
    first_name(&passwd_identity()?.full_name)
}

fn first_name(full_name: &str) -> Option<String> {
    // The account field may hold an office and phone number after a comma.
    let name = full_name.split(',').next()?.split_whitespace().next()?;
    Some(name.to_owned())
}

/// Resolve `name` the way a terminal would, then fall back to common install
/// dirs. Finder-launched apps inherit launchd's bare PATH.
pub(crate) fn resolve_gui_binary(name: &str) -> Option<PathBuf> {
    which_in_path(&gui_search_path(), name)
}

pub fn gui_search_path() -> String {
    gui_search_path_from(login_shell_path(), dirs_home(), std::env::var("PATH").ok())
}

fn gui_search_path_from(
    login_path: Option<String>,
    home: Option<String>,
    existing: Option<String>,
) -> String {
    let mut parts: Vec<PathBuf> = Vec::new();
    // Login-shell PATH first, inherited PATH next, fixed dirs last.
    if let Some(path) = login_path {
        parts.extend(std::env::split_paths(&path));
    }
    if let Some(existing) = existing {
        parts.extend(std::env::split_paths(&existing));
    }
    if let Some(home) = home {
        for dir in [
            ".local/bin",
            ".cargo/bin",
            ".claude/local",
            ".local/share/claude",
            ".npm-global/bin",
            ".bun/bin",
            "AppData/Roaming/npm",
            "AppData/Local/Yarn/bin",
            "scoop/shims",
        ] {
            parts.push(format!("{home}/{dir}").into());
        }
    }
    for dir in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/snap/bin",
    ] {
        parts.push(dir.into());
    }
    std::env::join_paths(parts)
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

const CLAUDE_ENV: &[&str] = &[
    "CLAUDE_CODE_USE_BEDROCK",
    "AWS_PROFILE",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
];
pub(crate) fn apply_claude_env(cmd: &mut Command) {
    let _ = gui_search_path();
    if let Ok(cache) = LOGIN_SHELL_ENV.lock() {
        for name in CLAUDE_ENV {
            if std::env::var_os(name).is_none() {
                if let Some(value) = cache.as_ref().and_then(|v| v.get(*name)) {
                    cmd.env(name, value);
                }
            }
        }
    }
}
/// Login-shell PATH, HOME/USER/SHELL from passwd, and a UTF-8 locale.
pub(crate) fn apply_gui_env(cmd: &mut Command) {
    // Launching Vorkspace from a Bot shell must never pass its authority on.
    for key in OPERATOR_ENV {
        cmd.env_remove(key);
    }
    cmd.env("PATH", gui_search_path());
    if let Some(id) = passwd_identity() {
        if std::env::var_os("HOME").is_none() {
            cmd.env("HOME", &id.home);
        }
        if std::env::var_os("USER").is_none() {
            cmd.env("USER", &id.user);
            cmd.env("LOGNAME", &id.user);
        }
        if std::env::var_os("SHELL").is_none() && !id.shell.is_empty() {
            cmd.env("SHELL", &id.shell);
        }
    } else if let Some(home) = dirs_home() {
        cmd.env("HOME", &home);
        if std::env::var_os("USERPROFILE").is_none() {
            cmd.env("USERPROFILE", &home);
        }
        if std::env::var_os("USER").is_none() {
            if let Ok(username) = std::env::var("USERNAME") {
                cmd.env("USER", username);
            }
        }
    }
    if std::env::var_os("LANG").is_none() && std::env::var_os("LC_ALL").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
}

fn which_in_path(path: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(std::ffi::OsStr::new(path)).find_map(|dir| {
        if dir.as_os_str().is_empty() {
            return None;
        }
        existing_binary(dir.join(name))
    })
}

fn existing_binary(path: PathBuf) -> Option<PathBuf> {
    is_executable_file(&path).then_some(path)
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn login_shell_path() -> Option<String> {
    let mut cache = LOGIN_SHELL_ENV.lock().ok()?;
    if cache.is_none() {
        *cache = Some(load_login_shell_env());
    }
    cache
        .as_ref()
        .and_then(|map| map.get("PATH").cloned())
        .filter(|value| !value.is_empty())
}

fn load_login_shell_env() -> HashMap<String, String> {
    load_unix_login_shell_env()
}

/// `-lic`, not `-lc`: zsh reads `.zshrc` only for interactive shells, and
/// version managers initialize from there.
fn load_unix_login_shell_env() -> HashMap<String, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut cmd = Command::new(shell);
    cmd.args(["-lic", "printenv"]);
    read_login_shell_env(cmd)
}

fn read_login_shell_env(mut cmd: Command) -> HashMap<String, String> {
    let Ok((closed, shutdown)) = io::pipe() else {
        return HashMap::new();
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::process::isolate(&mut cmd);
    let Ok(mut child) = cmd.spawn() else {
        return HashMap::new();
    };
    let registration = crate::process::register(child.id());
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        crate::process::Output::new(stdout, Arc::new(closed))
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let exited = crate::process::wait_for_exit(&child, LOGIN_SHELL_TIMEOUT);
    drop(shutdown);
    let status = crate::process::terminate(&mut child, &registration);
    let Ok(Ok(output)) = reader.join() else {
        return HashMap::new();
    };
    if !exited || status.is_err() {
        return HashMap::new();
    }
    let mut map = HashMap::new();
    for line in String::from_utf8_lossy(&output).lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if (key == "PATH" || CLAUDE_ENV.contains(&key)) && !value.is_empty() {
            map.insert(key.to_string(), value.to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_name_suggests_only_a_first_name() {
        assert_eq!(first_name("Sam Rivera,Room 4,555").as_deref(), Some("Sam"));
        assert_eq!(first_name("  Ana\tMaría ").as_deref(), Some("Ana"));
        assert_eq!(first_name(""), None);
        assert_eq!(first_name(" ,Room 4"), None);
    }

    #[test]
    fn login_shell_exit_returns_output_even_with_an_inherited_pipe() {
        let fixture = tempfile::tempdir().unwrap();
        let script = fixture.path().join("shell.sh");
        std::fs::write(&script, "/bin/sleep 15 &\nprintf 'PATH=/fixture/bin\\n'\n").unwrap();
        let mut command = Command::new("/bin/sh");
        command.arg(script);
        let environment = read_login_shell_env(command);
        assert_eq!(
            environment.get("PATH").map(String::as_str),
            Some("/fixture/bin")
        );
    }

    #[test]
    fn gui_search_path_puts_login_path_ahead_of_fallbacks() {
        let path = gui_search_path_from(
            Some("/login/bin".into()),
            Some("/home/me".into()),
            Some("/inherited/bin".into()),
        );
        let parts: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(parts[0], PathBuf::from("/login/bin"));
        assert_eq!(parts[1], PathBuf::from("/inherited/bin"));
        assert!(parts.contains(&PathBuf::from("/home/me/.local/bin")));
        assert!(parts.contains(&PathBuf::from("/opt/homebrew/bin")));
    }

    #[test]
    fn preserves_unix_backslash_filenames() {
        assert_eq!(path_to_js(Path::new(r"/tmp/a\b.txt")), r"/tmp/a\b.txt");
        assert_eq!(
            expand_home(Path::new(r"~\literal")),
            PathBuf::from(r"~\literal")
        );
    }
}
