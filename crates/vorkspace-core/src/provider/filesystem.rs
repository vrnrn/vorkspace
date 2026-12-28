//! Keep the provider's credentials and a turn-private temporary directory
//! usable while limiting writes to the folders approved in Settings.
//! Codex's own seatbelt profile handles normal turns. macOS cannot apply
//! that restricted profile twice, so only its unrestricted mode needs ours.
use super::{AccessMode, Command, Kind, Request};
use std::path::Path;

pub(super) fn external(request: &Request) -> bool {
    request.settings.filesystem_roots.is_some()
        && (request.kind != Kind::Codex
            || (request.settings.access == AccessMode::FullAccess
                && !request.settings.plan
                && !request.settings.team_review))
}

pub(super) fn command(request: &Request, temp: Option<&Path>) -> Result<Command, String> {
    let Some(roots) = request.settings.filesystem_roots.as_deref() else {
        return Ok(Command::new(&request.binary));
    };
    let scratch = temp
        .ok_or("Missing temporary directory for this session.")?
        .canonicalize()
        .map_err(|e| format!("Cannot open the temporary folder: {e}"))?;
    let cwd = request
        .cwd
        .canonicalize()
        .map_err(|e| format!("Cannot open the working folder: {e}"))?;
    for root in roots {
        let path = Path::new(root);
        if !path.is_absolute()
            || path.parent().is_none()
            || path.canonicalize().as_deref().ok() != Some(path)
        {
            return Err("A shared folder changed before this session could start. Check Settings → Filesystem.".into());
        }
    }
    let home = request.settings.bot.as_ref().is_some_and(|bot| {
        crate::bot::files::valid_id(&bot.id)
            && bot
                .root
                .parent()
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|parent| cwd == parent.join("bots").join(&bot.id))
    });
    if !home && !roots.iter().any(|root| cwd.starts_with(root)) {
        return Err("The working directory is outside the shared folders.".into());
    }

    let mut command = if external(request) {
        #[cfg(target_os = "macos")]
        {
            restricted_command(request, &scratch, &cwd, roots)?
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Err("This provider needs macOS folder controls for this access mode.".into());
        }
    } else {
        Command::new(&request.binary)
    };
    for name in ["TMPDIR", "TMP", "TEMP"] {
        command.env(name, &scratch);
    }
    Ok(command)
}

#[cfg(target_os = "macos")]
fn restricted_command(
    request: &Request,
    temp: &Path,
    cwd: &Path,
    roots: &[String],
) -> Result<Command, String> {
    use std::path::PathBuf;
    let mut folders = vec![temp.to_owned()];
    let writable = !request.settings.plan
        && !request.settings.team_review
        && request.settings.access != AccessMode::ReadOnly;
    if writable {
        folders.extend(roots.iter().map(PathBuf::from));
        if !folders.iter().any(|root| cwd.starts_with(root)) {
            folders.push(cwd.to_owned());
        }
    }
    let home = crate::user_home()
        .ok_or("Cannot locate the provider’s home directory.")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let mut state: Vec<&str> = match request.kind {
        Kind::Codex => vec![".codex"],
        Kind::Claude => vec![
            ".claude",
            ".claude.json",
            ".claude.json.lock",
            ".local/state/claude",
            "Library/Caches/claude-cli-nodejs",
        ],
        Kind::Omp => vec![".omp", ".config/omp", ".local/share/omp"],
        Kind::Unsupported => return Err("Unknown provider.".into()),
    };
    // Package managers use shared caches and locks while building even local
    // dependencies. Never grant the executable or config directories.
    if writable {
        state.extend([
            ".cargo/registry",
            ".cargo/git",
            ".cargo/.global-cache",
            ".cargo/.global-cache-journal",
            ".cargo/.global-cache-shm",
            ".cargo/.global-cache-wal",
            ".cargo/.package-cache",
            ".cargo/.package-cache-mutate",
            ".npm/_cacache",
            ".npm/_logs",
        ]);
    }
    folders.extend(state.into_iter().map(|dir| home.join(dir)));
    // Bind paths as parameters. File names containing quotes, backslashes,
    // whitespace or shell syntax never become profile syntax or shell code.
    let mut command = Command::new("/usr/bin/sandbox-exec");
    let mut profile = String::from(
        r#"(version 1)
(allow default)
(deny file-write*)
(allow file-write* (literal "/dev/null") (literal "/dev/tty") (subpath "/dev/fd")
"#,
    );
    for (index, path) in folders.iter().enumerate() {
        let value = path
            .to_str()
            .ok_or("Cannot represent this folder as text.")?;
        command.arg(format!("-DROOT{index}={value}"));
        profile.push_str(&format!(" (subpath (param \"ROOT{index}\"))"));
    }
    profile.push(')');
    command.arg("-p").arg(profile).arg(&request.binary);
    if request.kind == Kind::Claude {
        command.env("CLAUDE_CODE_TMPDIR", temp);
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Settings;
    use std::{fs, path::PathBuf};

    fn request(root: &Path) -> Request {
        Request {
            kind: Kind::Codex,
            cwd: root.to_owned(),
            binary: PathBuf::from("/bin/sh"),
            prompt: "test".into(),
            model: None,
            provider_id: None,
            settings: Settings {
                filesystem_roots: Some(vec![root.to_str().unwrap().to_owned()]),
                access: AccessMode::FullAccess,
                ..Settings::default()
            },
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_provider_processes_can_write_shared_roots_and_scratch_but_never_siblings_or_escaped_links(
    ) {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        let root = dir.join("inside space and \"quote\"");
        let other = dir.join("also shared");
        let scratch = dir.join("tmp");
        let sibling = dir.join("private");
        for p in [&root, &other, &scratch, &sibling] {
            fs::create_dir(p).unwrap();
        }
        symlink(&sibling, root.join("linked")).unwrap();
        let mut request = request(&root);
        request
            .settings
            .filesystem_roots
            .as_mut()
            .unwrap()
            .push(other.to_str().unwrap().to_owned());
        for kind in [Kind::Codex, Kind::Claude, Kind::Omp] {
            request.kind = kind;
            let output = command(&request, Some(&scratch))
                .unwrap()
                .current_dir(&root)
                .arg("-c")
                .arg(
                    r#"
                set -e
                echo ok > local
                echo ok > "$1/shared"
                echo ok > "$TMPDIR/scratch"
                if /usr/bin/touch "$2/direct"; then exit 21; fi
                if /usr/bin/touch "$PWD/linked/escaped"; then exit 22; fi
                "#,
                )
                .arg("probe")
                .arg(&other)
                .arg(&sibling)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{kind:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(root.join("local").is_file());
            assert!(other.join("shared").is_file());
            assert!(scratch.join("scratch").is_file());
            assert_eq!(fs::read_dir(&sibling).unwrap().count(), 0);
        }
        request.settings.access = AccessMode::ReadOnly;
        let output = command(&request, Some(&scratch))
            .unwrap()
            .current_dir(&root)
            .args(["-c", "echo no > forbidden"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!root.join("forbidden").exists());
    }

    #[test]
    fn no_implicit_cwd_grant_or_silent_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut req = request(&root);
        assert!(command(&req, None).is_err());
        req.cwd = root.parent().unwrap().into();
        assert!(command(&req, Some(&root)).is_err());
        req.cwd = root.clone();
        req.settings.access = AccessMode::Auto;
        // A nested seatbelt profile breaks native Codex commands.
        assert!(!external(&req));
        req.settings.filesystem_roots = Some(vec!["/".into()]);
        assert!(command(&req, Some(&root)).is_err());
    }
}
