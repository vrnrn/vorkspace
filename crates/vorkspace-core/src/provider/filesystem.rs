//! Guard against accidental writes outside the shared folders. This is not a
//! security boundary: a provider can still change its own configuration, read
//! anything the user can, and use connected services.
//!
//! Codex applies its own sandbox and can ask to leave it. Claude and omp have
//! none, so their restricted modes run inside this one. Full access is exactly
//! what it says and is never wrapped.
use super::{AccessMode, Command, Kind, Request};
use std::path::{Path, PathBuf};

/// Told to agents inside the outer sandbox, where a denied write is final.
pub(super) const NOTICE: &str = "Vorkspace limits file writes in this session to the shared folders, temporary folders and common build caches. A write elsewhere fails with \"Operation not permitted\", and approving the command does not change that. Tools that start their own macOS sandbox also fail here: for SwiftPM pass --disable-sandbox. If the work needs more, say so and ask the user to switch this session to Full access.";

pub(super) fn external(request: &Request) -> bool {
    let settings = &request.settings;
    settings.filesystem_roots.is_some()
        && matches!(request.kind, Kind::Claude | Kind::Omp)
        && (settings.plan || settings.access != AccessMode::FullAccess)
}

/// The folders were checked against Settings when this turn was bound. Checking
/// them again here would only add a second, different answer.
pub(super) fn command(request: &Request, temp: Option<&Path>) -> Result<Command, String> {
    let Some(roots) = request.settings.filesystem_roots.as_deref() else {
        return Ok(Command::new(&request.binary));
    };
    let scratch = temp
        .ok_or("Missing temporary directory for this session.")?
        .canonicalize()
        .map_err(|e| format!("Cannot open the temporary folder: {e}"))?;
    let mut command = if external(request) {
        #[cfg(target_os = "macos")]
        {
            restricted_command(request, &scratch, roots)?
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

/// Committing writes to the repository's own folder, which a linked worktree
/// or a shared subfolder keeps somewhere else.
fn repository_folders(root: &Path) -> Vec<PathBuf> {
    for folder in root.ancestors() {
        let git = folder.join(".git");
        if git.is_dir() {
            return vec![git];
        }
        let Some(target) = std::fs::read_to_string(&git)
            .ok()
            .and_then(|text| Some(folder.join(text.strip_prefix("gitdir:")?.trim())))
            .and_then(|path| path.canonicalize().ok())
        else {
            continue;
        };
        let common = std::fs::read_to_string(target.join("commondir"))
            .ok()
            .and_then(|path| target.join(path.trim()).canonicalize().ok());
        return std::iter::once(target).chain(common).collect();
    }
    Vec::new()
}

#[cfg(target_os = "macos")]
fn restricted_command(request: &Request, temp: &Path, roots: &[String]) -> Result<Command, String> {
    let writable = !request.settings.plan && request.settings.access != AccessMode::ReadOnly;
    let mut folders = vec![temp.to_owned()];
    if writable {
        folders.push("/private/tmp".into());
        // A Bot works from its own home, which is not a shared folder.
        let cwd = request
            .cwd
            .canonicalize()
            .map_err(|e| format!("Cannot open the working folder: {e}"))?;
        for root in roots.iter().map(PathBuf::from).chain([cwd]) {
            folders.extend(repository_folders(&root));
            folders.push(root);
        }
    }
    let home = crate::user_home()
        .ok_or("Cannot locate the provider’s home directory.")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let mut state: Vec<&str> = match request.kind {
        Kind::Claude => vec![
            ".claude",
            ".claude.json",
            ".claude.json.lock",
            ".local/state/claude",
            "Library/Caches/claude-cli-nodejs",
            // Claude saves a refreshed sign-in here.
            "Library/Keychains",
        ],
        Kind::Omp => vec![".omp", ".config/omp", ".local/share/omp"],
        _ => return Err("This provider applies its own folder controls.".into()),
    };
    // Package managers and toolchains use shared caches and locks while
    // building even local dependencies.
    if writable {
        state.extend([
            ".cache",
            ".cargo/registry",
            ".cargo/git",
            ".cargo/.global-cache",
            ".cargo/.global-cache-journal",
            ".cargo/.global-cache-shm",
            ".cargo/.global-cache-wal",
            ".cargo/.package-cache",
            ".cargo/.package-cache-mutate",
            ".npm",
            ".bun/install",
            ".yarn",
            ".gradle",
            ".swiftpm",
            ".ssh/known_hosts",
            "go/pkg",
            "Library/Caches",
            "Library/Developer/Xcode/DerivedData",
            "Library/pnpm",
            "Library/org.swift.swiftpm",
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
    use std::fs;

    fn request(root: &Path) -> Request {
        Request {
            kind: Kind::Claude,
            cwd: root.to_owned(),
            binary: PathBuf::from("/bin/sh"),
            prompt: "test".into(),
            model: None,
            provider_id: None,
            settings: Settings {
                filesystem_roots: Some(vec![root.to_str().unwrap().to_owned()]),
                access: AccessMode::Auto,
                ..Settings::default()
            },
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn restricted_modes_write_shared_roots_and_scratch_but_not_siblings_or_escaped_links() {
        use std::os::unix::fs::symlink;
        // Outside /private/tmp, which every writable mode can use.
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
        for kind in [Kind::Claude, Kind::Omp] {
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

    #[cfg(target_os = "macos")]
    #[test]
    fn full_access_is_not_wrapped_and_restricted_modes_can_commit_from_a_linked_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        let scratch = dir.join("tmp");
        let main = dir.join("main");
        fs::create_dir(&scratch).unwrap();
        fs::create_dir(&main).unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&main, &["worktree", "add", "-q", "../linked"]);
        let linked = dir.join("linked");
        let mut req = request(&linked);
        let run = |req: &Request, script: &str| {
            command(req, Some(&scratch))
                .unwrap()
                .current_dir(&linked)
                .args(["-c", script])
                .output()
                .unwrap()
        };
        // Only the linked worktree is shared. Its objects live in `main`.
        let output = run(
            &req,
            "echo change > file && git add file && git -c user.name=Test -c user.email=test@example.com commit -qm second",
        );
        assert!(output.status.success(), "{output:?}");
        assert!(!run(&req, "echo no > ../main/file").status.success());

        for kind in [Kind::Claude, Kind::Omp, Kind::Codex] {
            req.kind = kind;
            req.settings.access = AccessMode::FullAccess;
            assert!(!external(&req), "{kind:?}");
            let output = run(&req, "/usr/bin/sandbox-exec -p '(version 1)(allow default)' /usr/bin/true && echo yes > ../main/file");
            assert!(output.status.success(), "{kind:?}: {output:?}");
        }
        // Planning is read-only whatever the saved access is.
        req.kind = Kind::Claude;
        req.settings.plan = true;
        assert!(external(&req));
        assert!(!run(&req, "echo no > planned").status.success());
    }

    #[test]
    fn codex_keeps_its_own_sandbox_and_every_managed_turn_needs_a_scratch_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = request(dir.path());
        assert!(command(&req, None).is_err());
        req.kind = Kind::Codex;
        // A nested seatbelt profile breaks native Codex commands.
        assert!(!external(&req));
    }
}
