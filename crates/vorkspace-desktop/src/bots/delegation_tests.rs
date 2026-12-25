//! One delegation from end to end, with the production runner, socket, app
//! bridge and storage. Only the provider CLI is a local stand-in.
use super::*;
use std::{
    fs,
    os::{fd::OwnedFd, unix::fs::PermissionsExt, unix::net::UnixStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use vorkspace_core::{bot::TaskOutcome, transcript::Row};
use vorkspace_runtime::runtime::runner::{Endpoint, serve_database};

const TEST: &str = "bots::tests::delegation_tests::a_bot_delegates_and_receives_each_result_once";
const ROLE: &str = "VORKSPACE_DELEGATION_ROLE";
const DIRECTORY: &str = "VORKSPACE_DELEGATION_DIR";

/// The Bot starts two tasks. Each task answers. The Bot then repeats what it got.
const PROVIDER: &str = r#"#!/usr/bin/env python3
import json, os, socket, sys, time
def send(value):
    sys.stdout.write(json.dumps(value) + "\n")
    sys.stdout.flush()
def note(method, **params):
    send({"method": method, "params": params})
def call(request, action, input):
    host, port = os.environ["VORKSPACE_APP_ENDPOINT"].rsplit(":", 1)
    with socket.create_connection((host, int(port))) as app:
        wire = {"session": int(os.environ["VORKSPACE_APP_SESSION"]), "token": os.environ["VORKSPACE_APP_TOKEN"],
                "request_id": request, "action": action, "input": input}
        app.sendall((json.dumps(wire) + "\n").encode())
        return json.loads(app.makefile().readline())
def say(text):
    note("item/agentMessage/delta", itemId="text", delta=text)
def plan(*steps):
    note("turn/plan/updated", turnId="turn", plan=[{"step": s, "status": t} for s, t in steps])
for line in sys.stdin:
    request = json.loads(line)
    method, params = request.get("method"), request.get("params", {})
    if method == "initialize":
        send({"id": request["id"], "result": {}})
    elif method in ("thread/start", "thread/resume"):
        thread = params.get("threadId") or f"thread-{os.getpid()}"
        send({"id": request["id"], "result": {"thread": {"id": thread}}})
    elif method == "turn/start":
        send({"id": request["id"], "result": {"turn": {"id": "turn"}}})
        text = "\n".join(item.get("text", "") for item in params["input"])
        if "Vorkspace sends this, not the user" in text:
            plan(("Check", "completed"), ("Report", "completed"))
            say("REPORT " + " ".join(sorted(w for w in text.split() if w.startswith("answer-"))))
        elif "please delegate" in text:
            plan(("Check", "inProgress"), ("Report", "pending"))
            for name in ("one", "two"):
                reply = call(f"start-{name}", "tasks.start", {"title": f"Check {name}", "instructions": f"work-{name}"})
                assert reply["ok"], reply
            say("DELEGATED")
        else:
            time.sleep(0.2)
            say("**Check passed**\nanswer-" + text.split("work-")[-1].split()[0])
        note("turn/completed", turn={"id": "turn", "status": "completed"})
        break
"#;

struct Runner(std::process::Child);
impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every process that could start a provider sees only the stand-in.
fn role(root: &Path, role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([TEST, "--exact", "--nocapture"])
        .env(ROLE, role)
        .env(DIRECTORY, root)
        .env("HOME", root.join("home"))
        .env("VORKSPACE_CODEX_BINARY", root.join("provider"));
    command
}

fn start_runner(root: &Path) -> Runner {
    let (parent, child) = UnixStream::pair().unwrap();
    let log = fs::File::create(root.join("runner.log")).unwrap();
    let process = role(root, "runner")
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .unwrap();
    let runner = Runner(process);
    parent
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    std::io::Read::read_exact(&mut &parent, &mut [0; 4]).expect("runner started");
    runner
}

fn prose(rows: &[Row]) -> String {
    vorkspace_core::response::prose(rows)
}

#[test]
fn a_bot_delegates_and_receives_each_result_once() {
    if let Some(name) = std::env::var_os(ROLE) {
        let root = PathBuf::from(std::env::var_os(DIRECTORY).unwrap());
        if name == "runner" {
            serve_database(&root.join("data/vorkspace.db")).unwrap();
        } else {
            app(&root);
        }
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    for name in ["home", "project", "data"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    let provider = root.join("provider");
    fs::write(&provider, PROVIDER).unwrap();
    fs::set_permissions(&provider, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(role(&root, "app").status().unwrap().success());
}

fn app(root: &Path) {
    let database = root.join("data/vorkspace.db");
    let project = root.join("project").to_string_lossy().into_owned();
    let store: Database = Arc::new(Mutex::new(Store::open_vorkspace(&database).unwrap()));
    let endpoint = Endpoint::for_database(&database).unwrap();

    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    cx.update(|cx| {
        crate::conversation::turn_driver::install(Ok(endpoint.clone()), Vec::new(), cx);
    });
    let window = cx
        .open_window(vorkui::size(px(1440.), px(900.)), |_, cx| {
            cx.new_entity(|cx| Shell::new(store.clone(), Vec::new(), project.clone(), None, cx))
        })
        .unwrap();
    let _runner = start_runner(root);
    cx.run_until_parked();
    let manager = window
        .update(&mut cx, |shell, window, cx| {
            let manager = shell.bot_manager();
            manager.update(cx, |m, cx| m.create_named(vec![project], window, cx));
            manager
        })
        .unwrap();
    cx.run_until_parked();
    let bot = manager.update(&mut cx, |m, cx| {
        let chat = m.chat().unwrap();
        chat.update(cx, |chat, cx| {
            chat.send_card_choice("please delegate", cx);
            assert!(chat.turn_in_flight(), "the Bot's turn starts");
        });
        m.active.clone().unwrap()
    });

    let started = Instant::now();
    let mut clock = started;
    let (tasks, rows, session) = loop {
        let now = Instant::now();
        cx.advance_clock(now - clock);
        cx.run_until_parked();
        clock = now;
        let state = manager.update(&mut cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let owner = shared.committed().unwrap().get(&bot).unwrap();
            let delivered = owner.tasks.len() == 2
                && owner
                    .tasks
                    .iter()
                    .all(|task| task.result.as_ref().is_some_and(|result| result.delivered));
            let chat = m.chats[&bot].read(cx);
            (delivered && chat.bot_settled()).then(|| {
                (
                    owner.tasks.clone(),
                    chat.bot_rows(cx).to_vec(),
                    chat.summary.id,
                )
            })
        });
        if let Some(state) = state
            && prose(&state.1).contains("REPORT")
        {
            break state;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the results did not come back: {:?}\n{}",
            manager.read_with(&cx, |m, cx| m.chats[&bot].read(cx).bot_rows(cx).to_vec()),
            fs::read_to_string(root.join("runner.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(8));
    };

    for task in &tasks {
        let result = task.result.as_ref().unwrap();
        assert_eq!(result.outcome, TaskOutcome::Done);
        assert!(result.summary.starts_with("Check passed\nanswer-"));
    }
    // However the finishes were batched, every answer arrived exactly once.
    let text = prose(&rows);
    for answer in ["answer-one", "answer-two"] {
        assert_eq!(text.matches(answer).count(), 1, "{text}");
    }
    let stored = locked(&store).unwrap().load(session).unwrap().rows;
    let cards: Vec<_> = stored
        .iter()
        .filter(|row| row.role == "bot-card" && row.text.contains("\"type\":\"task\""))
        .collect();
    assert_eq!(cards.len(), 2, "one card per task");
    let lists = vorkspace_core::tool::Todos::read(&stored);
    assert_eq!(lists.len(), 1, "later updates continue the same list");
    assert!(lists[0].finished() && lists[0].items.len() == 2);
}
