//! Ask a CLI whether it is signed in. Its answer can name an account or part of
//! a key, so only the yes or no leaves this file.
use crate::{cli, kind::Kind, shell_env};
use std::{path::Path, process::Command, sync::atomic::AtomicBool, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliStatus {
    SignedIn,
    SignedOut,
    Missing,
    /// A candidate exists but can't run as the requested CLI.
    Unavailable(String),
    /// The CLI is installed but its sign-in is not known.
    Unknown(String),
}

/// Blocks while the CLI answers. A cancelled check returns early and its
/// result means nothing.
pub fn status(kind: Kind, cancel: &AtomicBool) -> CliStatus {
    match cli::resolve(kind) {
        Some(path) if cli::usable_binary(kind, &path) => ask(kind, &path, cancel),
        Some(path) if !path.is_file() => CliStatus::Missing,
        None if kind != Kind::Omp || cli::candidates(kind).is_empty() => CliStatus::Missing,
        _ if kind == Kind::Omp => CliStatus::Unavailable(
            "I couldn’t start the omp coding agent. Check that you installed the right program."
                .into(),
        ),
        _ => CliStatus::Unavailable(format!(
            "I couldn’t start {}. Check its installation and permissions.",
            kind.label()
        )),
    }
}

fn ask(kind: Kind, binary: &Path, cancel: &AtomicBool) -> CliStatus {
    let args: &[&str] = match kind {
        Kind::Claude => &["auth", "status"],
        Kind::Codex => &["login", "status"],
        _ => {
            return CliStatus::Unknown(format!(
                "Installed, but {} can’t report whether it’s signed in.",
                kind.label()
            ))
        }
    };
    let _cli = match cli::in_use(kind) {
        Ok(cli) => cli,
        Err(updating) => return CliStatus::Unavailable(updating),
    };
    let mut command = Command::new(binary);
    shell_env::apply_gui_env(&mut command);
    if kind == Kind::Claude {
        // The same account settings a turn would start with.
        shell_env::apply_claude_env(&mut command);
    }
    command.args(args);
    if let Some(home) = shell_env::home() {
        command.current_dir(home);
    }
    let signed_in = match cli::finish(command, TIMEOUT, cancel) {
        Ok(done) if kind == Kind::Claude => claude(&done),
        Ok(done) => codex(&done),
        Err(_) => None,
    };
    match signed_in {
        Some(true) => CliStatus::SignedIn,
        Some(false) => CliStatus::SignedOut,
        None => CliStatus::Unknown(format!(
            "Installed, but {} didn’t say whether it’s signed in.",
            kind.label()
        )),
    }
}

fn claude(done: &cli::Finished) -> Option<bool> {
    let answer: serde_json::Value = serde_json::from_str(&done.out).ok()?;
    answer["loggedIn"].as_bool()
}

fn codex(done: &cli::Finished) -> Option<bool> {
    let says = |text: &str| {
        done.err
            .lines()
            .chain(done.out.lines())
            .any(|line| line.trim_start().starts_with(text))
    };
    if done.success && says("Logged in") {
        Some(true)
    } else if !done.success && says("Not logged in") {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::PermissionsExt,
        path::PathBuf,
        sync::{atomic::Ordering, Arc},
        time::Instant,
    };

    fn fake(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("cli");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
    fn unknown(status: &CliStatus) -> &str {
        match status {
            CliStatus::Unknown(reason) => reason,
            other => panic!("expected an unknown sign-in, got {other:?}"),
        }
    }

    #[test]
    fn each_cli_answer_keeps_its_own_state_and_never_leaves_this_file() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |kind, script: &str| ask(kind, &fake(dir.path(), script), &false.into());
        let claude = r#"[ "$*" = "auth status" ] || exit 9
echo '{"loggedIn": true, "email": "someone@example.test"}'"#;
        assert_eq!(ask(Kind::Claude, claude), CliStatus::SignedIn);
        assert_eq!(
            ask(Kind::Claude, r#"echo '{"loggedIn": false}'; exit 1"#),
            CliStatus::SignedOut
        );
        let codex = r#"[ "$*" = "login status" ] || exit 9
echo 'WARNING: a note' >&2; echo 'Logged in using an API key - sk-secret' >&2"#;
        assert_eq!(ask(Kind::Codex, codex), CliStatus::SignedIn);
        assert_eq!(
            ask(Kind::Codex, "echo 'Not logged in' >&2; exit 1"),
            CliStatus::SignedOut
        );
        for (kind, script) in [
            (Kind::Claude, "echo 'token sk-secret'"),
            (Kind::Claude, r#"echo '{"error":"sk-secret"}'; exit 1"#),
            (
                Kind::Codex,
                "echo 'Error checking login status: sk-secret' >&2; exit 1",
            ),
            // A failure never counts as signed in, whatever it printed.
            (Kind::Codex, "echo 'Logged in using sk-secret' >&2; exit 1"),
            (Kind::Codex, "exit 0"),
        ] {
            let status = ask(kind, script);
            assert!(!unknown(&status).contains("sk-secret"), "{status:?}");
        }
    }

    #[test]
    fn omp_is_found_without_being_run_or_called_signed_in() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let path = fake(dir.path(), &format!("touch '{}'", ran.display()));
        let status = ask(Kind::Omp, &path, &false.into());
        assert!(unknown(&status).contains("can’t report"));
        assert!(!ran.exists());
    }

    #[test]
    fn a_missing_cli_is_not_an_unanswered_one() {
        // Nextest gives each test its own process, so its environment is private.
        unsafe { std::env::set_var("VORKSPACE_CODEX_BINARY", "/nowhere/codex") };
        assert_eq!(status(Kind::Codex, &false.into()), CliStatus::Missing);
        let dir = tempfile::tempdir().unwrap();
        let path = fake(dir.path(), "echo 'Not logged in' >&2; exit 1");
        unsafe { std::env::set_var("VORKSPACE_CODEX_BINARY", &path) };
        assert_eq!(status(Kind::Codex, &false.into()), CliStatus::SignedOut);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            status(Kind::Codex, &false.into()),
            CliStatus::Unavailable(_)
        ));
    }

    #[test]
    fn unrelated_omp_is_not_offered_as_a_cli_with_unknown_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("omp");
        std::fs::rename(fake(dir.path(), "echo 'OpenMP runtime'"), &binary).unwrap();
        // Each test runs in a separate process.
        unsafe { std::env::set_var("VORKSPACE_OMP_BINARY", &binary) };
        assert!(matches!(
            status(Kind::Omp, &false.into()),
            CliStatus::Unavailable(_)
        ));
        std::fs::rename(fake(dir.path(), "echo 'omp --mode rpc'"), &binary).unwrap();
        assert!(matches!(
            status(Kind::Omp, &false.into()),
            CliStatus::Unknown(_)
        ));
    }

    #[test]
    fn cancelling_stops_the_cli_before_it_answers() {
        let dir = tempfile::tempdir().unwrap();
        let started = dir.path().join("started");
        let script = format!("touch '{}'; exec sleep 9", started.display());
        let path = fake(dir.path(), &script);
        let cancel = Arc::new(AtomicBool::new(false));
        let begun = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !started.exists() && begun.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                cancel.store(true, Ordering::Relaxed);
            });
            unknown(&ask(Kind::Codex, &path, &cancel));
        });
        assert!(started.exists());
        assert!(begun.elapsed() < Duration::from_secs(8));
    }
}
