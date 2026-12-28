//! Ignored, inert provider lifecycle measurements. See the external reproduction manifest.
use super::*;
use std::collections::VecDeque;
use std::sync::{Barrier, Condvar, Mutex};

const CAP: usize = 4;
const TTL: Duration = Duration::from_millis(150);

struct Kept {
    conversation: usize,
    key: Value,
    used: Instant,
    wire: transport::Wire,
}

#[derive(Default)]
struct PoolState {
    active: usize,
    idle: VecDeque<Kept>,
    peak: usize,
    invalidated: usize,
}
struct Pool {
    warm: bool,
    state: Mutex<PoolState>,
    changed: Condvar,
}
impl Pool {
    fn new(warm: bool) -> Self {
        Self {
            warm,
            state: Mutex::new(PoolState::default()),
            changed: Condvar::new(),
        }
    }
    fn take(&self, conversation: usize, key: &Value) -> Option<Kept> {
        let mut state = self.state.lock().unwrap();
        while state.active == CAP {
            state = self.changed.wait(state).unwrap();
        }
        let mut retired = Vec::new();
        let mut found = None;
        let mut remaining = VecDeque::new();
        while let Some(mut kept) = state.idle.pop_front() {
            let expired = kept.used.elapsed() >= TTL;
            let incompatible = kept.conversation == conversation && kept.key != *key;
            let dead = kept.wire.child.try_wait().unwrap().is_some();
            let late_output = kept.wire.recv_timeout(Duration::ZERO).is_ok();
            if expired || incompatible || dead || late_output {
                state.invalidated += 1;
                retired.push(kept);
            } else if kept.conversation == conversation {
                found = Some(kept);
            } else {
                remaining.push_back(kept);
            }
        }
        state.idle = remaining;
        if found.is_none() && state.active + state.idle.len() == CAP {
            retired.push(state.idle.pop_front().unwrap());
        }
        state.active += 1;
        state.peak = state.peak.max(state.active + state.idle.len());
        drop(retired);
        drop(state);
        found
    }
    fn put(&self, kept: Kept, valid: bool) {
        let mut state = self.state.lock().unwrap();
        state.active -= 1;
        let retire = if self.warm && valid {
            state.idle.push_back(kept);
            None
        } else {
            Some(kept)
        };
        drop(retire);
        drop(state);
        self.changed.notify_all();
    }
    fn idle(&self) -> Value {
        let state = self.state.lock().unwrap();
        let pids: Vec<_> = state.idle.iter().map(|kept| kept.wire.child.id()).collect();
        json!({"children": pids.len(), "rss_kib": rss(&pids), "pids": pids})
    }
    fn close(&self) -> (Vec<u32>, usize, usize, f64) {
        let mut state = self.state.lock().unwrap();
        assert_eq!(state.active, 0);
        let entries = std::mem::take(&mut state.idle);
        let pids = entries
            .iter()
            .map(|kept| kept.wire.child.id())
            .collect::<Vec<_>>();
        let (peak, invalidated) = (state.peak, state.invalidated);
        drop(state);
        let start = Instant::now();
        drop(entries);
        (pids, peak, invalidated, ms(start))
    }
}
fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn rss(pids: &[u32]) -> Option<u64> {
    let mut total = 0;
    for pid in pids {
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&info) as i32;
        let read = unsafe {
            libc::proc_pidinfo(
                *pid as i32,
                libc::PROC_PIDTASKINFO,
                0,
                &mut info as *mut _ as *mut _,
                size,
            )
        };
        if read != size {
            return None;
        }
        total += info.pti_resident_size / 1024;
    }
    Some(total)
}
fn eligible(request: &Request) -> bool {
    request.settings.bot.is_none()
        && !crate::shell_env::OPERATOR_ENV
            .iter()
            .any(|name| request.settings.environment.contains_key(*name))
}
fn key(request: &Request) -> Value {
    let binary = std::fs::metadata(&request.binary).unwrap();
    json!({"kind":request.kind.id(), "binary":request.binary, "binary_size":binary.len(),
        "binary_modified":format!("{:?}",binary.modified().unwrap()), "cwd":request.cwd,
        "model":request.model, "provider_id":request.provider_id, "settings":request.settings, "environment":request.settings.environment})
}
fn request(
    fixture: &std::path::Path,
    cwd: &std::path::Path,
    trace: &std::path::Path,
    conversation: usize,
    turn: usize,
    boot: usize,
) -> Request {
    Request {
        kind: Kind::Codex,
        binary: fixture.into(),
        cwd: cwd.into(),
        prompt: format!("conversation-{conversation}-turn-{turn}"),
        provider_id: Some(format!("fixture-conversation-{conversation}")),
        model: Some("fixture".into()),
        settings: Settings {
            access: AccessMode::ReadOnly,
            environment: HashMap::from([
                (
                    "REUSE_FIXTURE_TRACE".into(),
                    trace.to_string_lossy().into_owned(),
                ),
                ("REUSE_FIXTURE_BOOT_MS".into(), boot.to_string()),
                ("REUSE_FIXTURE_MIB".into(), "16".into()),
            ]),
            ..Default::default()
        },
    }
}
fn spawn(request: &Request) -> transport::Wire {
    let mut command = provider_command(request, None, false, false, None).unwrap();
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
        .envs(&request.settings.environment);
    for name in ["HOME", "TMPDIR"] {
        command.env(name, std::env::var_os(name).unwrap());
    }
    transport::Wire::spawn(&mut command, request).unwrap()
}
fn exercise(pool: &Pool, request: Request, conversation: usize, cancel_on_accept: bool) -> Value {
    assert!(eligible(&request));
    let start = Instant::now();
    let fingerprint = key(&request);
    let held = pool.take(conversation, &fingerprint);
    let admission = ms(start);
    let hit = held.is_some();
    let mut wire = held
        .map(|kept| kept.wire)
        .unwrap_or_else(|| spawn(&request));
    let spawned = ms(start);
    let pid = wire.child.id();
    let cancel = Arc::new(AtomicBool::new(false));
    wire.stdin.cancel = Some(cancel.clone());
    let launch_stop = (request.prompt == "STOP-LAUNCH").then(|| {
        let cancel = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancel.store(true, Ordering::Release);
        })
    });
    let mut protocol = Protocol::new(request.clone());
    if hit {
        protocol.initialized = true;
        protocol
            .codex_frame(json!({"id":1,"result":{}}), Vec::new(), &mut wire.stdin)
            .unwrap();
    }
    let mut batch = Batch::default();
    let (mut claim, mut written, mut accepted, mut first, mut stop) =
        (None, None, None, None, None);
    let mut text = String::new();
    let mut done = false;
    let controls = None;
    let mut publish = |step: SessionStep<'_>| -> Result<(), String> {
        match step {
            SessionStep::Claim => claim = Some(ms(start)),
            SessionStep::Written => written = Some(ms(start)),
            SessionStep::Prompt(..) => {
                accepted = Some(ms(start));
                if cancel_on_accept {
                    stop = Some(Instant::now());
                    cancel.store(true, Ordering::Release);
                }
            }
            SessionStep::Events(events) => {
                for event in events {
                    match event {
                        Event::Text(delta) => {
                            first.get_or_insert(ms(start));
                            text.push_str(&delta);
                        }
                        Event::Done => done = true,
                        _ => (),
                    }
                }
            }
            _ => (),
        }
        Ok(())
    };
    let mut operation = RunningOperation {
        wire: &mut wire,
        pending: &mut batch,
        cancel: &cancel,
        controls: &controls,
        emit: &mut publish,
        claude_resume_id: None,
    };
    let result = (if hit {
        Ok(())
    } else {
        operation.startup(&mut protocol)
    })
    .and_then(|()| operation.run(&mut protocol));
    let result = operation.finish(&mut protocol, result);
    let completed = ms(start);
    let stop_ms = stop.map(ms);
    let valid = result.is_ok()
        && protocol.done
        && protocol.approvals.is_empty()
        && protocol.questions.is_empty()
        && protocol.pending_input.is_none();
    let error = result.as_ref().err().cloned();
    if valid {
        assert_eq!(text, request.prompt);
        assert!(done);
    }
    pool.put(
        Kept {
            conversation,
            key: fingerprint,
            used: Instant::now(),
            wire,
        },
        valid,
    );
    if let Some(stopper) = launch_stop {
        stopper.join().unwrap();
    }
    let settled = ms(start);
    json!({"conversation":conversation,"prompt":request.prompt,"reused":hit,"pid":pid,"admission_ms":admission,"spawn_ready_ms":spawned,
        "claim_ms":claim,"written_ms":written,"accepted_ms":accepted,"first_text_ms":first,
        "completed_ms":completed,"settled_ms":settled,"cleanup_ms":settled-completed,"stop_ms":stop_ms,"done":done,"error":error,"text":text})
}

#[test]
#[ignore = "explicit inert provider-reuse experiment; requires external fixture/output paths and isolated HOME"]
fn provider_reuse_measurements() {
    let fixture = PathBuf::from(std::env::var_os("VORKSPACE_PROVIDER_REUSE_FIXTURE").unwrap());
    let output = PathBuf::from(std::env::var_os("VORKSPACE_PROVIDER_REUSE_OUTPUT").unwrap());
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.to_string_lossy().contains("vorkspace-provider-reuse-"));
    let root = tempfile::tempdir().unwrap();
    let trace = root.path().join("trace");
    std::fs::create_dir(&trace).unwrap();
    let mut scenarios = Vec::new();
    for trial in 0..3 {
        for boot in [0, 80] {
            for conversations in [1, 4, 8] {
                let modes = if trial % 2 == 0 {
                    [false, true]
                } else {
                    [true, false]
                };
                for warm in modes {
                    let pool = Arc::new(Pool::new(warm));
                    let mut turns = Vec::new();
                    let mut idle = Vec::new();
                    for wave in 0..6 {
                        let barrier = Arc::new(Barrier::new(conversations));
                        let threads: Vec<_> = (0..conversations)
                            .map(|conversation| {
                                let pool = pool.clone();
                                let barrier = barrier.clone();
                                let request = request(
                                    &fixture,
                                    root.path(),
                                    &trace,
                                    conversation,
                                    wave,
                                    boot,
                                );
                                thread::spawn(move || {
                                    barrier.wait();
                                    let value = exercise(&pool, request, conversation, false);
                                    assert!(value["error"].is_null(), "{value}");
                                    value
                                })
                            })
                            .collect();
                        for handle in threads {
                            turns.push(handle.join().unwrap());
                        }
                        idle.push(pool.idle());
                        thread::sleep(Duration::from_millis(10));
                    }
                    let (pids, peak, invalidated, close_ms) = pool.close();
                    assert!(peak <= CAP);
                    for pid in &pids {
                        assert_eq!(unsafe { libc::kill(*pid as i32, 0) }, -1);
                    }
                    scenarios.push(json!({"trial":trial,"boot_ms":boot,"conversations":conversations,"warm":warm,"cap":CAP,"ttl_ms":TTL.as_millis(),
                        "turns":turns,"idle":idle,"peak_reserved_children":peak,"invalidated":invalidated,"shutdown_ms":close_ms,"leftover_children":0}));
                }
            }
        }
    }
    let mut transitions = Vec::new();
    for case in [
        "idle-death",
        "late-output",
        "uncertain-effect",
        "stop-active",
        "stop-launch",
        "expiry",
        "configuration",
    ] {
        let pool = Pool::new(true);
        let mut first = request(
            &fixture,
            root.path(),
            &trace,
            90,
            0,
            if case == "stop-launch" { 80 } else { 0 },
        );
        if case == "late-output" {
            first.prompt = "LATE".into();
        }
        if case == "uncertain-effect" {
            first.prompt = "UNKNOWN".into();
        }
        if case == "stop-active" {
            first.prompt = "STOP".into();
        }
        if case == "stop-launch" {
            first.prompt = "STOP-LAUNCH".into();
        }
        let a = exercise(&pool, first, 90, case == "stop-active");
        if case == "idle-death" {
            assert_eq!(
                unsafe { libc::kill(a["pid"].as_u64().unwrap() as i32, libc::SIGKILL) },
                0
            );
            thread::sleep(Duration::from_millis(20));
        }
        if case == "late-output" {
            thread::sleep(Duration::from_millis(35));
        }
        if case == "expiry" {
            thread::sleep(TTL + Duration::from_millis(20));
        }
        let mut next = request(&fixture, root.path(), &trace, 90, 1, 0);
        if case == "configuration" {
            next.model = Some("changed-fixture-model".into());
        }
        let b = exercise(&pool, next, 90, false);
        assert_eq!(b["reused"], false, "{case}");
        assert!(b["error"].is_null(), "{case}: {b}");
        assert!(!b["text"].as_str().unwrap().contains("STALE"));
        if case == "uncertain-effect" {
            assert!(a["written_ms"].is_number());
            assert!(a["accepted_ms"].is_null());
            assert!(a["error"].is_string());
        }
        if case == "stop-active" || case == "stop-launch" {
            assert_eq!(a["error"], "Stopped");
        }
        if case == "stop-launch" {
            assert!(a["written_ms"].is_null());
        }
        let (_, _, invalidated, close_ms) = pool.close();
        transitions.push(json!({"case":case,"first":a,"next":b,"invalidated":invalidated,"shutdown_ms":close_ms}));
    }
    let base = request(&fixture, root.path(), &trace, 100, 0, 0);
    let original = key(&base);
    let mut changes = Vec::new();
    for change in [
        "cwd",
        "model",
        "access",
        "environment",
        "native-session",
        "settings-revision",
    ] {
        let mut changed = base.clone();
        match change {
            "cwd" => changed.cwd = root.path().join("different"),
            "model" => changed.model = Some("different".into()),
            "access" => changed.settings.access = AccessMode::Supervised,
            "native-session" => changed.provider_id = Some("replacement-session".into()),
            "settings-revision" => changed.settings.revision += 1,
            "environment" => {
                changed
                    .settings
                    .environment
                    .insert("ACCOUNT_REVISION".into(), "changed".into());
            }
            _ => unreachable!(),
        }
        assert_ne!(key(&changed), original);
        changes.push(change);
    }
    let mut authority = base.clone();
    authority
        .settings
        .environment
        .insert("VORKSPACE_APP_TOKEN".into(), "inert-test-value".into());
    assert!(!eligible(&authority));
    let starts = std::fs::read_dir(&trace).unwrap().count();
    let mut effects = Vec::new();
    let mut pids = Vec::new();
    for file in std::fs::read_dir(&trace).unwrap() {
        for line in std::fs::read_to_string(file.unwrap().path())
            .unwrap()
            .lines()
        {
            let value: Value = serde_json::from_str(line).unwrap();
            if value["event"] == "effect" {
                effects.push(value["text"].clone());
            }
            if value["event"] == "spawn" {
                pids.push(value["pid"].as_u64().unwrap() as u32);
            }
        }
    }
    assert_eq!(effects.iter().filter(|text| **text == "UNKNOWN").count(), 1);
    for pid in &pids {
        assert_eq!(unsafe { libc::kill(*pid as i32, 0) }, -1, "leftover {pid}");
    }
    let result = json!({"schema":1,"synthetic":true,"fixture_boot_ms":[0,80],"fixture_resident_mib":16,"fixture_resume_ms":5,"fixture_first_text_ms":5,"fixture_tail_ms":5,
        "cold_path":"production provider_command, Wire, Protocol, RunningOperation startup/run/finish/drop",
        "warm_path":"test-only bounded per-conversation Wire retention; fresh Protocol; skip repeat initialize and resume using existing codex_frame; same RunningOperation run/finish",
        "trials":3,"waves":6,"cap":CAP,"ttl_ms":TTL.as_millis(),"scenarios":scenarios,"transitions":transitions,"invalidation_keys_checked":changes,
        "operator_authority_rejected":true,"uncertain_effect_count":1,"child_starts":starts,"effects":effects.len(),"leftover_children":0});
    std::fs::write(output, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
}
