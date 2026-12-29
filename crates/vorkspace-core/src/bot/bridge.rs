//! Session-scoped local app access. Provider children inherit only their own
//! capability. The host checks each request against the active turn and its access.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::shell_env::OPERATOR_ENV;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

// The Bot's whole manual for the app, sent with its context. One action per
// line: its fields, then only what the names do not say.
const ACTIONS: &str = r#"models.list {}
bots.list {}: specialties, seats, availability
bots.create {name,specialty,reason,evidence?}: Chief proposes a hire in this chat with a short role label
user.ask {question,ticket?}: Chief asks in this chat, then ends the turn
home.add_item {title,date?,time?}: Chief on direct request only
bots.send {to,message,details?,ticket?}: to is a Bot ID or name
epics.create {title,description?}
epics.update {id,title?,description?,revision?}
epics.list {limit?,offset?}
tasks.create {title,description?,owner?,epic?,priority?,criteria?,dependencies?}: owner Bot ID defaults to you, last two fields are string lists
tasks.update {id,owner?,epic?,status?,priority?,title?,description?,criteria?,dependencies?,note?,revision?}: todo|in-progress|blocked|in-review|done|cancelled, low|normal|high|urgent
tasks.log {id,note,artifact?}
tasks.list {owner?,epic?,status?,limit?,offset?}
tasks.read {id,logLimit?,logOffset?}: sessions and latest 50 log entries
sessions.start {ticket,title,instructions,cwd?,harness?,model?}: returns session number
sessions.list {}
sessions.read {id}
sessions.send {id,message}
sessions.stop {id}
workspace.list {}: tabs with panes and sashes, activePaneId, Bots and documents
workspace.open {kind,placement?,targetPaneId?}: tasks, sessions, session {id}, bot {bot}, botDocument {bot,document}, file {path} or search. Split right or down, else open a tab. Search without a split opens the fixed view and returns no pane ID.
workspace.focus {paneId}
workspace.close {paneId}
workspace.move {paneId|tabId,targetPaneId,edge}: left|right|top|bottom|tab
workspace.detach {paneId,index?}
workspace.reorder {tabId,index}
workspace.resize {tabId,sashPath,index,ratio}: listed sash, ratio along row or column (0..1)
folders.list {}: {id,name,sessionIds}
folders.move {sessionId,folderId?|newFolderName?}: omit both to ungroup
artifacts.list {kind?,limit?,offset?}
artifacts.read {id}
artifacts.write {title,body,kind?,summary?,id?}: document (Markdown) or html, id replaces
soul.read {}: {text,hash} of SOUL.md
soul.update {text,expectedHash}
memory.read {topic?}: {text,hash} of MEMORY.md, memory/<topic>.md or memory/archive.md. Missing text is null
memory.search {query,since?}: 24h, 7d, 2w or YYYY-MM-DD
memory.add {fact,topic?,until?}: YYYY-MM-DD
memory.replace {find,fact,topic?,until?}: match one entry
memory.remove {find,topic?}
habits.list {}
habits.add {name,instructions,schedule}: {kind:"hourly",minute}, {kind:"daily" or "weekdays",time:"HH:MM"} or {kind:"weekly",dayOfWeek,time}, Sunday 0
habits.update {id,name?,instructions?,schedule?,enabled?}
habits.run {id}
habits.remove {id}
chat.card {type:"choices",options}: 1-4 replies. Or {type:"habit",name,instructions,schedule}
"#;

const COMMAND_NOTES: &str = "? marks an optional field. workspace.* and folders.* accept cwd, a working directory under a shared folder. Use --input FILE or --input - for long JSON. Replies are {ok,result or error,requestId}. If a reply is unconfirmed, report it and never resend; the same action with --request-id ID returns the earlier result. Never print the credentials in the environment.";

fn help() -> String {
    format!("vorkspace app access\nUsage: vorkspace-desktop app ACTION --json '{{...}}' [--request-id ID]\nActions:\n{ACTIONS}{COMMAND_NOTES}\n")
}

pub(super) fn command_reference() -> String {
    format!("Prefer Vorkspace tools. Use dedicated bots, user, epics, tasks and sessions tools (e.g. tasks_list). Otherwise use app_read for queries or app_action for changes, e.g. app_read {{\"action\":\"memory.read\",\"input\":{{}}}}. CLI is fallback only. Read only in plan or read-only mode. Report denied access.\n{ACTIONS}{COMMAND_NOTES}")
}

#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    request_id: String,
    action: String,
    input: Value,
}
pub struct Call {
    pub run_id: Option<String>,
    /// Supplied by the runner from confirmed input, never by the CLI.
    pub request_origin: Option<super::RequestOrigin>,
    /// Forwarding limit metadata supplied by the runner.
    pub peer_hop: u8,
    /// Set by the runner for work requested by a peer, never by the CLI.
    pub peer_request: Option<String>,
    pub session: i64,
    pub request_id: String,
    pub action: String,
    pub input: Value,
    pub reply: mpsc::Sender<Result<Value, String>>,
}
pub struct Server {
    endpoint: String,
    secret: Arc<String>,
    // Closing this end wakes the listener even when no client connects.
    _shutdown: UnixStream,
}
impl Server {
    pub fn start() -> Result<(Self, async_channel::Receiver<Call>), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let endpoint = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let secret = Arc::new(format!("{:032x}", rand::random::<u128>()) + &super::new_id());
        let (shutdown, wake) = UnixStream::pair().map_err(|e| e.to_string())?;
        let connections = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = async_channel::bounded(32);
        let key = secret.clone();
        std::thread::spawn(move || {
            while !tx.is_closed() && wait_for_client(&listener, &wake) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if connections.fetch_add(1, Ordering::Relaxed) >= 16 {
                            connections.fetch_sub(1, Ordering::Relaxed);
                            continue;
                        }
                        let tx = tx.clone();
                        let key = key.clone();
                        let connections = connections.clone();
                        std::thread::spawn(move || {
                            let _ = serve(stream, &key, &tx);
                            connections.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });
        Ok((
            Self {
                endpoint,
                secret,
                _shutdown: shutdown,
            },
            rx,
        ))
    }
    pub fn environment(&self, session: i64) -> HashMap<String, String> {
        let [endpoint, credential, owner] = OPERATOR_ENV;
        HashMap::from([
            (endpoint.into(), self.endpoint.clone()),
            (credential.into(), token(&self.secret, session)),
            (owner.into(), session.to_string()),
        ])
    }
}
fn wait_for_client(listener: &TcpListener, wake: &UnixStream) -> bool {
    let mut descriptors = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        // Both descriptors remain open for this thread. A closed shutdown
        // peer takes precedence over a simultaneously queued connection.
        let result = unsafe { libc::poll(descriptors.as_mut_ptr(), descriptors.len() as _, -1) };
        if result >= 0 {
            return descriptors[1].revents == 0 && descriptors[0].revents & libc::POLLIN != 0;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
}

fn token(secret: &str, session: i64) -> String {
    Sha256::digest(format!("{secret}:{session}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn serve(
    mut stream: TcpStream,
    secret: &str,
    tx: &async_channel::Sender<Call>,
) -> Result<(), String> {
    // On macOS an accepted socket inherits the listener's non-blocking mode,
    // which would turn a client's first write arriving after accept into a
    // WouldBlock read and drop the connection.
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new((&stream).take(1_048_577));
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    if line.len() > 1_048_576 || !line.ends_with('\n') {
        return Err("Invalid app request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid app request")?;
    let expected = token(secret, wire.session);
    let equal = wire.token.len() == expected.len()
        && wire
            .token
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | a ^ b)
            == 0;
    if !equal
        || !wire.input.is_object()
        || wire.request_id.len() > 128
        || wire.request_id.is_empty()
    {
        return Err("Invalid app capability".into());
    }
    let (reply, result) = mpsc::channel();
    let request_id = wire.request_id;
    tx.send_blocking(Call {
        request_origin: None,
        run_id: None,
        peer_hop: 0,
        peer_request: None,
        session: wire.session,
        request_id: request_id.clone(),
        action: wire.action,
        input: wire.input,
        reply,
    })
    .map_err(|_| "App closed")?;
    let response = match result.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(value)) => json!({"ok":true,"result":value,"requestId":request_id}),
        Ok(Err(error)) => json!({"ok":false,"error":error,"requestId":request_id}),
        Err(_) => {
            json!({"ok":false,"error":"App request timed out. Delivery is unconfirmed. Do not resend.","requestId":request_id})
        }
    };
    writeln!(stream, "{response}").map_err(|e| e.to_string())
}
/// Runs before any GUI initialization, so a provider tool never opens a window.
pub fn client(args: &[String]) -> Result<Value, String> {
    if args
        .first()
        .is_none_or(|s| matches!(s.as_str(), "help" | "--help" | "-h"))
    {
        return Ok(json!({"help":help()}));
    }
    let action = args[0].clone();
    let mut input = json!({});
    let mut request_id = super::new_id();
    let mut args = args[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => {
                input = serde_json::from_str(args.next().ok_or("--json needs JSON")?)
                    .map_err(|e| e.to_string())?
            }
            "--input" => {
                let path = args.next().ok_or("--input needs a path")?;
                input = if path == "-" {
                    read_input(std::io::stdin())?
                } else {
                    read_input(std::fs::File::open(path).map_err(|e| e.to_string())?)?
                };
            }
            "--request-id" => request_id = args.next().ok_or("--request-id needs an ID")?.clone(),
            _ => return Err(format!("Unknown app argument: {arg}")),
        }
    }
    let environment = OPERATOR_ENV
        .into_iter()
        .filter_map(|key| std::env::var(key).ok().map(|value| (key.to_owned(), value)))
        .collect();
    dispatch(&environment, action, input, request_id)
}

/// CLI and native tools share the exact same authenticated, turn-scoped path.
fn dispatch(
    environment: &HashMap<String, String>,
    action: String,
    input: Value,
    request_id: String,
) -> Result<Value, String> {
    let [address, credential, owner] = OPERATOR_ENV;
    let endpoint: SocketAddr = environment
        .get(address)
        .ok_or("App access is unavailable outside a Bot's provider process")?
        .parse()
        .map_err(|_| "Invalid app endpoint")?;
    if !endpoint.ip().is_loopback() {
        return Err("App access requires a local endpoint".into());
    }
    let token = environment
        .get(credential)
        .ok_or("App capability missing")?
        .clone();
    let session = environment
        .get(owner)
        .ok_or("App session missing")?
        .parse()
        .map_err(|_| "Invalid app session")?;
    let wire = Wire {
        session,
        token,
        request_id,
        action,
        input,
    };
    let mut stream =
        TcpStream::connect_timeout(&endpoint, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(65)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream.take(4_194_305))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > 4_194_304 || line.is_empty() {
        return Err("App response unavailable".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

pub(crate) mod tools;

fn read_input(input: impl Read) -> Result<Value, String> {
    let mut bytes = Vec::new();
    input
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 1_048_576 {
        return Err("Input too large".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod capability_tests {
    use super::*;

    #[test]
    fn bot_reference_and_offline_help_share_valid_actions() {
        let result = client(&["help".into()]).unwrap();
        let help = result["help"].as_str().unwrap();
        let bot = command_reference();
        let mut seen = std::collections::HashSet::new();
        for line in ACTIONS.lines() {
            let (action, _) = line.split_once(' ').unwrap();
            assert!(seen.insert(action), "{action} is duplicated");
            let schema = super::super::api::validate(action, &json!({}));
            assert!(
                schema
                    .as_ref()
                    .err()
                    .is_none_or(|error| !error.starts_with("Unknown app action")),
                "{action}: {schema:?}"
            );
            assert!(help.lines().any(|candidate| candidate == line), "{action}");
            assert!(bot.lines().any(|candidate| candidate == line), "{action}");
        }
    }

    #[test]
    fn native_tools_cover_each_documented_action_exactly_once() {
        let manual: std::collections::BTreeSet<_> = ACTIONS
            .lines()
            .map(|line| line.split_once(' ').unwrap().0.to_owned())
            .collect();
        let mut exposed = std::collections::BTreeSet::new();
        for definition in tools::definitions() {
            let name = definition["name"].as_str().unwrap();
            let read_only = definition["annotations"]["readOnlyHint"].as_bool().unwrap();
            if matches!(name, "app_read" | "app_action") {
                assert_eq!(read_only, name == "app_read");
                assert_eq!(
                    definition["inputSchema"]["required"],
                    json!(["action", "input"])
                );
                assert_eq!(
                    definition["inputSchema"]["properties"]["input"]["type"],
                    "object"
                );
                for action in definition["inputSchema"]["properties"]["action"]["enum"]
                    .as_array()
                    .unwrap()
                {
                    let action = action.as_str().unwrap();
                    assert_eq!(
                        read_only,
                        super::super::api::is_read_only(action),
                        "{action}"
                    );
                    assert!(exposed.insert(action.to_owned()), "{action}");
                }
            } else {
                let action = name.replace('_', ".");
                assert_eq!(
                    read_only,
                    super::super::api::is_read_only(&action),
                    "{action}"
                );
                assert!(exposed.insert(action), "{name}");
            }
        }
        assert_eq!(exposed, manual);
    }

    fn send(
        server: &Server,
        session: i64,
        credential: String,
    ) -> std::thread::JoinHandle<Option<Value>> {
        send_after(server, session, credential, Duration::ZERO)
    }
    fn send_after(
        server: &Server,
        session: i64,
        credential: String,
        delay: Duration,
    ) -> std::thread::JoinHandle<Option<Value>> {
        let endpoint = server.endpoint.clone();
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(endpoint).unwrap();
            std::thread::sleep(delay);
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let wire = Wire {
                session,
                token: credential,
                request_id: "read-1".into(),
                action: "models.list".into(),
                input: json!({}),
            };
            writeln!(stream, "{}", serde_json::to_string(&wire).unwrap()).unwrap();
            let mut result = String::new();
            let _ = BufReader::new(stream).read_line(&mut result);
            serde_json::from_str(&result).ok()
        })
    }
    fn dispatched(rx: &async_channel::Receiver<Call>) -> Call {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(call) = rx.try_recv() {
                break call;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "authenticated request was not dispatched"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn capability_is_bound_to_its_session_and_only_authenticated_calls_reach_the_app() {
        let (server, rx) = Server::start().unwrap();
        let credential = server.environment(7)["VORKSPACE_APP_TOKEN"].clone();
        assert_ne!(credential, server.environment(8)["VORKSPACE_APP_TOKEN"]);
        assert!(send(&server, 8, credential.clone())
            .join()
            .unwrap()
            .is_none());
        assert!(rx.try_recv().is_err());
        let request = send(&server, 7, credential);
        let call = dispatched(&rx);
        assert_eq!(call.session, 7);
        call.reply.send(Ok(json!({"models":[]}))).unwrap();
        assert_eq!(request.join().unwrap().unwrap()["ok"], true);
    }
    #[test]
    fn a_client_that_writes_after_it_is_accepted_is_still_served() {
        let (server, rx) = Server::start().unwrap();
        let credential = server.environment(7)["VORKSPACE_APP_TOKEN"].clone();
        // Leave the accepted connection idle before writing its request.
        let request = send_after(&server, 7, credential, Duration::from_millis(100));
        let call = dispatched(&rx);
        call.reply.send(Ok(json!({"models":[]}))).unwrap();
        assert_eq!(request.join().unwrap().unwrap()["ok"], true);
    }
}
