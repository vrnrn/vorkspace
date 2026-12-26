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

const TESTS: &str = "bots::tests::delegation_tests::";
const DELEGATES: &str = "a_bot_delegates_and_receives_each_result_once";
const ASKS: &str = "a_bot_hears_back_from_the_bot_it_asked";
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
        if "<bot_peer_message>" in text and '"answer":true' in text:
            say("HEARD " + text.split("</bot_peer_message>")[1].strip())
        elif "please ask" in text:
            reply = call("ask", "bots.send", {"to": "Beta", "message": "please delegate"})
            assert reply["ok"], reply
            say("ASKED")
        elif "Vorkspace sends this, not the user" in text:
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
fn role(root: &Path, test: &str, role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([&format!("{TESTS}{test}"), "--exact", "--nocapture"])
        .env(ROLE, role)
        .env(DIRECTORY, root)
        .env("HOME", root.join("home"))
        .env("VORKSPACE_CODEX_BINARY", root.join("provider"));
    command
}

fn start_runner(root: &Path, test: &str) -> Runner {
    let (parent, child) = UnixStream::pair().unwrap();
    let log = fs::File::create(root.join("runner.log")).unwrap();
    let process = role(root, test, "runner")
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

/// Runs `app` in a process of its own, so no provider or home of the user's
/// can take part.
fn run(test: &str, app: fn(&Path)) {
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
    assert!(role(&root, test, "app").status().unwrap().success());
}

#[test]
fn a_bot_delegates_and_receives_each_result_once() {
    run(DELEGATES, delegates);
}

#[test]
fn a_bot_hears_back_from_the_bot_it_asked() {
    run(ASKS, asks);
}

fn delegates(root: &Path) {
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
    let _runner = start_runner(root, DELEGATES);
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

fn asks(root: &Path) {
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
    let _runner = start_runner(root, ASKS);
    cx.run_until_parked();
    let manager = window
        .update(&mut cx, |shell, _, _| shell.bot_manager())
        .unwrap();
    let [beta, alpha] = ["Beta", "Alpha"].map(|name| {
        window
            .update(&mut cx, |_, window, cx| {
                manager.update(cx, |m, cx| {
                    m.create_named(vec![project.clone()], window, cx)
                });
            })
            .unwrap();
        cx.run_until_parked();
        let id = manager.update(&mut cx, |m, cx| {
            let id = m.active.clone().unwrap();
            let bot = id.clone();
            m.shared_roster.update(cx, |shared, cx| {
                shared.update_roster(
                    move |roster| roster.get_mut(&bot).unwrap().name = name.into(),
                    cx,
                )
            });
            id
        });
        cx.run_until_parked();
        id
    });
    manager.update(&mut cx, |m, cx| {
        m.chats[&alpha].clone().update(cx, |chat, cx| {
            chat.send_card_choice("please ask", cx);
            assert!(chat.turn_in_flight(), "the asking Bot's turn starts");
        });
    });

    let started = Instant::now();
    let mut clock = started;
    let heard = loop {
        let now = Instant::now();
        cx.advance_clock(now - clock);
        cx.run_until_parked();
        clock = now;
        let (heard, settled) = manager.read_with(&cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let roster = shared.committed().unwrap();
            let chat = |id: &String| m.chats[id].read(cx);
            (
                prose(chat(&alpha).bot_rows(cx)),
                roster.bots.iter().all(|bot| bot.asks.is_empty())
                    && chat(&alpha).bot_settled()
                    && chat(&beta).bot_settled(),
            )
        });
        if settled && heard.contains("REPORT") {
            break heard;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the answer did not come back: {heard}\n{}",
            fs::read_to_string(root.join("runner.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(8));
    };
    // One answer when the work starts and one when it is done, never a reply
    // to a reply.
    assert_eq!(heard.matches("HEARD").count(), 2, "{heard}");
    assert!(heard.contains("HEARD DELEGATED"), "{heard}");
    // Results that arrive apart are reported in separate turns. The last answer
    // still covers them all.
    let last = heard.rsplit("HEARD").next().unwrap();
    for answer in ["answer-one", "answer-two"] {
        assert_eq!(last.matches(answer).count(), 1, "{heard}");
    }
}
