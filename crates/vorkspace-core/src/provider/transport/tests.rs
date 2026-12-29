use super::*;

fn scripted_wire(script: &str, budget: frames::Budget) -> Wire {
    let request = Request {
        kind: Kind::Codex,
        binary: "python3".into(),
        cwd: std::env::temp_dir(),
        prompt: String::new(),
        provider_id: None,
        model: None,
        settings: Settings::default(),
    };
    let mut command = Command::new("python3");
    command
        .args(["-u", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::isolate(&mut command);
    Wire::spawn_with_budget(&mut command, &request, budget).unwrap()
}

#[test]
fn overflow_reports_error_and_drop_reaps_provider() {
    let wire = scripted_wire(
        "import os,time; os.write(1,b'x'*1025); time.sleep(60)",
        frames::Budget::with_limits(1024, 2048),
    );
    let pid = wire.child.id();
    let error = wire
        .rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap_err();
    assert!(error.contains("1024 byte limit"));
    drop(wire);
    assert_eq!(
        unsafe { libc::kill(pid as i32, 0) },
        -1,
        "overflow cleanup must reap the provider"
    );
}

#[test]
fn dropping_wire_cancels_a_reader_blocked_on_byte_admission() {
    let budget = frames::Budget::with_limits(1024, 2048);
    // Two full lines consume the budget. The third must wait for a release.
    let wire = scripted_wire(
        "import os,time; os.write(1,(b'x'*1023+b'\\n')*3); time.sleep(60)",
        budget.clone(),
    );
    let pid = wire.child.id();
    budget.await_waiter();
    let (done, completed) = mpsc::channel();
    let cleanup = thread::spawn(move || {
        drop(wire);
        done.send(()).unwrap();
    });
    completed
        .recv_timeout(Duration::from_secs(5))
        .expect("Drop must wake byte admission before joining the reader");
    cleanup.join().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
}
