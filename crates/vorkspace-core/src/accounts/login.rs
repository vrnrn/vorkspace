use crate::{kind::Kind, process};
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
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
/// The CLI opens its browser and owns credential writes. Never relay its URLs,
/// OAuth codes or tokens to logs, clipboard, or the native account metadata.
pub fn authenticate(kind: Kind, cancel: Arc<AtomicBool>) -> Result<(), String> {
    let args =
        arguments(kind).ok_or("This provider does not offer a single browser sign-in flow")?;
    let _cli = crate::cli::in_use(kind)?;
    let binary =
        crate::cli::resolve(kind).ok_or_else(|| format!("{} CLI not installed", kind.label()))?;
    let mut command = Command::new(binary);
    crate::shell_env::apply_gui_env(&mut command);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(home) = crate::shell_env::home() {
        command.current_dir(home);
    }
    process::isolate(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {} sign-in: {e}", kind.label()))?;
    let _registration = process::register(child.id());
    let mut stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        // Keep draining the pipe even after the bounded diagnostic tail fills.
        while let Ok(n) = stderr.read(&mut buffer) {
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..n]);
            if bytes.len() > 65_536 {
                bytes.drain(..bytes.len() - 65_536);
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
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
    let result = result.and_then(|()| match status {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => {
            let detail = rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
            let message = safe_detail(&detail);
            Err(if message.is_empty() {
                format!("{} sign-in exited unexpectedly", kind.label())
            } else {
                message
            })
        }
        Err(e) => Err(format!("Could not complete sign-in: {e}")),
    });
    drop(rx);
    let _ = reader.join();
    result
}
fn safe_detail(value: &str) -> String {
    let last = value
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or("");
    let urls = regex::Regex::new(r"(?i)https?://\S+").unwrap();
    urls.replace_all(last, "sign-in link")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_auth_commands_and_error_details_match_the_provider_flow() {
        assert_eq!(arguments(Kind::Claude), Some(["auth", "login"].as_slice()));
        assert_eq!(arguments(Kind::Codex), Some(["login"].as_slice()));
        assert_eq!(arguments(Kind::Unsupported), None);
        assert!(arguments(Kind::Omp).is_none());
        assert_eq!(
            safe_detail("first line\n Complete at https://example.test/?code=private\n"),
            "Complete at sign-in link"
        );
        assert_eq!(safe_detail(&"a".repeat(300)).len(), 240);
    }
}
