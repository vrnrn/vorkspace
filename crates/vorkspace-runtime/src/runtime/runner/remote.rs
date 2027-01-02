//! This Mac's end of an SSH connection to a runner on another one. OpenSSH
//! supplies the host's settings, keys and encryption.
use super::*;
use protocol::Feed;
use relay::{FEED, Question, READY};
use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, ChildStdin, Command, Stdio},
    sync::atomic::AtomicU64,
};
use vorkspace_core::store::{HistorySource, IndexedHistoryCursor, IndexedHistoryPage};

const CONNECT: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(35);
/// A login script may print a greeting, but not a flood.
const GREETING: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// A host from the person's SSH settings, or `user@host`.
    pub host: String,
    /// The Vorkspace executable there. A relative path starts at the home folder.
    pub app: String,
    /// The usual database when absent.
    pub database: Option<String>,
}

#[derive(Debug)]
pub struct ConnectError {
    pub message: String,
    /// Whether the same attempt could work later.
    pub retry: bool,
}

type Waiting = HashMap<u64, mpsc::Sender<Vec<u8>>>;

/// One live connection. Dropping it ends the SSH process.
pub struct Remote {
    child: Arc<Mutex<Child>>,
    input: Mutex<ChildStdin>,
    /// `None` once the connection has ended.
    waiting: Arc<Mutex<Option<Waiting>>>,
    next: AtomicU64,
}

impl Drop for Remote {
    fn drop(&mut self) {
        end(&self.child);
    }
}

fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

fn end(child: &Mutex<Child>) -> Option<i32> {
    let mut child = locked(child);
    let _ = child.kill();
    child.wait().ok()?.code()
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

impl Address {
    fn command(&self) -> Result<Command, String> {
        // SSH would read a leading dash as an option, which can run a command.
        if self.host.is_empty()
            || self.host.starts_with('-')
            || self
                .host
                .contains(|c: char| c.is_whitespace() || c.is_control())
        {
            return Err("Enter the Mac’s SSH name, such as mini or me@mini.local.".into());
        }
        let mut remote = format!("{} --vorkspace-relay {}", quoted(&self.app), relay::build());
        if let Some(database) = &self.database {
            remote = format!("{remote} {}", quoted(database));
        }
        let mut command = Command::new("/usr/bin/ssh");
        command.args(["-T", "-C"]);
        for option in [
            // There is no terminal to answer a password or host key question.
            "BatchMode=yes",
            "ConnectTimeout=10",
            // Notice a sleeping or unreachable Mac within 15 seconds.
            "ServerAliveInterval=5",
            "ServerAliveCountMax=3",
            "ClearAllForwardings=yes",
        ] {
            command.args(["-o", option]);
        }
        command.args(["--", &self.host, &remote]);
        Ok(command)
    }
}

impl Remote {
    /// Blocks until the other Mac is ready. The feed closes with the connection.
    pub fn connect(
        address: &Address,
    ) -> Result<(Self, async_channel::Receiver<Feed>), ConnectError> {
        let command = address.command().map_err(|message| ConnectError {
            message,
            retry: false,
        })?;
        Self::open(command)
    }

    fn open(mut command: Command) -> Result<(Self, async_channel::Receiver<Feed>), ConnectError> {
        let lost = |error: std::io::Error| ConnectError {
            message: format!("Could not start SSH: {error}"),
            retry: true,
        };
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(lost)?;
        let input = child.stdin.take().expect("piped");
        let mut output = BufReader::new(child.stdout.take().expect("piped"));
        let mut errors = child.stderr.take().expect("piped");
        let errors = std::thread::spawn(move || {
            let mut tail = Vec::new();
            let mut chunk = [0; 1024];
            while let Ok(read @ 1..) = errors.read(&mut chunk) {
                tail.extend(&chunk[..read]);
                tail.drain(..tail.len().saturating_sub(4096));
            }
            String::from_utf8_lossy(&tail).trim().to_owned()
        });
        let child = Arc::new(Mutex::new(child));
        let (opened, opening) = mpsc::channel::<()>();
        let watched = child.clone();
        std::thread::spawn(move || {
            if opening.recv_timeout(CONNECT) == Err(mpsc::RecvTimeoutError::Timeout) {
                end(&watched);
            }
        });
        let hello = greeting(&mut output).and_then(|()| read::<Result<(), String>>(&mut output));
        drop(opened);
        match hello {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                end(&child);
                return Err(ConnectError {
                    message,
                    retry: false,
                });
            }
            Err(_) => {
                // Output closes just before the process reports why it ended.
                let code = exit_code(&child);
                let detail = errors.join().unwrap_or_default();
                return Err(refused(code, &detail));
            }
        }
        let waiting = Arc::new(Mutex::new(Some(Waiting::new())));
        let (feed, changes) = async_channel::bounded(64);
        let (ended, answers) = (child.clone(), waiting.clone());
        std::thread::spawn(move || {
            receive(output, &answers, &feed);
            // Dropping the senders fails every question still waiting.
            locked(&answers).take();
            end(&ended);
        });
        let remote = Self {
            child,
            input: Mutex::new(input),
            waiting,
            next: AtomicU64::new(FEED + 1),
        };
        Ok((remote, changes))
    }

    fn ask<T: serde::de::DeserializeOwned>(&self, query: Query) -> Result<T, String> {
        const LOST: &str = "The connection to that Mac was lost.";
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = mpsc::channel();
        locked(&self.waiting)
            .as_mut()
            .ok_or(LOST)?
            .insert(id, answer);
        let sent = write(&mut *locked(&self.input), &Question { id, query });
        let answer = match sent {
            Ok(()) => answered.recv_timeout(ANSWER),
            Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
        };
        if let Some(waiting) = locked(&self.waiting).as_mut() {
            waiting.remove(&id);
        }
        let bytes = answer.map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "That Mac took too long to answer.",
            mpsc::RecvTimeoutError::Disconnected => LOST,
        })?;
        serde_json::from_slice::<Result<T, String>>(&bytes).map_err(failure)?
    }
}

/// Output closing does not mean the process has already exited.
fn exit_code(child: &Mutex<Child>) -> Option<i32> {
    for _ in 0..50 {
        if let Ok(Some(status)) = locked(child).try_wait() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    end(child)
}

fn refused(code: Option<i32>, detail: &str) -> ConnectError {
    let last = detail.lines().last().unwrap_or_default();
    match code {
        // The remote shell could not run the program.
        Some(126 | 127) => ConnectError {
            message: "Vorkspace isn’t installed on that Mac.".into(),
            retry: false,
        },
        // SSH's own failures, such as a Mac that is asleep.
        Some(255) | None => ConnectError {
            message: if last.is_empty() {
                "Could not reach that Mac.".into()
            } else {
                format!("Could not reach that Mac. {last}")
            },
            retry: true,
        },
        // An older Vorkspace rejects the option it doesn't know.
        Some(_) => ConnectError {
            message: format!("Vorkspace could not start on that Mac. {last}"),
            retry: false,
        },
    }
}

fn greeting(output: &mut impl BufRead) -> Result<(), String> {
    let mut seen = Vec::new();
    for byte in output.bytes().take(GREETING) {
        seen.push(byte.map_err(failure)?);
        if seen.ends_with(READY) {
            return Ok(());
        }
    }
    Err("No reply from Vorkspace.".into())
}

fn receive(
    mut output: impl Read,
    waiting: &Mutex<Option<Waiting>>,
    feed: &async_channel::Sender<Feed>,
) {
    while let Ok(mut bytes) = wire::read_bytes(&mut output) {
        let Some(id) = bytes.first_chunk().copied().map(u64::from_be_bytes) else {
            return;
        };
        bytes.drain(..8);
        if id == FEED {
            // A reader that stopped keeping up starts over on a new connection.
            let Ok(change) = serde_json::from_slice(&bytes) else {
                return;
            };
            if feed.try_send(change).is_err() {
                return;
            }
        } else if let Some(answer) = locked(waiting).as_mut().and_then(|w| w.remove(&id)) {
            let _ = answer.send(bytes);
        }
    }
}

/// The current connection to one Mac. Open chats keep this across reconnects.
#[derive(Default)]
pub struct Link(Mutex<Option<Arc<Remote>>>);

impl Link {
    pub fn set(&self, remote: Option<Remote>) {
        let old = std::mem::replace(&mut *locked(&self.0), remote.map(Arc::new));
        drop(old);
    }
}

impl HistorySource for Link {
    fn history_page(
        &self,
        session: i64,
        cursor: Option<&IndexedHistoryCursor>,
        turns: usize,
    ) -> Result<IndexedHistoryPage, String> {
        let remote = locked(&self.0).clone();
        remote
            .ok_or("Not connected to that Mac.")?
            .ask(Query::History {
                session,
                cursor: cursor.cloned(),
                turns,
            })
    }
}

#[cfg(test)]
mod tests;
