//! Opt-in sustained load for `npm run load:native`. One test plays every role by
//! launching itself again: the coordinator, two consecutive app processes and the
//! turn runner. The runner only accepts peers running its own executable, so this
//! exercises the production socket, storage and process ownership without a hook.
//!
//! Provider processes are local stand-ins that stream a known transcript. The
//! first app exits without any shutdown while turns are live. The second must
//! reattach, keep working, and leave exactly the text the providers sent.
use super::*;
use std::{
    fs,
    os::{fd::OwnedFd, unix::fs::PermissionsExt, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use vorkspace_core::store::Store;
use vorkspace_runtime::runtime::runner::{Endpoint, serve_database};

const TEST: &str = "shell::load_tests::sustained_load";
const ROLE: &str = "VORKSPACE_LOAD_ROLE";
const DIRECTORY: &str = "VORKSPACE_LOAD_DIR";
const SECONDS: &str = "VORKSPACE_LOAD_SECONDS";
/// Visit Home while all six chats stream. In decisions mode two wait for input.
const LOAD_HOME: &str = "VORKSPACE_LOAD_HOME";
/// Speeds up every provider, to reach long conversations sooner.
const PACE: &str = "VORKSPACE_LOAD_PACE";
/// Output of each tool, at least 2. Small tools expose the fixed cost of a save.
const TOOL_KIB: &str = "VORKSPACE_LOAD_TOOL_KIB";
const SESSIONS: usize = 6;
const BLOCKS: usize = 8;
const DELTAS: usize = 40;
const TICK: Duration = Duration::from_millis(8);
const TAB_SWITCH: Duration = Duration::from_millis(1_000);

/// Each turn alternates streamed text with a tool that prints in 16 parts.
const PROVIDER: &str = r#"#!/usr/bin/env python3
import json, os, re, sys, time
def send(value):
    sys.stdout.write(json.dumps(value) + "\n")
    sys.stdout.flush()
def note(method, **params):
    send({"method": method, "params": params})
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
        session, turn = re.findall(r"load-(\d+)-(\d+)", json.dumps(params["input"]))[-1]
        if HOME_CHOICES and session in ("0", "1") and turn == "1":
            # The request number belongs to this one provider, never the whole app.
            base = os.path.join(os.path.dirname(os.path.realpath(__file__)), "request-" + session)
            with open(base, "x") as marker:
                marker.write(thread)
            if session == "0":
                send({"id": 1037, "method": "item/tool/requestUserInput", "params": {
                     "questions": [{"id": "coverage", "question": "Which releases?",
                     "options": [{"label": "Latest"}, {"label": "Last two releases"}]}]}})
                expected = {"answers": {"coverage": {"answers": ["Last two releases"]}}}
            else:
                send({"id": 1037, "method": "item/commandExecution/requestApproval",
                     "params": {"command": "cargo check", "itemId": "compile"}})
                expected = {"decision": "decline"}
            reply = json.loads(next(sys.stdin))
            assert reply["id"] == 1037 and reply["result"] == expected, reply
            with open(base + "-answered", "x") as marker:
                marker.write(thread)
        for block in range(BLOCKS):
            for index in range(DELTAS):
                end = "\n" if index % 8 == 7 else " "
                note("item/agentMessage/delta", itemId=f"text-{block}",
                     delta=f"[{session}.{turn}.{block}.{index}] steady output{end}")
                time.sleep(0.02 / PACE)
            tool = {"id": f"tool-{turn}-{block}", "type": "commandExecution", "command": "cargo check"}
            note("item/started", item={**tool, "status": "inProgress"})
            for part in range(16):
                note("item/commandExecution/outputDelta", itemId=tool["id"], delta=f"line {part} ".ljust(127, ".") * TOOL_LINES + "\n")
                time.sleep(0.005 / PACE)
            note("item/completed", item={**tool, "status": "completed"})
        note("turn/completed", turn={"id": "turn", "status": "completed"})
        break
"#;

fn expected(session: usize, turns: usize) -> String {
    let mut text = String::new();
    for turn in 1..=turns {
        for block in 0..BLOCKS {
            for index in 0..DELTAS {
                text += &format!("[{session}.{turn}.{block}.{index}]steadyoutput");
            }
        }
    }
    text
}

#[derive(Clone, Copy, Default)]
struct Usage {
    footprint: f64,
    cpu: f64,
    written: f64,
}

/// Memory in MiB, CPU in seconds and disk writes in MiB since the process began.
#[allow(deprecated)] // libc points to a separate crate for the timebase.
fn usage(pid: i32) -> Option<Usage> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    let ok = unsafe {
        libc::mach_timebase_info(&mut base);
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&raw mut info).cast())
    } == 0;
    let ticks = (info.ri_user_time + info.ri_system_time) as f64;
    ok.then(|| Usage {
        footprint: info.ri_phys_footprint as f64 / 1048576.,
        cpu: ticks * base.numer as f64 / base.denom as f64 / 1e9,
        written: info.ri_diskio_byteswritten as f64 / 1048576.,
    })
}

struct Paths(PathBuf);
impl Paths {
    fn database(&self) -> PathBuf {
        self.0.join("data/vorkspace.db")
    }
    fn project(&self) -> PathBuf {
        self.0.join("project")
    }
    fn runner(&self) -> i32 {
        let saved = fs::read_to_string(self.0.join("runner.pid")).expect("runner pid");
        saved.parse().unwrap()
    }
    fn role(&self, role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([TEST, "--exact", "--ignored", "--nocapture"])
            .env(ROLE, role)
            .env(DIRECTORY, &self.0)
            .env("HOME", self.0.join("home"))
            .env("VORKSPACE_CODEX_BINARY", self.0.join("provider"));
        command
    }
}

/// The app starts its runner from its own executable's arguments, which a test
/// binary cannot parse. Start the same service here, also in its own process.
#[allow(clippy::zombie_processes)] // It must outlive the app that starts it.
fn start_runner(paths: &Paths, endpoint: &Endpoint) {
    let (parent, child) = UnixStream::pair().unwrap();
    let log = fs::File::create(paths.0.join("runner.log")).unwrap();
    let process = paths
        .role("runner")
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .unwrap();
    fs::write(paths.0.join("runner.pid"), process.id().to_string()).unwrap();
    // It answers on this socket only after it is listening.
    parent
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    std::io::Read::read_exact(&mut &parent, &mut [0; 4]).expect("runner started");
    assert!(endpoint.active().unwrap().is_empty());
}

fn percentile(sorted: &[f64], at: f64) -> f64 {
    sorted
        .get((sorted.len() as f64 * at) as usize)
        .or(sorted.last())
        .copied()
        .unwrap_or_default()
}

fn timing(mut samples: Vec<f64>) -> String {
    samples.sort_by(f64::total_cmp);
    format!(
        "p50 {:.2}  p99 {:.2}  max {:.2} ms  ({} samples)",
        percentile(&samples, 0.5),
        percentile(&samples, 0.99),
        samples.last().copied().unwrap_or_default(),
        samples.len()
    )
}

fn with_decisions() -> bool {
    std::env::var(LOAD_HOME).as_deref() == Ok("decisions")
}

/// Exercise the same Home controls the person sees on both sides of a crash.
/// The guest CLIs hold the first turn open until the second app answers.
fn pending_decisions(
    paths: &Paths,
    first: bool,
    ids: &[i64],
    window: vorkui::WindowHandle<Shell>,
    cx: &mut vorkui::HeadlessAppContext,
) {
    let question = format!("home-attention-{}", ids[0]);
    let approval = format!("home-attention-{}", ids[1]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let visible = |cx: &mut vorkui::TestAppContext, expected| loop {
        cx.run_until_parked();
        let (count, question_shown, approval_shown) = window
            .update(cx, |shell, w, _| {
                assert!(shell.workspace.active.is_none());
                (
                    shell.pending_home_count(),
                    w.debug_bounds(&question).is_some(),
                    w.debug_bounds(&approval).is_some(),
                )
            })
            .unwrap();
        if (count, question_shown, approval_shown) == expected {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Home expected {expected:?}, found {count} requests, question {question_shown}, approval {approval_shown}"
        );
        std::thread::sleep(TICK);
        cx.advance_clock(TICK);
    };
    visible(cx, (2, true, true));
    for index in 0..2 {
        assert!(paths.0.join(format!("request-{index}")).is_file());
        assert!(!paths.0.join(format!("request-{index}-answered")).exists());
    }
    if first {
        println!("  leaving one question and one approval unanswered on Home");
        return;
    }
    use super::home::tests::click;
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let open = |visual: &mut vorkui::VisualTestContext, selector: &str, id| {
        assert!(visual.debug_bounds("question-answer").is_none());
        assert!(visual.debug_bounds("approval-deny").is_none());
        click(visual, selector);
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.active, Some(id))
            })
            .unwrap();
    };
    open(visual, &question, ids[0]);
    click(visual, "question-option-0-1");
    click(visual, "question-answer");
    click(visual, "rail-home");
    visible(visual, (1, false, true));
    open(visual, &approval, ids[1]);
    vorkspace_ui::clock::settle_animations(window, visual);
    click(visual, "approval-deny");
    click(visual, "rail-home");
    visible(visual, (0, false, false));
    println!("  opened both chats from Home after reconnect, answered one and denied the other");
}

fn app(paths: &Paths, first: bool, length: Duration) {
    let project = paths.project().to_string_lossy().into_owned();
    let endpoint = Endpoint::for_database(&paths.database()).unwrap();
    let active = endpoint.active().unwrap();
    assert_eq!(
        active.is_empty(),
        first,
        "accepted turns must outlive the app that sent them"
    );
    println!("  {} turns to reattach", active.len());
    let store = Store::open_vorkspace(&paths.database()).unwrap();
    store.recover_local_submissions().unwrap();
    let mut summaries = store.sessions().unwrap();
    let saved = store.ui_state().unwrap();
    let store: Database = Arc::new(Mutex::new(store));

    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    cx.update(|cx| {
        input::bind(cx);
        crate::composer::composer_completion::bind(cx);
        super::bind_keys(cx);
        crate::conversation::turn_driver::install(Ok(endpoint.clone()), active, cx);
    });
    let window = cx
        .open_window(vorkui::size(px(1400.), px(900.)), |_, cx| {
            let summaries = summaries.clone();
            cx.new_entity(|cx| Shell::new(store.clone(), summaries, project, saved, cx))
        })
        .unwrap();
    summaries.sort_by_key(|session| session.id);
    let ids: Vec<i64> = summaries.iter().map(|session| session.id).collect();
    assert_eq!(ids.len(), SESSIONS);
    if first {
        start_runner(paths, &endpoint);
    }
    let runner = paths.runner();
    let own = std::process::id() as i32;

    let visit_home = with_decisions() || std::env::var(LOAD_HOME).as_deref() == Ok("1");
    if visit_home && !first {
        cx.run_until_parked();
        window
            .update(&mut cx, |shell, _, _| {
                assert!(
                    shell.workspace.active.is_none(),
                    "reattaching stole Home focus"
                );
                assert_eq!(shell.workspace.tabs.len(), SESSIONS);
                assert!(ids.iter().all(|id| shell.workspace.tabs.contains(id)));
            })
            .unwrap();
        println!("  restored Home with all {SESSIONS} conversation tabs");
        if with_decisions() {
            pending_decisions(paths, false, &ids, window, &mut cx);
        }
    }
    let mut home_switches = Vec::new();
    let mut sent: Vec<Option<usize>> = vec![first.then_some(0); SESSIONS];
    let (mut ticks, mut switches) = (Vec::new(), Vec::new());
    let started = Instant::now();
    let (mut clock, mut switched, mut sampled) = (started, started, started);
    let (mut shown, mut loaded) = (0, 0);
    let mut samples = vec![(0., 0., 0, usage(own).unwrap(), usage(runner).unwrap())];
    loop {
        let elapsed = started.elapsed();
        let in_flight = |cx: &mut vorkui::HeadlessAppContext, id: i64| {
            window
                .update(cx, |shell, _, cx| {
                    let view = shell.sessions.get(&id);
                    view.is_some_and(|view| view.read(cx).turn_in_flight())
                })
                .unwrap()
        };
        let live = ids.iter().filter(|id| in_flight(&mut cx, **id)).count();
        if elapsed >= length {
            if first && live == SESSIONS {
                if visit_home {
                    window
                        .update(&mut cx, |shell, w, cx| shell.show_home(w, cx))
                        .unwrap();
                    cx.run_until_parked();
                    let saved = locked(&store).unwrap().ui_state().unwrap().unwrap();
                    let layout: Workspace = serde_json::from_str(&saved).unwrap();
                    assert!(layout.active.is_none());
                    assert_eq!(layout.tabs.len(), SESSIONS);
                    if with_decisions() {
                        pending_decisions(paths, true, &ids, window, &mut cx);
                    }
                }
                break;
            }
            if !first && live == 0 {
                break;
            }
            assert!(
                elapsed < length + Duration::from_secs(60),
                "{live} turns live long after the load ended"
            );
        }
        for (index, &id) in ids.iter().enumerate() {
            // The second process stops sending at its deadline. The first keeps
            // every conversation busy so that it always exits in the middle.
            if in_flight(&mut cx, id) || (!first && elapsed >= length) {
                continue;
            }
            let turn = *sent[index].get_or_insert_with(|| {
                // Loading the transcripts to count them would distort memory.
                rusqlite::Connection::open(paths.database())
                    .unwrap()
                    .query_row(
                        "SELECT count(turn_key) FROM session_blocks WHERE session_id=?1",
                        [id],
                        |row| row.get(0),
                    )
                    .unwrap()
            }) + 1;
            window
                .update(&mut cx, |shell, window, cx| {
                    shell.open(id, window, cx);
                    let input = shell.sessions[&id].read(cx).input.clone();
                    input.update(cx, |input, cx| {
                        input.set_text(format!("load-{index}-{turn}"), cx)
                    });
                })
                .unwrap();
            // Sending is refused while history loads. Try again on a later tick.
            cx.simulate_keystrokes(window.into(), "enter");
            if in_flight(&mut cx, id) {
                sent[index] = Some(turn);
            }
        }
        if switched.elapsed() >= TAB_SWITCH {
            switched = Instant::now();
            shown = (shown + 1) % SESSIONS;
            window
                .update(&mut cx, |shell, window, cx| {
                    shell.open(ids[shown], window, cx)
                })
                .unwrap();
            cx.run_until_parked();
            switches.push(switched.elapsed().as_secs_f64() * 1000.);
            if visit_home && switches.len() % 2 == 1 {
                let started = Instant::now();
                window
                    .update(&mut cx, |shell, w, cx| {
                        let tabs = shell.workspace.tabs.clone();
                        shell.show_home(w, cx);
                        assert!(shell.workspace.active.is_none());
                        assert_eq!(shell.workspace.tabs, tabs);
                    })
                    .unwrap();
                cx.run_until_parked();
                home_switches.push(started.elapsed().as_secs_f64() * 1000.);
            }
        }
        // Real time drives the simulated clock. Work the app runs on its thread
        // pool runs inline here, so these figures overstate main-thread time.
        let work = Instant::now();
        cx.advance_clock(work - clock);
        cx.run_until_parked();
        clock = work;
        ticks.push(work.elapsed().as_secs_f64() * 1000.);
        if sampled.elapsed() >= Duration::from_secs(1) {
            sampled = Instant::now();
            if let (Some(app), Some(runner)) = (usage(own), usage(runner)) {
                let (text, full) = window
                    .update(&mut cx, |shell, _, cx| held(shell, cx))
                    .unwrap();
                samples.push((started.elapsed().as_secs_f64(), text, full, app, runner));
            }
        }
        std::thread::sleep(TICK.saturating_sub(work.elapsed()));
    }
    if !first {
        // The window holds recent turns only, and they must match storage even
        // for the turns it joined halfway.
        for &id in &ids {
            let shown = window
                .update(&mut cx, |shell, _, cx| {
                    let transcript = shell.sessions[&id].read(cx).transcript.clone();
                    streamed(transcript.read(cx).source_rows())
                })
                .unwrap();
            let stored = streamed(&locked(&store).unwrap().load(id).unwrap().rows);
            assert!(
                stored.ends_with(&shown),
                "conversation {id} shows something other than its saved history"
            );
            loaded += usize::from(!shown.is_empty());
            if visit_home && shown.is_empty() {
                window
                    .update(&mut cx, |shell, _, _| {
                        assert_ne!(
                            shell.workspace.active,
                            Some(id),
                            "an active conversation cannot have an empty transcript"
                        );
                    })
                    .unwrap();
            }
        }
        if visit_home {
            // Home has no selected pane. The inactive history budget can
            // legitimately suspend all six long transcripts. Opening every
            // tab must recover a nonempty tail identical to the saved one.
            for &id in &ids {
                window
                    .update(&mut cx, |shell, w, cx| shell.open(id, w, cx))
                    .unwrap();
                cx.run_until_parked();
                let shown = window
                    .update(&mut cx, |shell, _, cx| {
                        assert_eq!(shell.workspace.active, Some(id));
                        let transcript = &shell.sessions[&id].read(cx).transcript;
                        streamed(transcript.read(cx).source_rows())
                    })
                    .unwrap();
                let stored = streamed(&locked(&store).unwrap().load(id).unwrap().rows);
                assert!(
                    !shown.is_empty(),
                    "conversation {id} stayed empty after reopening"
                );
                assert!(
                    stored.ends_with(&shown),
                    "conversation {id} showed a different tail on return"
                );
            }
            println!("  verified all {SESSIONS} reopened tabs ({loaded} already had visible text)");
        } else {
            assert!(
                loaded > 0,
                "the check needs at least one loaded conversation"
            );
        }
    }
    println!("  tick       {}", timing(ticks));
    println!("  tab switch {}", timing(switches));
    if visit_home {
        println!("  open Home  {}", timing(home_switches));
    }
    // Transcript text held by the window, and conversations held from their start.
    println!("    time   text MiB  whole   app MiB  cpu%  written   runner MiB  cpu%  written");
    let step = (samples.len() / 10).max(1);
    let mut before = samples[0];
    for (index, &sample) in samples.iter().enumerate().skip(1) {
        if index % step == 0 || index + 1 == samples.len() {
            let (at, text, full, app, runner) = sample;
            let share = |now: Usage, then: Usage| (now.cpu - then.cpu) / (at - before.0) * 100.;
            println!(
                "  {at:5.0} s    {text:7.1} {full:6}   {:7.1} {:5.1} {:8.2}      {:7.1} {:5.1} {:8.2}",
                app.footprint,
                share(app, before.3),
                app.written,
                runner.footprint,
                share(runner, before.4),
                runner.written
            );
            before = sample;
        }
    }
    if first {
        // No destructors and no quit hooks, like a crash or a force quit.
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        unsafe { libc::_exit(0) };
    }
}

fn held(shell: &Shell, cx: &App) -> (f64, usize) {
    let (mut bytes, mut full) = (0, 0);
    for view in shell.sessions.values() {
        let view = view.read(cx);
        let rows = view.transcript.read(cx).source_rows();
        bytes += rows.iter().map(|row| row.text.len()).sum::<usize>();
        full += usize::from(view.history_loaded());
    }
    (bytes as f64 / 1048576., full)
}

fn streamed(rows: &[vorkspace_core::transcript::Row]) -> String {
    rows.iter()
        .filter(|row| row.role == "assistant")
        .flat_map(|row| row.text.split_whitespace())
        .collect()
}

struct StopRunner<'a>(&'a Paths);
impl Drop for StopRunner<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() && self.0.0.join("runner.pid").exists() {
            unsafe { libc::kill(self.0.runner(), libc::SIGKILL) };
        }
    }
}

fn check(paths: &Paths, ids: &[i64]) {
    let store = Store::open_vorkspace(&paths.database()).unwrap();
    store.check_data().unwrap();
    let mut turns = 0;
    let mut bytes = 0;
    for (index, id) in ids.iter().enumerate() {
        let rows = store.load(*id).unwrap().rows;
        let count = rows.iter().filter(|row| row.role == "user").count();
        assert!(count > 0);
        assert!(
            streamed(&rows) == expected(index, count),
            "conversation {index} lost, repeated or reordered streamed text"
        );
        let tools = rows.iter().filter(|row| row.role == "tool");
        let finished = tools
            .filter(|row| {
                let tool: vorkspace_core::tool::ToolCall = serde_json::from_str(&row.text).unwrap();
                tool.state == vorkspace_core::tool::ToolState::Completed && !tool.output.is_empty()
            })
            .count();
        assert_eq!(finished, count * BLOCKS);
        assert!(!rows.iter().any(|row| row.role == "error"));
        turns += count;
        bytes += rows.iter().map(|row| row.text.len()).sum::<usize>();
    }
    let mib = bytes as f64 / 1048576.;
    println!("{turns} turns completed. Every streamed byte is stored once ({mib:.2} MiB).");
}

#[test]
#[ignore = "Runs several processes for VORKSPACE_LOAD_SECONDS (default 60)"]
fn sustained_load() {
    let seconds = std::env::var(SECONDS).map_or(60, |value| value.parse().unwrap());
    let half = Duration::from_secs(seconds) / 2;
    if let Ok(role) = std::env::var(ROLE) {
        let paths = Paths(std::env::var_os(DIRECTORY).unwrap().into());
        match role.as_str() {
            "runner" => serve_database(&paths.database()).unwrap(),
            "first" => app(&paths, true, half),
            _ => app(&paths, false, half),
        }
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let paths = Paths(directory.path().canonicalize().unwrap());
    for name in ["home", "project", "data"] {
        fs::create_dir(paths.0.join(name)).unwrap();
    }
    let provider = paths.0.join("provider");
    let pace = std::env::var(PACE).map_or(1., |value| value.parse::<f64>().unwrap());
    let tool = std::env::var(TOOL_KIB).map_or(64, |value| value.parse::<usize>().unwrap());
    let script = PROVIDER
        .replace(
            "HOME_CHOICES",
            if with_decisions() { "True" } else { "False" },
        )
        .replace("TOOL_LINES", &(tool / 2).max(1).to_string())
        .replace("PACE", &pace.to_string())
        .replace("BLOCKS", &BLOCKS.to_string())
        .replace("DELTAS", &DELTAS.to_string());
    fs::write(&provider, script).unwrap();
    fs::set_permissions(&provider, fs::Permissions::from_mode(0o700)).unwrap();
    let ids: Vec<i64> = {
        let store = Store::open_vorkspace(&paths.database()).unwrap();
        let project = paths.project();
        (0..SESSIONS)
            .map(|_| store.create("codex", project.to_str().unwrap()).unwrap().id)
            .collect()
    };
    let _stop = StopRunner(&paths);
    for role in ["first", "second"] {
        println!("{role} app process");
        assert!(paths.role(role).status().unwrap().success(), "{role} app");
    }
    check(&paths, &ids);
    if with_decisions() {
        for index in 0..2 {
            let sender = fs::read_to_string(paths.0.join(format!("request-{index}"))).unwrap();
            let receiver =
                fs::read_to_string(paths.0.join(format!("request-{index}-answered"))).unwrap();
            assert_eq!(
                sender, receiver,
                "a different provider answered request {index}"
            );
        }
        println!("Both replies reached the original provider with the expected content.");
    }
    let runner = paths.runner();
    let deadline = Instant::now() + Duration::from_secs(10);
    while usage(runner).is_some() {
        assert!(Instant::now() < deadline, "an idle runner must exit");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !provider_running(&provider),
        "a provider process outlived its turn"
    );
}

fn provider_running(provider: &Path) -> bool {
    let found = Command::new("pgrep").arg("-f").arg(provider).output();
    !found.unwrap().stdout.is_empty()
}
