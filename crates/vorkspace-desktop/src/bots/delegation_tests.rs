//! Delegation from end to end, with the production runner, socket, app
//! bridge and storage. Only the provider CLI is a local stand-in.
use super::*;
use crate::conversation::turn_driver;
use std::{
    fs,
    os::{fd::OwnedFd, unix::fs::PermissionsExt, unix::net::UnixStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use vorkspace_core::{bot::TaskOutcome, transcript::Row};
use vorkspace_runtime::runtime::runner::{Endpoint, serve_database};

const WORK_FLOW: &str = "tickets_route_work_to_separate_sessions_and_log_both_reports";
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
const FAST_PEER: &str = "an_immediate_named_peer_report_is_durable_before_the_reply";
const MAIN_REPLY: &str = "a_confirmed_human_reply_refreshes_the_main_question_before_its_turn_ends";
const LIVE_MAIN: &str = "main_live_followups_share_one_assignment_and_cannot_steer_another_request";
#[path = "decision_tests.rs"]
mod decision_tests;
#[path = "report_tests.rs"]
mod report_tests;
#[path = "start_tests.rs"]
mod start_tests;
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
def start(request, title, instructions):
    ticket = call(request + "-ticket", "tasks.create", {"title": title})
    assert ticket["ok"], ticket
    return call(request, "sessions.start", {"ticket": ticket["result"]["id"], "title": title, "instructions": instructions})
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
def propose_and_wait_for_human(request, name, specialty):
    proposed = call(request, "bots.create", {"name": name, "specialty": specialty, "reason": "Ongoing release work"})
    assert proposed["ok"] and proposed["result"]["pending"] and "id" not in proposed["result"], proposed
    wait_for("hire-" + name)
    team = call("team-after-" + name, "bots.list", {})
    assert team["ok"] and team["result"]["team"]["budget"] == 5, team
    return next(bot["id"] for bot in team["result"]["bots"] if bot["name"] == name)
for line in sys.stdin:
    request = json.loads(line)
    method, params = request.get("method"), request.get("params", {})
    if method == "initialize":
        send({"id": request["id"], "result": {}})
    elif method in ("thread/start", "thread/resume"):
        thread = params.get("threadId") or f"thread-{os.getpid()}"
        held = os.path.join(os.environ["HOME"], "held-" + thread)
        if os.path.exists(os.path.join(os.environ["HOME"], "fail-start")):
            send({"id": request["id"], "error": {"code": -32000, "message": "not signed in\nTraceback: /private/peer-provider"}})
            break
        if method == "thread/resume" and os.path.exists(held) and not os.path.exists(os.path.join(os.environ["HOME"], "release-report")):
            send({"id": request["id"], "error": {"code": -32000, "message": f"thread {thread} already has an active writer"}})
            break
        send({"id": request["id"], "result": {"thread": {"id": thread}, "model": params.get("model") or "fixture-model"}})
    elif method == "turn/start":
        if os.path.exists(held) and os.path.exists(os.path.join(os.environ["HOME"], "release-lose-ack")):
            # The provider consumed the opener, then disappeared without
            # acknowledging it. The runner cannot infer the external effect.
            break
        send({"id": request["id"], "result": {"turn": {"id": "turn"}}})
        text = "\n".join(item.get("text", "") for item in params["input"])
        if "hold-report-thread" in text:
            with open(os.path.join(os.environ["HOME"], "held-" + thread), "x"):
                pass
            if "with-hire" in text:
                proposal = call("hire", "bots.create", {"name": "Cedar",
                    "specialty": "Release engineering", "reason": "We sign every weekly release."})
                assert proposal["ok"] and proposal["result"]["pending"], proposal
            if "peer-report" in text:
                reply = call("peer-report", "bots.send", {"to":"Beta", "message":"instant-peer-report"})
            else:
                ticket = call("test-recovery", "tasks.create", {"title":"Verify startup recovery"})
                assert ticket["ok"], ticket
                reply = call("launch", "sessions.start", {"ticket":ticket["result"]["id"],
                    "title":"Test startup", "instructions":"fixture-job-launch"})
            assert reply["ok"], reply
            say("REPORT-REQUESTED")
        elif "Please start T-1." in text:
            assert params["collaborationMode"]["mode"] == "default", params
            ticket = call("board-read", "tasks.read", {"id": "T-1"})
            assert ticket["ok"] and ticket["result"]["criteria"] == ["Replay once"], ticket
            assert not ticket["result"]["sessions"], ticket
            job = call("board-start", "sessions.start", {"ticket": "T-1",
                "title": "Check recovery", "instructions": "fixture-job-restore"})
            assert job["ok"], job
            say("RECOVERY-STARTED")
        elif "ticketed-build" in text:
            assert params["collaborationMode"]["mode"] == "default"
            def ok(key, action, payload):
                reply=call(key,action,payload)
                assert reply["ok"], reply
                return reply["result"]
            team=ok("list-people","bots.list",{})
            river=next(person["id"] for person in team["bots"] if person["name"]=="River")
            epic=ok("release","epics.create",{"title":"Restart recovery"})["id"]
            owner=ok("undo","tasks.create",{"title":"Recover pending changes","owner":river,"epic":epic,"criteria":["Replay once"]})["id"]
            mine=ok("tests","tasks.create",{"title":"Test startup","epic":epic})["id"]
            ok("my-session","sessions.start",{"ticket":mine,"title":"Crash test","instructions":"fixture-job-launch"})
            ok("delegate","bots.send",{"to":river,"message":"Could you handle recovery?","details":"recover-once","ticket":owner})
            say("BOTH-ASSIGNED")
        elif "recover-once" in text:
            assert "Your ticket is T-1" in text
            reply=call("read-ticket","tasks.read",{"id":"T-1"})
            assert reply["ok"] and reply["result"]["criteria"]==["Replay once"], reply
            for name in ("restore","replay"):
                result=call("ticket-"+name,"sessions.start",{"ticket":"T-1","title":name,"instructions":"fixture-job-"+name})
                assert result["ok"], result
            say("WORK-SESSIONS-READY")
        elif "fixture-job-" in text:
            assert "VORKSPACE_APP_ENDPOINT" not in os.environ
            name=text.split("fixture-job-")[-1].split()[0]
            if name in ("restore","replay"):
                assert '"id":"T-1"' in text and '"criteria":["Replay once"]' in text, text
            wait_for(name)
            say("verified-"+name)
        elif "are-you-free" in text:
            say("AVAILABLE-WHILE-QUEUED")
        elif "Vorkspace sends this, not the user" in text and "verified-" in text:
            ticket=re.search(r'Session [0-9]+ on (T-[0-9]+)',text)[1]
            result=call("read-finished-"+str(os.getpid()),"tasks.read",{"id":ticket})
            assert result["ok"],result
            active=[s for s in result["result"]["sessions"] if s["state"] in ("Queued","Running")]
            if not active:
                change={"id":ticket,"note":"Verified the restore path","status":"done"}
                finished=call("finish-"+ticket,"tasks.update",change)
                if not finished["ok"]:
                    # A teammate offers its work for review. It cannot accept it.
                    assert "in-review" in finished["error"],finished
                    finished=call("review-"+ticket,"tasks.update",{**change,"status":"in-review"})
                assert finished["ok"],finished
                say("OWNER-VERIFIED-"+ticket)
            else:
                say("MORE-PENDING")
        elif "<bot_peer_message>" in text and '"answer":true' in text:
            say("HEARD " + text.split("</bot_peer_message>")[1].strip())
        elif "delegate-sampling" in text:
            team = call("sampling-team", "bots.list", {})["result"]["bots"]
            river = next(person["id"] for person in team if person["name"] == "River")
            for key in ("frames", "audio"):
                created = call("ticket-" + key, "tasks.create", {"title": key, "owner": river})
                assert created["ok"], created
            reply = call("assign-sampling", "bots.send", {"to": river, "ticket": "T-1", "message": "start-sampling"})
            assert reply["ok"], reply
            say("ASSIGNED-SAMPLING")
        elif "direct-sampling" in text:
            reply = start("sample-job", "Frame picker", "export-duration-fixture")
            assert reply["ok"], reply
            say("SAMPLING-STARTED")
        elif "start-sampling" in text:
            reply = call("sample-job", "sessions.start", {"ticket": "T-1", "title": "Frame picker",
                "instructions": "export-duration-fixture"})
            assert reply["ok"], reply
            say("SAMPLING-STARTED")
        elif "export-duration-fixture" in text:
            steer = json.loads(sys.stdin.readline())
            assert steer["method"] == "turn/steer", steer
            incoming = "\n".join(item.get("text", "") for item in steer["params"]["input"])
            assert "Ten frames in total" in incoming and '"id":"T-1"' in incoming, incoming
            send({"id": steer["id"], "result": {"turnId": "turn"}})
            wait_for("sample-export")
            say("answer-ten-frames")
        elif "clarify-sampling-" in text:
            ticket = text.split("clarify-sampling-")[-1].strip()
            reply = call("clarify-" + ticket, "bots.send", {"to": "River", "ticket": ticket, "message": "pass-sampling-" + ticket})
            assert reply["ok"], reply
            say("SENT-" + ticket)
        elif "pass-sampling-" in text:
            ticket = text.split("pass-sampling-")[-1].split()[0]
            board = call("read-" + ticket, "tasks.read", {"id": "T-1"})
            session = board["result"]["sessions"][0]["id"]
            reply = call("steer-" + ticket, "sessions.send", {"id": session, "message": "Ten frames in total"})
            say("ACCEPTED-" + ticket if reply["ok"] else "REFUSED-" + ticket + " " + reply["error"])
        elif "chief-live-start" in text:
            worker = propose_and_wait_for_human("live-create", "Live", "Implementation")
            assigned = call("live-start", "bots.send", {"to": worker, "message": "live-followup-worker"})
            assert assigned["ok"], assigned
            assignment = assigned["result"]["request"]
            for index in range(1, 4):
                refined = call("live-refine-" + str(index), "bots.send", {"to": worker, "message": "live-change-" + str(index)})
                assert refined["ok"] and refined["result"]["request"] == assignment, refined
            say("LIVE-FOLLOWUPS-ACCEPTED")
        elif "chief-live-unrelated" in text:
            unrelated = call("live-unrelated", "bots.send", {"to": "Live", "message": "unrelated-takeover"})
            assert not unrelated["ok"], unrelated
            say("UNRELATED-REFUSED")
        elif "live-followup-worker" in text:
            initial = json.loads(text.split("<bot_peer_message>\nFrom: ", 1)[1].split("\n", 1)[0])
            for index in range(1, 4):
                steer = json.loads(sys.stdin.readline())
                assert steer["method"] == "turn/steer", steer
                incoming = "\n".join(item.get("text", "") for item in steer["params"]["input"])
                refined = json.loads(incoming.split("<bot_peer_message>\nFrom: ", 1)[1].split("\n", 1)[0])
                assert refined["id"] == initial["id"] and refined["request"] == initial["request"], refined
                assert refined["request_origin"] == initial["request_origin"], refined
                assert incoming.endswith("live-change-" + str(index)), incoming
                send({"id": steer["id"], "result": {"turnId": "turn"}})
            wait_for("live-worker-finish")
            say("LIVE-REPORT")
        elif "Add the recovery review to my action items" in text:
            result = call("checklist", "home.add_item", {"title":"Recovery review", "date":"2028-04-01", "time":"13:30"})
            assert result["ok"] and result["result"] == {"added": True}, result
            say("ADDED-ITEM")
        elif "Review the release checklist" in text:
            assert "Don't send this" not in text and "private draft" not in text
            assert "Due 2028-04-01 13:30" in text
            say("RELEASE-REVIEWED")
        elif "check-signing-channel" in text:
            job = call("signing-task", "tasks.create", {"title": "Publish signed builds"})
            assert job["ok"] and job["result"]["id"] == "T-1", job
            proposal = call("signing-hire", "bots.create", {
                "name": "Cedar", "specialty": "Release engineering",
                "reason": "We sign every weekly release.",
                "evidence": "The last three builds were delayed by signing checks."})
            assert proposal["ok"] and proposal["result"]["pending"] and "id" not in proposal["result"], proposal
            roster = call("team-before-hire", "bots.list", {})
            assert roster["ok"] and roster["result"]["team"]["pending"] == ["Cedar"], roster
            assert not any(bot["name"] == "Cedar" for bot in roster["result"]["bots"]), roster
            blocked = call("assign-before-hire", "bots.send", {"to":"Cedar","message":"Check the release notes."})
            assert not blocked["ok"], blocked
            asked = call("signing-question", "user.ask", {
                "ticket": "T-1", "question": "Which channel should receive signed releases?"})
            assert asked["ok"] and asked["result"]["waiting"], asked
            say("SIGNING-DECISION-REQUESTED")
        elif "Use stable for signed builds." in text:
            job = call("signed-build", "tasks.read", {"id": "T-1"})
            assert job["ok"] and job["result"]["status"] == "in-progress", job
            team = call("release-team", "bots.list", {})
            assert team["ok"] and not team["result"]["team"]["pending"], team
            assert not any(bot["name"] == "Cedar" for bot in team["result"]["bots"]), team
            say("STABLE-CONFIRMED")
        elif "chief-refresh-start" in text:
            assert params["collaborationMode"]["mode"] == "default", params
            for name, specialty in (("Forge", "Implementation checks"), ("Audit", "Verification checks")):
                worker = propose_and_wait_for_human("refresh-create-" + name, name, specialty)
                assigned = call("refresh-assign-" + name, "bots.send", {"to": worker, "message": "refresh-worker-" + name})
                assert assigned["ok"], assigned
            asked = call("refresh-question", "user.ask", {"question": "Which label should the final build use?"})
            assert asked["ok"] and asked["result"]["waiting"], asked
            say("Which label should the final build use?")
        elif "chief-refresh-answer" in text:
            assert params["collaborationMode"]["mode"] == "default", params
            # Do not wait for the desktop's cached question refresh. The
            # confirmed input's durable state must authorize the next call.
            say("HUMAN-REPLY-ACTIVE")
            assigned = call("refresh-after-answer", "bots.send", {"to": "Forge", "message": "refresh-worker-after-answer"})
            assert assigned["ok"], assigned
            say("\nPOST-ANSWER-CALL-OK")
            wait_for("refresh-tools")
            wait_for("refresh-finish")
            say("\nREPLY-PROCESSED")
        elif "refresh-worker-after-answer" in text:
            say("AFTER-ANSWER-REPORT")
        elif "refresh-worker-" in text:
            name = text.split("refresh-worker-")[-1].split()[0]
            wait_for("refresh-workers")
            say("PAUSED-REPORT-" + name)
        elif "ask failing peer" in text:
            flag = os.path.join(os.environ["HOME"], "fail-start")
            open(flag, "w").close()
            reply = call("failing-peer", "bots.send", {"to": "Beta", "message": "instant-peer-report"})
            os.remove(flag)
            assert not reply["ok"] and "not signed in" in reply["error"], reply
            assert "/private/peer-provider" not in reply["error"], reply
            say("PEER-REFUSED")
        elif "refuse-steer" in text:
            steer = json.loads(sys.stdin.readline())
            assert steer["method"] == "turn/steer", steer
            send({"id": steer["id"], "error": {"code": -32000, "message": "no active turn to steer"}})
            say("answer-original")
        elif "steer refused session" in text:
            job = start("refused", "Check refused", "refuse-steer")
            assert job["ok"], job
            wait_for("steer")
            for attempt in range(200):
                reply = call(f"steer-{attempt}", "sessions.send", {"id": job["result"]["id"], "message": "also check this"})
                assert not reply["ok"], reply
                if "no active turn to steer" in reply["error"]:
                    break
                time.sleep(0.02)
            else:
                raise AssertionError(reply)
            say("STEER-REFUSED")
        elif "ask instant peer" in text:
            reply = call("instant-peer", "bots.send", {"to": "Beta", "message": "instant-peer-report"})
            assert reply["ok"], reply
            say("ASKED-INSTANT")
        elif "instant-peer-report" in text:
            say("IMMEDIATE-PEER-REPORT")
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
            reply = start(f"check-{name}", f"Check {name}", f"work-{name}")
            assert reply["ok"], reply
            say("DELEGATED " + name)
        elif "please ask" in text:
            reply = call("ask", "bots.send", {"to": "Beta", "message": "please delegate"})
            assert reply["ok"], reply
            say("ASKED")
        elif "Vorkspace sends this, not the user" in text:
            plan(("Check", "completed"), ("Report", "completed"))
            if "answer-again" in text:
                session = int(re.search(r'Session (\d+) on T-\d+ "Check again"', text)[1])
                reply = call("continue-again", "sessions.send", {"id": session, "message": "work-followup"})
                assert reply["ok"], reply
            say("REPORT " + " ".join(sorted(w for w in text.split() if w.startswith("answer-"))))
        elif "please delegate" in text:
            plan(("Check", "inProgress"), ("Report", "pending"))
            for name in ("one", "two"):
                reply = start(f"start-{name}", f"Check {name}", f"work-{name}")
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
    window: WindowHandle<Shell>,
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
    let saved = locked(&store).unwrap().ui_state().unwrap();
    let window = cx
        .open_window(vorkui::size(px(1440.), px(900.)), |_, cx| {
            cx.new_entity(|cx| Shell::new(store.clone(), Vec::new(), project.clone(), saved, cx))
        })
        .unwrap();
    cx.run_until_parked();
    let manager = window
        .update(&mut cx, |shell, _, _| shell.bot_manager())
        .unwrap();
    let ids = names.map(|name| {
        window
            .update(&mut cx, |_, window, cx| {
                manager.update(cx, |m, cx| m.create_named(window, cx));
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
            window,
        },
        ids,
    )
}

enum ReviewFrom {
    Home,
    Chat,
}

impl Fixture<'_> {
    fn select_chief(&mut self, id: &str) {
        self.window
            .update(&mut self.cx, |shell, window, cx| {
                window.set_ui_scale(0.8, cx);
                shell.workspace.main_bot = Some(id.into());
                let workspace = serde_json::to_string(&shell.workspace).unwrap();
                self.manager.update(cx, |m, cx| {
                    m.dismiss_settings(window, cx);
                    locked(&m.store).unwrap().save_ui_state(&workspace).unwrap();
                    m.set_main_bot(Some(id.into()), cx);
                });
                cx.notify();
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn assert_visible(&mut self, selector: &str, expected: bool) {
        let visual = vorkui::VisualTestContext::from_window(self.window.into(), &mut self.cx);
        assert_eq!(
            visual.debug_bounds(selector).is_some(),
            expected,
            "{selector}"
        );
    }

    fn assert_pending_badge(&mut self, count: usize) {
        // These flows exercise up to two independent decisions in one chat.
        self.assert_visible("rail-home", true);
        for n in 1..=2 {
            self.assert_visible(&format!("rail-home-pending-{n}"), count == n);
        }
    }

    fn open_attention(&mut self, session: i64) {
        self.home_click("rail-home");
        let row = format!("home-attention-{session}");
        self.assert_visible(&row, true);
        for selector in [
            "bot-hire-request",
            "hire-approve",
            "hire-decline",
            "bot-question-request",
            "bot-question-reply",
            "bot-report-request",
            "bot-report-retry",
        ] {
            self.assert_visible(selector, false);
        }
        self.home_click(&row);
        self.wait("the original conversation to open", |m, cx| {
            m.chat().is_some_and(|view| {
                let chat = view.read(cx);
                chat.summary.id == session && !chat.bot_history_loading()
            })
        });
    }

    fn approve_teammate(&mut self, name: &str, route: ReviewFrom) {
        self.wait("Chief's non-blocking hiring proposal", |m, cx| {
            m.shared_roster
                .read(cx)
                .team()
                .proposals
                .iter()
                .any(|p| p.candidate.name == name)
        });
        let (session, candidate) = self.manager.read_with(&self.cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let roster = shared.committed().unwrap();
            assert!(!roster.bots.iter().any(|bot| bot.name == name));
            assert!(shared.questions().is_empty());
            assert_eq!(shared.pending_decisions(), 1);
            let proposal = &shared.team().proposals[0];
            (proposal.source.session, proposal.candidate.id.clone())
        });
        self.assert_pending_badge(1);
        if matches!(route, ReviewFrom::Home) {
            self.open_attention(session);
        }
        self.assert_visible("bot-hire-request", true);
        self.manager.read_with(&self.cx, |m, cx| {
            assert_eq!(m.chat().unwrap().read(cx).summary.id, session);
            let db = locked(&m.store).unwrap();
            assert!(Roster::load(&db).unwrap().get(&candidate).is_none());
            assert_eq!(db.team().unwrap().proposals.len(), 1);
            assert_eq!(db.local_submissions(session).unwrap().len(), 1);
        });
        self.home_click("hire-approve");
        self.wait("human-approved teammate", |m, cx| {
            let shared = m.shared_roster.read(cx);
            shared.pending_decisions() == 0
                && shared
                    .committed()
                    .unwrap()
                    .get(&candidate)
                    .is_some_and(|b| b.name == name && b.session_id.is_none())
        });
        self.assert_visible("bot-hire-request", false);
        self.assert_pending_badge(0);
        self.release(&format!("hire-{name}"));
    }

    fn home_click(&mut self, selector: &str) {
        let visual = &mut vorkui::VisualTestContext::from_window(self.window.into(), &mut self.cx);
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        let point = visual.update(|w, _| w.logical_to_platform_bounds(bounds).center());
        visual.simulate_click(point, Default::default());
        self.cx.run_until_parked();
    }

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

    fn wait_for_correctable_task(&mut self, owner: &str) -> bot::BotTask {
        // A CLI can acknowledge its opener before the app has received that
        // event. Wait for the same conversation that will take the correction.
        let session = self.single_task(owner).session;
        self.wait("worker ready to accept a correction", |m, cx| {
            turn_driver::working_turn(&m.store, session, None, cx)
                .and_then(|token| turn_driver::running_view(&m.store, session, &token, cx))
                .is_some_and(|view| view.read(cx).work_steer_target(cx).is_ok())
        });
        self.single_task(owner)
    }

    fn single_task(&self, owner: &str) -> bot::BotTask {
        self.manager.read_with(&self.cx, |m, cx| {
            let bot = m
                .shared_roster
                .read(cx)
                .committed()
                .unwrap()
                .get(owner)
                .unwrap();
            assert_eq!(bot.tasks.len(), 1);
            bot.tasks[0].clone()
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
    app.manager.read_with(&app.cx, |manager, _| {
        let store = locked(&manager.store).unwrap();
        let history = store.bot_request_history(None, 50).unwrap();
        assert_eq!(history.requests.len(), 1);
        let request = &history.requests[0];
        assert_eq!(request.bot_id, alpha);
        assert_eq!(request.title, "please ask");
        let progress = request.progress.unwrap();
        assert_eq!(
            (
                progress.task_count,
                progress.finished_tasks,
                progress.delivered_tasks
            ),
            (2, 2, 2)
        );
        assert_eq!((progress.peer_count, progress.delivered_peers), (1, 1));
        assert_eq!(
            store
                .bot_request_prompt(&request.origin, 100)
                .unwrap()
                .unwrap()
                .text,
            "please ask"
        );
        let work = store.bot_request_work(&request.origin, None, 50).unwrap();
        assert_eq!(work.work.len(), 3);
        for record in &work.work {
            assert!(
                store.bot_work_result(record, 1000).unwrap().is_some(),
                "missing exact evidence for {record:?}"
            );
        }
    });
}

#[test]
fn an_immediate_named_peer_report_is_durable_before_the_reply() {
    run(FAST_PEER, |root| {
        let (mut app, [beta, alpha]) = fixture(root, FAST_PEER, ["Beta", "Alpha"]);
        app.send(&alpha, "ask instant peer");
        app.wait_for(&alpha, "HEARD IMMEDIATE-PEER-REPORT");
        app.wait_for_answers();
        let rows = app.stored(&alpha);
        assert_eq!(prose(&rows), "ASKED-INSTANT\n\nHEARD IMMEDIATE-PEER-REPORT");
        assert_eq!(
            rows.iter().filter(|row| row.role == "bot-system").count(),
            1
        );
        app.manager.read_with(&app.cx, |manager, _| {
            let store = locked(&manager.store).unwrap();
            let history = store.bot_request_history(None, 50).unwrap();
            assert_eq!(history.requests.len(), 1);
            let progress = history.requests[0].progress.unwrap();
            assert_eq!(
                (
                    progress.peer_count,
                    progress.answered_peers,
                    progress.delivered_peers
                ),
                (1, 1, 1)
            );
            let work = store
                .bot_request_work(&history.requests[0].origin, None, 50)
                .unwrap();
            assert_eq!(work.work.len(), 1);
            assert_eq!(work.work[0].bot_id, beta);
        });
    });
}

#[test]
fn a_confirmed_human_reply_refreshes_the_main_question_before_its_turn_ends() {
    run(MAIN_REPLY, |root| {
        let (mut app, [chief]) = fixture(root, MAIN_REPLY, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "chief-refresh-start");
        app.approve_teammate("Forge", ReviewFrom::Home);
        app.approve_teammate("Audit", ReviewFrom::Chat);
        app.wait_for(&chief, "Which label should the final build use?");
        app.assert_pending_badge(1);
        app.assert_visible("bot-question-request", true);
        let (chief_session, original, workers) = app.manager.read_with(&app.cx, |m, cx| {
            assert!(m.waiting_for_user(&chief, cx));
            let shared = m.shared_roster.read(cx);
            let roster = shared.committed().unwrap();
            let workers: Vec<_> = roster
                .bots
                .iter()
                .filter(|bot| bot.created_by.as_deref() == Some(chief.as_str()))
                .map(|bot| (bot.id.clone(), bot.name.clone()))
                .collect();
            assert_eq!(workers.len(), 2);
            assert!(workers.iter().any(|(_, name)| name == "Forge"));
            assert!(workers.iter().any(|(_, name)| name == "Audit"));
            let session = m.chats[&chief].read(cx).summary.id;
            let db = locked(&m.store).unwrap();
            let receipts = db.local_submissions(session).unwrap();
            assert_eq!(receipts.len(), 1);
            let original = receipts[0].user_turn_id.clone();
            assert_eq!(
                db.bot_question(session).unwrap().as_deref(),
                Some("Which label should the final build use?")
            );
            for (name, specialty) in [
                ("Forge", "Implementation checks"),
                ("Audit", "Verification checks"),
            ] {
                assert!(
                    db.app_command_known(session, &format!("refresh-create-{name}"))
                        .unwrap()
                );
                let admission = db
                    .admit_app_command(
                        session,
                        &format!("refresh-create-{name}"),
                        "bots.create",
                        &json!({"name":name,"specialty":specialty,"reason":"Ongoing release work"}),
                    )
                    .unwrap();
                assert!(matches!(
                    admission,
                    vorkspace_core::store::AppCommandAdmission::Completed(Ok(_))
                ));
            }
            assert!(db.app_command_known(session, "refresh-question").unwrap());
            assert!(matches!(
                db.admit_app_command(
                    session,
                    "refresh-question",
                    "user.ask",
                    &json!({"question":"Which label should the final build use?"})
                )
                .unwrap(),
                vorkspace_core::store::AppCommandAdmission::Completed(Ok(_))
            ));
            (session, original, workers)
        });
        app.release("refresh-workers");
        app.wait(
            "both named reports saved while the human question pauses return delivery",
            |m, cx| {
                let shared = m.shared_roster.read(cx);
                let roster = shared.committed().unwrap();
                m.waiting_for_user(&chief, cx)
                    && workers.iter().all(|(id, _)| {
                        roster
                            .get(id)
                            .unwrap()
                            .asks
                            .iter()
                            .any(|ask| ask.state == bot::AskState::Finished && ask.answer.is_some())
                    })
            },
        );
        app.manager.update(&mut app.cx, |m, cx| {
            // Repeat the ordinary callbacks while paused: neither report may
            // be consumed or start a new provider turn yet.
            m.deliver_peer_answers(&chief, cx);
            m.deliver_peer_answers(&chief, cx);
            let db = locked(&m.store).unwrap();
            assert_eq!(db.local_submissions(chief_session).unwrap().len(), 1);
            let origin = bot::RequestOrigin {
                session: chief_session,
                message_id: original.clone(),
            };
            let work = db.bot_request_work(&origin, None, 50).unwrap();
            assert_eq!(work.work.len(), 2);
            assert!(
                work.work.iter().all(
                    |record| record.delivery == vorkspace_core::store::BotWorkDelivery::Pending
                )
            );
        });
        app.send(&chief, "chief-refresh-answer: use the Cedar label");
        app.wait(
            "an immediate named assignment succeeds before the human reply turn is released",
            |m, cx| {
                let chat = m.chats[&chief].read(cx);
                chat.turn_in_flight() && prose(chat.bot_rows(cx)).contains("POST-ANSWER-CALL-OK")
            },
        );
        app.wait(
            "accepted reply clears both durable and cached questions before settlement",
            |m, cx| {
                let chat = m.chats[&chief].read(cx);
                chat.turn_in_flight()
                    && prose(chat.bot_rows(cx)).contains("HUMAN-REPLY-ACTIVE")
                    && !m.waiting_for_user(&chief, cx)
                    && locked(&m.store)
                        .unwrap()
                        .bot_question(chief_session)
                        .unwrap()
                        .is_none()
            },
        );
        app.manager.read_with(&app.cx, |m, cx| {
            assert!(m.chats[&chief].read(cx).turn_in_flight());
            let db = locked(&m.store).unwrap();
            let receipts = db.local_submissions(chief_session).unwrap();
            assert_eq!(
                receipts.len(),
                2,
                "paused reports stay queued while the human reply runs"
            );
            assert_eq!(receipts[1].phase, "accepted");
            assert!(receipts[1].user_turn.as_ref().unwrap()["internal"] != true);
        });
        app.assert_visible("bot-question-request", false);
        app.assert_pending_badge(0);
        app.release("refresh-tools");
        app.manager.read_with(&app.cx, |m, _| {
            assert!(
                locked(&m.store)
                    .unwrap()
                    .app_command_known(chief_session, "refresh-after-answer")
                    .unwrap()
            );
        });
        app.release("refresh-finish");
        app.wait_for_answers();
        let rows = app.stored(&chief);
        let reports: Vec<_> = rows
            .iter()
            .filter(|row| row.role == "bot-system")
            .map(|row| {
                assert!(bot::peers::for_main(&row.text));
                bot::peers::presentation(&row.text).unwrap()
            })
            .collect();
        assert_eq!(reports.len(), 3);
        let distinct: std::collections::HashSet<_> = reports
            .iter()
            .map(|(origin, _)| origin.reply_to.as_deref().unwrap())
            .collect();
        assert_eq!(distinct.len(), 3, "each assignment returns once");
        for expected in [
            "PAUSED-REPORT-Forge",
            "PAUSED-REPORT-Audit",
            "AFTER-ANSWER-REPORT",
        ] {
            assert_eq!(
                reports.iter().filter(|(_, body)| *body == expected).count(),
                1
            );
            assert_eq!(
                prose(&rows).matches(&format!("HEARD {expected}")).count(),
                1
            );
        }
        app.manager.read_with(&app.cx, |m, cx| {
            assert!(!m.waiting_for_user(&chief, cx));
            let db = locked(&m.store).unwrap();
            assert!(db.bot_question(chief_session).unwrap().is_none());
            assert_eq!(db.local_submissions(chief_session).unwrap().len(), 5);
        });
    });
}

#[test]
fn a_direct_correction_reaches_the_worker_and_keeps_the_original_report_route() {
    const TEST: &str = "a_direct_correction_reaches_the_worker_and_keeps_the_original_report_route";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "direct-sampling");
        app.wait_for(&chief, "SAMPLING-STARTED");
        let started = app.wait_for_correctable_task(&chief);
        assert!(started.request_origin.is_some() && started.peer_request.is_none());
        app.send(&chief, "pass-sampling-T-1");
        app.wait("direct correction", |m, cx| {
            let chat = m.chats[&chief].read(cx);
            let text = prose(chat.bot_rows(cx));
            chat.bot_settled() && (text.contains("ACCEPTED-T-1") || text.contains("REFUSED-T-1"))
        });
        let corrected = app.single_task(&chief);
        app.release("sample-export");
        let response = prose(&app.stored(&chief));
        assert!(response.contains("ACCEPTED-T-1"), "{response}");
        assert_eq!(corrected.session, started.session);
        assert_eq!(corrected.request_origin, started.request_origin);
        assert_ne!(corrected.message_id, started.message_id);
        app.wait_for(&chief, "REPORT answer-ten-frames");
        let rows = app.stored(&chief);
        assert_eq!(prose(&rows).matches("REPORT answer-ten-frames").count(), 1);
        let reports: Vec<_> = rows
            .iter()
            .filter(|row| row.role == "bot-system")
            .filter_map(|row| bot::tasks::request_origin(&row.text))
            .collect();
        assert_eq!(reports, [started.request_origin.unwrap()]);
    });
}

#[test]
fn chief_can_clarify_the_same_ticket_without_taking_over_its_report() {
    const TEST: &str = "chief_can_clarify_the_same_ticket_without_taking_over_its_report";
    run(TEST, |root| {
        let (mut app, [chief, river]) = fixture(root, TEST, ["Chief", "River"]);
        app.select_chief(&chief);
        app.send(&chief, "delegate-sampling");
        app.wait_for(&chief, "ASSIGNED-SAMPLING");
        app.wait_for(&river, "SAMPLING-STARTED");
        let started = app.wait_for_correctable_task(&river);
        assert!(started.peer_request.is_some() && started.request_origin.is_some());
        app.send(&chief, "clarify-sampling-T-2");
        app.wait_for(&chief, "HEARD REFUSED-T-2");
        assert_eq!(app.single_task(&river), started);
        app.send(&chief, "clarify-sampling-T-1");
        app.wait("ticket correction", |m, cx| {
            let chat = m.chats[&chief].read(cx);
            let text = prose(chat.bot_rows(cx));
            chat.bot_settled()
                && (text.contains("HEARD ACCEPTED-T-1") || text.contains("HEARD REFUSED-T-1"))
        });
        let corrected = app.single_task(&river);
        app.release("sample-export");
        let response = prose(&app.stored(&chief));
        assert!(response.contains("HEARD ACCEPTED-T-1"), "{response}");
        assert_eq!(corrected.session, started.session);
        assert_eq!(corrected.peer_request, started.peer_request);
        assert_eq!(corrected.request_origin, started.request_origin);
        assert_ne!(corrected.message_id, started.message_id);
        app.wait_for_answers();
        assert_eq!(
            prose(&app.stored(&chief))
                .matches("HEARD REPORT answer-ten-frames")
                .count(),
            1
        );
    });
}

#[test]
fn main_live_followups_share_one_assignment_and_cannot_steer_another_request() {
    run(LIVE_MAIN, |root| {
        let (mut app, [chief]) = fixture(root, LIVE_MAIN, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "chief-live-start");
        app.approve_teammate("Live", ReviewFrom::Chat);
        app.wait_for(&chief, "LIVE-FOLLOWUPS-ACCEPTED");
        let (worker, request) = app.manager.read_with(&app.cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let roster = shared.committed().unwrap();
            let worker = roster.bots.iter().find(|bot| bot.name == "Live").unwrap();
            assert_eq!(worker.created_by.as_deref(), Some(chief.as_str()));
            assert_eq!(
                worker.asks.len(),
                1,
                "three refinements reuse the original reply obligation"
            );
            let ask = &worker.asks[0];
            assert!(ask.main_assignment);
            assert_eq!(ask.state, bot::AskState::New);
            assert_eq!(ask.from, chief);
            assert!(m.chats[&worker.id].read(cx).turn_in_flight());
            let origin = ask.request_origin.as_ref().unwrap();
            let db = locked(&m.store).unwrap();
            let work = db.bot_request_work(origin, None, 50).unwrap();
            assert_eq!(
                work.work.len(),
                1,
                "refinements do not create extra named assignments"
            );
            let session = m.chats[&chief].read(cx).summary.id;
            for index in 1..=3 {
                assert!(
                    db.app_command_known(session, &format!("live-refine-{index}"))
                        .unwrap()
                );
            }
            (worker.id.clone(), ask.id.clone())
        });
        app.send(&chief, "chief-live-unrelated");
        app.wait_for(&chief, "UNRELATED-REFUSED");
        app.manager.read_with(&app.cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let asks = &shared.committed().unwrap().get(&worker).unwrap().asks;
            assert_eq!(asks.len(), 1);
            assert_eq!(asks[0].id, request);
            assert!(m.chats[&worker].read(cx).turn_in_flight());
        });
        app.release("live-worker-finish");
        app.wait_for_answers();
        let rows = app.stored(&chief);
        let replies: Vec<_> = rows
            .iter()
            .filter(|row| row.role == "bot-system")
            .map(|row| bot::peers::presentation(&row.text).unwrap())
            .collect();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0.reply_to.as_deref(), Some(request.as_str()));
        assert_eq!(replies[0].1, "LIVE-REPORT");
        assert_eq!(prose(&rows).matches("HEARD LIVE-REPORT").count(), 1);
    });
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
        app.manager.read_with(&app.cx, |manager, _| {
            let store = locked(&manager.store).unwrap();
            let history = store.bot_request_history(None, 50).unwrap();
            assert_eq!(history.requests.len(), 2);
            let first = history
                .requests
                .iter()
                .find(|request| request.title.ends_with("again"))
                .unwrap();
            let second = history
                .requests
                .iter()
                .find(|request| request.title.ends_with("second"))
                .unwrap();
            assert_eq!(
                (
                    first.progress.unwrap().task_count,
                    second.progress.unwrap().task_count
                ),
                (2, 1)
            );
            let work = store.bot_request_work(&first.origin, None, 50).unwrap();
            let answers: Vec<_> = work
                .work
                .iter()
                .filter(|record| {
                    matches!(record.kind, vorkspace_core::store::BotWorkKind::Task { .. })
                })
                .map(|record| store.bot_work_result(record, 1000).unwrap().unwrap().text)
                .collect();
            assert_eq!(answers.len(), 2);
            assert!(answers.iter().any(|answer| answer.contains("answer-again")));
            assert!(
                answers
                    .iter()
                    .any(|answer| answer.contains("answer-followup"))
            );
            assert!(
                answers
                    .iter()
                    .all(|answer| !answer.contains("answer-second"))
            );
        });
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

#[test]
fn tickets_route_work_to_separate_sessions_and_log_both_reports() {
    run(WORK_FLOW, |root| {
        let (mut app, [chief, river]) = fixture(root, WORK_FLOW, ["Chief", "River"]);
        let manager = app.manager.clone();
        app.window
            .update(&mut app.cx, |shell, _, cx| {
                shell.workspace.main_bot = Some(chief.clone());
                let state = serde_json::to_string(&shell.workspace).unwrap();
                manager.update(cx, |m, cx| {
                    let db = locked(&m.store).unwrap();
                    db.save_setting("workspace", &state).unwrap();
                    db.set_execution_limits(vorkspace_core::work::ExecutionLimits {
                        global: 2,
                        per_bot: 1,
                    })
                    .unwrap();
                    drop(db);
                    m.set_main_bot(Some(chief.clone()), cx);
                });
            })
            .unwrap();
        app.cx.run_until_parked();
        app.send(&chief, "ticketed-build");
        app.wait_for(&chief, "BOTH-ASSIGNED");
        app.wait_for(&river, "WORK-SESSIONS-READY");
        let store = app.manager.read_with(&app.cx, |m, _| m.store.clone());
        let board = locked(&store).unwrap().work_board().unwrap();
        assert_eq!(board.epics.len(), 1);
        assert_eq!(board.tickets.len(), 2);
        let worker = board.tickets.iter().find(|t| t.owner == river).unwrap();
        assert_eq!(worker.sessions.len(), 2);
        assert_eq!(
            worker
                .sessions
                .iter()
                .filter(|s| s.state == "Queued")
                .count(),
            1
        );
        assert_eq!(
            worker
                .sessions
                .iter()
                .filter(|s| s.state == "Running")
                .count(),
            1
        );
        assert!(
            board
                .tickets
                .iter()
                .all(|t| t.origin.is_some() && t.origin == worker.origin)
        );
        assert!(
            locked(&store)
                .unwrap()
                .ticket(&worker.id)
                .unwrap()
                .log
                .iter()
                .any(|e| e.actor == river && e.text == "WORK-SESSIONS-READY")
        );
        assert!(!prose(&app.stored(&chief)).contains("HEARD WORK-SESSIONS-READY"));
        app.send(&chief, "are-you-free");
        app.wait_for(&chief, "AVAILABLE-WHILE-QUEUED");
        app.release("restore");
        app.wait("the queued session to launch", |_, _| {
            locked(&store)
                .unwrap()
                .ticket("T-1")
                .unwrap()
                .sessions
                .iter()
                .any(|s| s.title == "replay" && s.state == "Running")
        });
        app.release("replay");
        app.wait_for(&river, "OWNER-VERIFIED-T-1");
        app.release("launch");
        app.wait_for(&chief, "OWNER-VERIFIED-T-2");
        app.wait_for_answers();
        let rows = app.stored(&river);
        assert!(
            rows.iter()
                .any(|row| row.role == "bot-system" && bot::tasks::for_main(&row.text))
        );
        assert_eq!(
            rail::unread_replies(&rows, 0),
            0,
            "worker reports belong in Chief’s inbox"
        );
        assert!(
            rail::unread_replies(&app.stored(&chief), 0) > 0,
            "Chief still has a reply for the user"
        );
        let db = locked(&store).unwrap();
        let board = db.work_board().unwrap();
        assert_eq!(board.tickets.len(), 2);
        use vorkspace_core::work::Status;
        // Chief accepted its own task. River's waits for Chief or the user.
        let status = |id: &str| db.ticket(id).unwrap().status;
        assert_eq!(
            (status("T-1"), status("T-2")),
            (Status::InReview, Status::Done)
        );
        assert_eq!(board.tickets.iter().flat_map(|t| &t.sessions).count(), 3);
        for ticket in &board.tickets {
            assert_eq!(ticket.epic.as_ref(), Some(&board.epics[0].id));
            assert!(
                db.ticket(&ticket.id).unwrap().log.iter().any(
                    |e| e.actor == ticket.owner && e.text.contains("Verified the restore path")
                )
            );
            for session in &ticket.sessions {
                assert_eq!(session.state, "Completed");
                assert_eq!(session.bot, ticket.owner);
                assert_ne!(session.id, ticket.origin.as_ref().unwrap().session);
            }
        }
    });
}

#[test]
fn a_teammate_that_cannot_start_releases_its_assignment() {
    const TEST: &str = "a_teammate_that_cannot_start_releases_its_assignment";
    run(TEST, |root| {
        let (mut app, [beta, alpha]) = fixture(root, TEST, ["Beta", "Alpha"]);
        app.send(&alpha, "ask failing peer");
        app.wait_for(&alpha, "HEARD (The assignment was not delivered.");
        app.wait_for_answers();
        app.manager.read_with(&app.cx, |m, cx| {
            let rows = m.chats[&alpha].read(cx).bot_rows(cx);
            assert!(
                !rows
                    .iter()
                    .any(|r| r.text.contains("/private/peer-provider")),
                "a failed assignment forwarded the provider's diagnostics into the sender's chat"
            );
            assert!(prose(rows).contains("not signed in"));
        });
        // The same teammate can take work again without a relaunch.
        app.send(&alpha, "ask instant peer");
        app.wait_for(&alpha, "HEARD IMMEDIATE-PEER-REPORT");
        app.wait_for_answers();
        app.manager.read_with(&app.cx, |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            assert!(roster.get(&beta).unwrap().asks.is_empty());
        });
    });
}

#[test]
fn a_refused_follow_up_keeps_the_result_of_the_original_run() {
    const TEST: &str = "a_refused_follow_up_keeps_the_result_of_the_original_run";
    run(TEST, |root| {
        let (mut app, [beta]) = fixture(root, TEST, ["Beta"]);
        app.send(&beta, "steer refused session");
        app.wait("the session to run", |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            roster.get(&beta).unwrap().tasks.iter().any(|task| {
                turn_driver::working_turn(&m.store, task.session, task.message_id.as_deref(), cx)
                    .is_some()
            })
        });
        app.release("steer");
        app.wait_for(&beta, "REPORT answer-original");
        app.manager.read_with(&app.cx, |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            let result = roster.get(&beta).unwrap().tasks[0].result.as_ref().unwrap();
            assert_eq!(result.outcome, TaskOutcome::Done);
        });
    });
}

#[test]
fn an_unreachable_runner_pauses_work_instead_of_failing_it() {
    const TEST: &str = "an_unreachable_runner_pauses_work_instead_of_failing_it";
    run(TEST, |root| {
        let (mut app, [beta]) = fixture(root, TEST, ["Beta"]);
        app.manager.update(&mut app.cx, |m, _| {
            let limits = vorkspace_core::work::ExecutionLimits {
                global: 6,
                per_bot: 1,
            };
            locked(&m.store)
                .unwrap()
                .set_execution_limits(limits)
                .unwrap();
        });
        app.send(&beta, "please delegate");
        app.wait_for(&beta, "DELEGATED");
        app.wait("one live session and one queued", |m, cx| {
            let tasks = &m
                .shared_roster
                .read(cx)
                .committed()
                .unwrap()
                .get(&beta)
                .unwrap()
                .tasks;
            tasks.len() == 2
                && tasks.iter().any(|t| t.queued_prompt.is_some())
                && tasks.iter().filter(|t| t.queued_prompt.is_none()).all(|t| {
                    let db = locked(&m.store).unwrap();
                    let all = db.local_submissions(t.session).unwrap();
                    all.last().is_some_and(|s| s.phase == "accepted")
                })
        });
        // The app goes away. Its runner and the provider keep working.
        let Fixture {
            root,
            cx,
            _runner: runner,
            manager,
            ..
        } = app;
        drop(manager);
        drop(cx);

        let database = root.join("data/vorkspace.db");
        let store: Database = Arc::new(Mutex::new(Store::open_vorkspace(&database).unwrap()));
        let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
        vorkspace_ui::clock::use_test_clock(&cx);
        cx.update(|cx| turn_driver::install(Err("No answer".into()), Vec::new(), cx));
        let (saved, sessions) = {
            let db = locked(&store).unwrap();
            (db.ui_state().unwrap(), db.sessions().unwrap())
        };
        let project = root.join("project").to_string_lossy().into_owned();
        let window = cx
            .open_window(vorkui::size(px(1440.), px(900.)), |_, cx| {
                cx.new_entity(|cx| Shell::new(store.clone(), sessions, project, saved, cx))
            })
            .unwrap();
        cx.run_until_parked();
        let roster = bot::Roster::load(&locked(&store).unwrap()).unwrap();
        let tasks = &roster.get(&beta).unwrap().tasks;
        assert!(tasks.iter().all(|task| task.result.is_none()), "{tasks:?}");
        assert!(tasks.iter().any(|task| task.queued_prompt.is_some()));

        // Once the runner answers, both sessions finish and report normally.
        let manager = window
            .update(&mut cx, |shell, _, _| shell.bot_manager())
            .unwrap();
        let mut app = Fixture {
            root,
            cx,
            _runner: runner,
            manager,
            window,
        };
        app.cx.advance_clock(Duration::from_secs(6));
        app.release("one");
        app.release("two");
        app.wait("both reports after reconnecting", |m, cx| {
            let roster = m.shared_roster.read(cx).committed().unwrap();
            let tasks = &roster.get(&beta).unwrap().tasks;
            tasks.iter().all(|task| {
                task.result
                    .as_ref()
                    .is_some_and(|r| r.outcome == TaskOutcome::Done && r.delivered)
            })
        });
    });
}
