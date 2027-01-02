use crate::{kind::Kind, process};
use std::{
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn arguments(kind: Kind) -> Option<&'static [&'static str]> {
    match kind {
        Kind::Claude => Some(&["auth", "login"]),
        Kind::Codex => Some(&["login"]),
        _ => None,
    }
}
// Sign-in output may contain authorization codes. Discard it at the source.
fn login_command(binary: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(binary);
    crate::shell_env::apply_gui_env(&mut command);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(home) = crate::shell_env::home() {
        command.current_dir(home);
    }
    process::isolate(&mut command);
    command
}

/// The CLI opens its browser and owns credential writes. Never relay its URLs,
/// OAuth codes or tokens to logs, clipboard, or the native account metadata.
pub fn authenticate(kind: Kind, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let args =
        arguments(kind).ok_or("This provider does not offer a single browser sign-in flow")?;
    let _cli = crate::cli::in_use(kind)?;
    let binary =
        crate::cli::resolve(kind).ok_or_else(|| format!("{} CLI not installed", kind.label()))?;
    let mut child = login_command(&binary, args)
        .spawn()
        .map_err(|e| format!("Could not start {} sign-in: {e}", kind.label()))?;
    let _registration = process::register(child.id());
    let deadline = Instant::now() + Duration::from_secs(600);
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            break Err("Sign-in cancelled".into());
        }
        if Instant::now() >= deadline {
            break Err(format!(
                "{} sign-in timed out. Please try again.",
                kind.label()
            ));
        }
        if process::exited(&child) {
            break Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    };
    let status = process::terminate(&mut child, &_registration);
    result.and_then(|()| match status {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(format!("{} sign-in did not finish", kind.label())),
        Err(e) => Err(format!("Could not complete sign-in: {e}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_auth_uses_the_provider_flow_without_collecting_output() {
        assert_eq!(arguments(Kind::Claude), Some(["auth", "login"].as_slice()));
        assert_eq!(arguments(Kind::Codex), Some(["login"].as_slice()));
        assert_eq!(arguments(Kind::Unsupported), None);
        assert!(arguments(Kind::Omp).is_none());
        let mut command = login_command(Path::new("/usr/bin/false"), &[]);
        let child = command.spawn().unwrap();
        assert!(child.stdout.is_none() && child.stderr.is_none());
        assert!(!child.wait_with_output().unwrap().status.success());
    }
}
