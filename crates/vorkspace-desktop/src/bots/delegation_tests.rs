//! Delegation from end to end, with the production runner, socket, app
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
const SEPARATE: &str = "two_bots_only_hear_about_the_work_each_requested";
const REVERSE: &str = "a_later_request_can_finish_first";
const BATCH: &str = "independent_results_ready_together_get_separate_turns";
const BUSY: &str = "a_busy_asker_receives_the_acknowledgement_before_the_report";
const DIRECT: &str = "user_tasks_and_peer_tasks_are_summarized_separately";
const CONTINUE: &str = "continued_work_and_another_request_from_the_same_bot_stay_separate";
const REOPEN: &str = "reopening_delivers_only_the_missing_peer_reply";
const ROLE: &str = "VORKSPACE_DELEGATION_ROLE";
const DIRECTORY: &str = "VORKSPACE_DELEGATION_DIR";

/// Bots echo replies and report only the task answers in the current prompt.
const PROVIDER: &str = r#"#!/usr/bin/env python3
import json, os, re, socket, sys, time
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
def wait_for(name):
    gate = os.path.join(os.environ["HOME"], "release-" + name)
    deadline = time.monotonic() + 25
    while not os.path.exists(gate):
        assert time.monotonic() < deadline, f"No release for {name}"
        time.sleep(0.01)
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
        elif "ask for check " in text:
            name = text.split("ask for check ")[-1].split()[0]
            reply = call(f"ask-{name}", "bots.send", {"to": "Beta", "message": f"start check {name}"})
            assert reply["ok"], reply
            if "stay busy" in text:
                wait_for("asker")
            say("ASKED " + name)
        elif "hold for both results" in text:
            wait_for("beta")
            say("READY")
        elif "start check " in text:
            name = text.split("start check ")[-1].split()[0]
            reply = call(f"check-{name}", "tasks.start", {"title": f"Check {name}", "instructions": f"work-{name}"})
            assert reply["ok"], reply
            say("DELEGATED " + name)
        elif "please ask" in text:
            reply = call("ask", "bots.send", {"to": "Beta", "message": "please delegate"})
            assert reply["ok"], reply
            say("ASKED")
        elif "Vorkspace sends this, not the user" in text:
            plan(("Check", "completed"), ("Report", "completed"))
            if "answer-again" in text:
                session = int(re.search(r'Task (\d+) "Check again"', text)[1])
                reply = call("continue-again", "tasks.send", {"id": session, "message": "work-followup"})
                assert reply["ok"], reply
            say("REPORT " + " ".join(sorted(w for w in text.split() if w.startswith("answer-"))))
        elif "please delegate" in text:
            plan(("Check", "inProgress"), ("Report", "pending"))
            for name in ("one", "two"):
                reply = call(f"start-{name}", "tasks.start", {"title": f"Check {name}", "instructions": f"work-{name}"})
                assert reply["ok"], reply
            say("DELEGATED")
        else:
            name = text.split("work-")[-1].split()[0]
            wait_for(name)
            say("**Check passed**\nanswer-" + name)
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
    let (mut app, [bot]) = fixture(root, DELEGATES, ["Beta"]);
    app.send(&bot, "please delegate");
    app.wait_for(&bot, "DELEGATED");
    app.release("one");
    app.release("two");
    app.wait("both task results", |m, cx| {
        let roster = m.shared_roster.read(cx).committed().unwrap();
        let owner = roster.get(&bot).unwrap();
        let chat = m.chats[&bot].read(cx);
        owner.tasks.len() == 2
            && owner
                .tasks
                .iter()
                .all(|task| task.result.as_ref().is_some_and(|result| result.delivered))
            && chat.bot_settled()
            && prose(chat.bot_rows(cx)).contains("REPORT")
    });
    app.manager.read_with(&app.cx, |m, cx| {
        let roster = m.shared_roster.read(cx).committed().unwrap();
        for task in &roster.get(&bot).unwrap().tasks {
            let result = task.result.as_ref().unwrap();
            assert_eq!(result.outcome, TaskOutcome::Done);
            assert!(result.summary.starts_with("Check passed\nanswer-"));
        }
        // However the finishes were batched, every answer arrived exactly once.
        let text = prose(m.chats[&bot].read(cx).bot_rows(cx));
        for answer in ["answer-one", "answer-two"] {
            assert_eq!(text.matches(answer).count(), 1, "{text}");
        }
    });
    let stored = app.stored(&bot);
    let cards: Vec<_> = stored
        .iter()
        .filter(|row| row.role == "bot-card" && row.text.contains("\"type\":\"task\""))
        .collect();
    assert_eq!(cards.len(), 2, "one card per task");
    let lists = vorkspace_core::tool::Todos::read(&stored);
    assert_eq!(lists.len(), 1, "later updates continue the same list");
    assert!(lists[0].finished() && lists[0].items.len() == 2);
}

struct Fixture<'a> {
    root: &'a Path,
    cx: vorkui::HeadlessAppContext,
    _runner: Runner,
    manager: Entity<Bots>,
}

fn fixture<'a, const N: usize>(
    root: &'a Path,
    test: &str,
    names: [&'static str; N],
) -> (Fixture<'a>, [String; N]) {
    let database = root.join("data/vorkspace.db");
    let project = root.join("project").to_string_lossy().into_owned();
    let store: Database = Arc::new(Mutex::new(Store::open_vorkspace(&database).unwrap()));
    let endpoint = Endpoint::for_database(&database).unwrap();

    let runner = start_runner(root, test);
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
    cx.run_until_parked();
    let manager = window
        .update(&mut cx, |shell, _, _| shell.bot_manager())
        .unwrap();
    let ids = names.map(|name| {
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
    (
        Fixture {
            root,
            cx,
            _runner: runner,
            manager,
        },
        ids,
    )
}

impl Fixture<'_> {
    fn send(&mut self, id: &str, message: &str) {
        self.manager.update(&mut self.cx, |m, cx| {
            m.chats[id].clone().update(cx, |chat, cx| {
                chat.send_card_choice(message, cx);
                assert!(chat.turn_in_flight(), "the Bot's turn starts");
            });
        });
    }

    fn release(&self, name: &str) {
        fs::write(self.root.join(format!("home/release-{name}")), "").unwrap();
    }

    fn wait(&mut self, expected: &str, ready: impl Fn(&Bots, &App) -> bool) {
        let started = Instant::now();
        let mut clock = started;
        loop {
            let now = Instant::now();
            self.cx.advance_clock(now - clock);
            self.cx.run_until_parked();
            clock = now;
            if self.manager.read_with(&self.cx, |m, cx| {
                !m.shared_roster.read(cx).has_pending_writes()
                    && m.delivering_results.is_empty()
                    && ready(m, cx)
            }) {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "expected {expected:?}, got {:?}\n{}",
                self.manager.read_with(&self.cx, |m, cx| (
                    m.error.clone(),
                    m.delivering_results.clone(),
                    m.shared_roster
                        .read(cx)
                        .committed()
                        .unwrap()
                        .bots
                        .iter()
                        .map(|bot| (bot.label(), bot.asks.clone()))
                        .collect::<Vec<_>>(),
                    m.chats
                        .iter()
                        .map(|(id, chat)| {
                            let chat = chat.read(cx);
                            (
                                id.clone(),
                                chat.turn_state(),
                                chat.can_receive_cards(cx),
                                chat.notification_was_cancelled(),
                                chat.external_outcome(cx),
                                prose(chat.bot_rows(cx)),
                            )
                        })
                        .collect::<Vec<_>>(),
                )),
                fs::read_to_string(self.root.join("runner.log")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    fn wait_for(&mut self, id: &str, expected: &str) {
        self.wait(expected, |m, cx| {
            let chat = m.chats[id].read(cx);
            chat.bot_settled() && prose(chat.bot_rows(cx)).contains(expected)
        });
    }

    fn wait_for_answers(&mut self) {
        self.wait("all replies delivered", |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            roster.bots.iter().all(|bot| bot.asks.is_empty())
                && m.chats.values().all(|chat| chat.read(cx).bot_settled())
        });
    }

    fn stored(&self, id: &str) -> Vec<Row> {
        self.manager.read_with(&self.cx, |m, cx| {
            let session = m.chats[id].read(cx).summary.id;
            locked(&m.store).unwrap().load(session).unwrap().rows
        })
    }

    fn check_answers(&mut self, beta: &str, requests: &[(&str, &str)]) {
        self.wait_for_answers();
        let rows = self.stored(beta);
        let results: Vec<_> = rows
            .iter()
            .filter(|row| row.is_prompt() && bot::tasks::is_result(&row.text))
            .collect();
        assert_eq!(
            results.len(),
            requests.len(),
            "one turn per request: {results:?}"
        );
        for &(id, name) in requests {
            let rows = self.stored(id);
            let replies: Vec<_> = rows
                .iter()
                .filter(|row| row.role == "bot-system")
                .map(|row| {
                    let (origin, body) = bot::peers::presentation(&row.text).unwrap();
                    assert!(origin.answer);
                    assert_eq!(origin.id, beta);
                    assert!(origin.request.is_none());
                    assert!(origin.reply_to.is_some());
                    body
                })
                .collect();
            assert_eq!(
                replies,
                [format!("DELEGATED {name}"), format!("REPORT answer-{name}")]
            );
            assert_eq!(
                prose(&rows),
                format!("ASKED {name}\n\nHEARD DELEGATED {name}\n\nHEARD REPORT answer-{name}")
            );

            let report = results
                .iter()
                .find(|row| row.text.contains(&format!("answer-{name}")))
                .unwrap_or_else(|| panic!("missing {name} in {results:?}"));
            for &(_, other) in requests {
                if other != name {
                    assert!(!report.text.contains(other), "unrelated task in {report:?}");
                }
            }
        }
    }
}

fn asks(root: &Path) {
    let (mut app, [_beta, alpha]) = fixture(root, ASKS, ["Beta", "Alpha"]);
    app.send(&alpha, "please ask");
    app.wait_for(&alpha, "HEARD DELEGATED");
    app.release("one");
    app.release("two");
    app.wait_for(&alpha, "REPORT");
    app.wait_for_answers();
    let heard = prose(&app.stored(&alpha));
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

fn independent_requests(root: &Path, test: &str, order: Option<[&str; 2]>) {
    let (mut app, [beta, alpha, gamma]) = fixture(root, test, ["Beta", "Alpha", "Gamma"]);
    let requests = [(alpha.as_str(), "alpha"), (gamma.as_str(), "gamma")];
    // Beta acknowledges each request in its own turn before either task finishes.
    for (id, name) in requests {
        app.send(id, &format!("ask for check {name}"));
        app.wait_for(id, &format!("HEARD DELEGATED {name}"));
    }
    if let Some([first, second]) = order {
        app.release(first);
        app.wait_for(&beta, &format!("REPORT answer-{first}"));
        app.release(second);
    } else {
        // Both results must be pending at once. Don't race the batch timer.
        app.send(&beta, "hold for both results");
        app.release("alpha");
        app.release("gamma");
        app.wait("two undelivered results", |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            let owner = roster.get(&beta).unwrap();
            owner.tasks.len() == 2
                && owner
                    .tasks
                    .iter()
                    .all(|task| task.result.as_ref().is_some_and(|result| !result.delivered))
        });
        app.release("beta");
    }
    app.check_answers(&beta, &requests);
}

#[test]
fn two_bots_only_hear_about_the_work_each_requested() {
    run(SEPARATE, |root| {
        independent_requests(root, SEPARATE, Some(["alpha", "gamma"]))
    });
}

#[test]
fn a_later_request_can_finish_first() {
    run(REVERSE, |root| {
        independent_requests(root, REVERSE, Some(["gamma", "alpha"]))
    });
}

#[test]
fn independent_results_ready_together_get_separate_turns() {
    run(BATCH, |root| independent_requests(root, BATCH, None));
}

#[test]
fn a_busy_asker_receives_the_acknowledgement_before_the_report() {
    run(BUSY, |root| {
        let (mut app, [beta, alpha]) = fixture(root, BUSY, ["Beta", "Alpha"]);
        app.send(&alpha, "ask for check alpha and stay busy");
        app.wait_for(&beta, "DELEGATED alpha");
        app.release("alpha");
        app.wait_for(&beta, "REPORT answer-alpha");
        assert!(
            app.manager
                .read_with(&app.cx, |m, cx| m.chats[&alpha].read(cx).turn_in_flight())
        );
        app.release("asker");
        app.check_answers(&beta, &[(&alpha, "alpha")]);
    });
}

#[test]
fn user_tasks_and_peer_tasks_are_summarized_separately() {
    run(DIRECT, |root| {
        let (mut app, [beta, alpha]) = fixture(root, DIRECT, ["Beta", "Alpha"]);
        app.send(&alpha, "ask for check alpha");
        app.wait_for(&alpha, "HEARD DELEGATED alpha");
        app.send(&beta, "start check private");
        app.wait_for(&beta, "DELEGATED private");
        app.release("private");
        app.wait_for(&beta, "REPORT answer-private");
        app.release("alpha");
        app.wait_for_answers();
        let heard = prose(&app.stored(&alpha));
        assert_eq!(
            heard,
            "ASKED alpha\n\nHEARD DELEGATED alpha\n\nHEARD REPORT answer-alpha"
        );
        let rows = app.stored(&beta);
        let prompts: Vec<_> = rows
            .iter()
            .filter(|row| row.role == "bot-system" && bot::tasks::is_result(&row.text))
            .collect();
        assert_eq!(prompts.len(), 2);
        assert!(bot::tasks::report(&prompts[0].text).is_none());
        assert!(!prompts[0].text.contains("alpha"));
        assert!(bot::tasks::report(&prompts[1].text).is_some());
        assert!(!prompts[1].text.contains("private"));
    });
}

#[test]
fn continued_work_and_another_request_from_the_same_bot_stay_separate() {
    run(CONTINUE, |root| {
        let (mut app, [beta, alpha]) = fixture(root, CONTINUE, ["Beta", "Alpha"]);
        for name in ["again", "second"] {
            app.send(&alpha, &format!("ask for check {name}"));
            app.wait_for(&alpha, &format!("HEARD DELEGATED {name}"));
        }
        app.release("again");
        app.wait_for(&beta, "REPORT answer-again");
        app.release("second");
        app.wait_for(&alpha, "HEARD REPORT answer-second");
        assert!(!prose(&app.stored(&alpha)).contains("answer-again"));
        app.release("followup");
        app.wait_for_answers();
        let heard = prose(&app.stored(&alpha));
        assert_eq!(heard.matches("HEARD").count(), 4, "{heard}");
        assert!(
            heard.ends_with("HEARD REPORT answer-again\n\nREPORT answer-followup"),
            "{heard}"
        );
    });
}

#[test]
fn reopening_delivers_only_the_missing_peer_reply() {
    run(REOPEN, |root| {
        let (mut app, [beta, alpha]) = fixture(root, REOPEN, ["Beta", "Alpha"]);
        app.send(&alpha, "ask for check alpha");
        app.wait_for(&alpha, "HEARD DELEGATED alpha");
        // Keep the requester unavailable while the final report is saved.
        app.manager.update(&mut app.cx, |m, cx| {
            m.chats[&alpha].update(cx, |chat, _| chat.set_running_for_test(true));
        });
        app.release("alpha");
        app.wait_for(&beta, "REPORT answer-alpha");
        // Recreate a crash after the first reply and the task report were
        // accepted, before their roster writes. Both submissions still exist.
        let batch = app
            .stored(&beta)
            .iter()
            .find_map(|row| bot::tasks::report(&row.text).map(|(_, id)| id.to_owned()))
            .unwrap();
        app.manager.update(&mut app.cx, |m, cx| {
            let id = beta.clone();
            m.shared_roster.update(cx, |shared, cx| {
                shared.update_roster(
                    move |roster| {
                        let owner = roster.get_mut(&id).unwrap();
                        let result = owner.tasks[0].result.as_mut().unwrap();
                        result.delivered = false;
                        result.batch = Some(batch);
                        let ask = &mut owner.asks[0];
                        assert_eq!(ask.answer.take().as_deref(), Some("REPORT answer-alpha"));
                        ask.acknowledgement = Some("DELEGATED alpha".into());
                        ask.last_report = None;
                        ask.state = bot::AskState::Delegated;
                    },
                    cx,
                )
            })
        });
        app.cx.run_until_parked();
        drop(app);
        let (mut app, []) = fixture(root, REOPEN, []);
        app.manager.update(&mut app.cx, |m, cx| {
            m.ensure_chat(&alpha, cx);
            m.ensure_chat(&beta, cx);
        });
        app.cx.run_until_parked();
        app.check_answers(&beta, &[(&alpha, "alpha")]);
    });
}
