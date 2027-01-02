use super::*;
fn protocol(kind: Kind) -> Protocol {
    let mut p = Protocol::new(Request {
        kind,
        binary: "unused".into(),
        cwd: "/tmp".into(),
        prompt: "hello".into(),
        provider_id: Some("thread".into()),
        model: None,
        settings: Default::default(),
    });
    p.active_turn = Some("turn".into());
    p.input_ready = true;
    p.claude_prompt_sent = true;
    p
}
#[test]
fn codex_keeps_messages_until_ack_and_rejection_does_not_end_the_turn() {
    let mut p = protocol(Kind::Codex);
    let message = LiveInput {
        id: "one".into(),
        text: "new direction 🙂".into(),
        ..Default::default()
    };
    let mut out = Vec::new();
    p.send_input(message.clone(), &mut out, &AtomicBool::new(false), |_| {
        Ok(())
    })
    .unwrap();
    let wire: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(wire["method"], "turn/steer");
    assert_eq!(wire["params"]["expectedTurnId"], "turn");
    assert_eq!(wire["params"]["clientUserMessageId"], "one");
    assert_eq!(wire["params"]["input"][0]["text"], message.text);
    let events = p
        .frame(
            json!({"id":wire["id"],"error":{"message":"turn is closing"}}),
            &mut out,
        )
        .unwrap();
    assert!(
        matches!(&events[0], Event::InputFailed { id, error, uncertain:false } if id == "one" && error == "turn is closing")
    );
    assert!(!p.done);
    out.clear();
    p.send_input(message.clone(), &mut out, &AtomicBool::new(false), |_| {
        Ok(())
    })
    .unwrap();
    let retry: Value = serde_json::from_slice(&out).unwrap();
    assert_ne!(retry["id"], wire["id"]);
    assert!(p
        .frame(json!({"id":wire["id"],"result":{}}), &mut out)
        .unwrap()
        .is_empty());
    assert_eq!(
        p.frame(
            json!({"id":retry["id"],"result":{"turnId":"turn"}}),
            &mut out
        )
        .unwrap(),
        vec![Event::InputAccepted(message)]
    );
}
#[test]
fn claude_and_omp_use_their_existing_stream_protocols() {
    for kind in [Kind::Claude, Kind::Omp] {
        let mut p = protocol(kind);
        let mut out = Vec::new();
        let message = LiveInput {
            id: "two".into(),
            text: "follow up".into(),
            ..Default::default()
        };
        p.send_input(message.clone(), &mut out, &AtomicBool::new(false), |_| {
            Ok(())
        })
        .unwrap();
        let wire: Value = serde_json::from_slice(&out).unwrap();
        if kind == Kind::Claude {
            assert_eq!(wire["type"], "user");
            let ack =
                json!({"type":"command_lifecycle","command_uuid":wire["uuid"],"state":"started"});
            assert_eq!(
                p.frame(ack, &mut out).unwrap(),
                vec![Event::InputAccepted(message)]
            );
            let replay = json!({"type":"user","uuid":wire["uuid"],"isReplay":true});
            assert!(p.frame(replay.clone(), &mut out).unwrap().is_empty());
            let second = LiveInput {
                id: "three".into(),
                text: "next".into(),
                ..Default::default()
            };
            let mut frame = Vec::new();
            p.send_input(second.clone(), &mut frame, &AtomicBool::new(false), |_| {
                Ok(())
            })
            .unwrap();
            let frame: Value = serde_json::from_slice(&frame).unwrap();
            assert!(p.frame(replay, &mut out).unwrap().is_empty());
            assert_eq!(
                p.frame(
                    json!({"type":"user","uuid":frame["uuid"],"isReplay":true}),
                    &mut out
                )
                .unwrap(),
                vec![Event::InputAccepted(second)]
            );
        } else {
            assert_eq!(wire["type"], "prompt");
            assert_eq!(wire["streamingBehavior"], "steer");
            assert_eq!(
                p.frame(
                    json!({"type":"response","command":"prompt","id":wire["id"],"success":true}),
                    &mut out
                )
                .unwrap(),
                vec![Event::InputDuringReply(message)]
            );
        }
    }
}

#[test]
fn running_process_waits_for_turn_readiness_and_streams_after_live_input() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let binary = temp.path().join("provider");
    std::fs::write(&binary, r##"#!/usr/bin/env python3
import json, sys

def send(value):
    print(json.dumps(value), flush=True)

for line in sys.stdin:
    frame = json.loads(line)
    method = frame.get('method')
    if method == 'initialize':
        send({'id': frame['id'], 'result': {}})
    elif method == 'thread/start':
        send({'id': frame['id'], 'result': {'thread': {'id': 'thread'}}})
    elif method == 'turn/start':
        send({'id': frame['id'], 'result': {'turn': {'id': 'turn'}}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'before', 'delta': 'Before'}})
    elif method == 'turn/steer':
        send({'id': frame['id'], 'result': {'turnId':'turn'}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'after', 'delta': 'After'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
"##).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (controls, receive) = mpsc::channel();
    let mut delivered = false;
    let mut output = String::new();
    run_with_controls(
        Request {
            kind: Kind::Codex,
            binary,
            cwd: temp.path().into(),
            prompt: "hello".into(),
            provider_id: None,
            model: None,
            settings: Default::default(),
        },
        Arc::new(AtomicBool::new(false)),
        Some(receive),
        |events| {
            for event in events {
                match event {
                    Event::Ready => controls
                        .send(Control {
                            id: "test".into(),
                            decision: Decision::Send(LiveInput {
                                id: "test".into(),
                                text: "new direction".into(),
                                ..Default::default()
                            }),
                        })
                        .unwrap(),
                    Event::InputAccepted(message) => {
                        assert_eq!(message.id, "test");
                        delivered = true;
                    }
                    Event::Text(text) => {
                        if text == "After" {
                            assert!(
                                delivered,
                                "the accepted user message must precede its response"
                            );
                        }
                        output.push_str(&text);
                    }
                    _ => {}
                }
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(delivered);
    assert_eq!(output, "BeforeAfter");
}

#[test]
fn claude_live_input_retires_a_background_suggestion_only_after_sending() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    p.claude_inputs.sent("original".into(), false);
    p.claude_background.insert("working".into());
    p.frame(
        json!({"type":"result","subtype":"success","user_message_uuid":"original","result":"First"}),
        &mut out,
    )
    .unwrap();
    p.frame(
        json!({"type":"prompt_suggestion","session_id":"thread","suggestion":"Check the footer"}),
        &mut out,
    )
    .unwrap();
    assert!(!p.done);
    let message = LiveInput {
        id: "later".into(),
        text: "Now check the footer".into(),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let rejected = p.send_input(message.clone(), &mut out, &cancel, |_| {
        Err("Rejected".into())
    });
    assert!(rejected.is_err());
    assert_eq!(p.claude_suggestion.as_deref(), Some("Check the footer"));

    out.clear();
    p.send_input(message, &mut out, &cancel, |_| Ok(()))
        .unwrap();
    let wire: Value = serde_json::from_slice(&out).unwrap();
    p.claude_background.clear();
    p.frame(
        json!({"type":"result","subtype":"success","user_message_uuid":wire["uuid"],"result":"Checked"}),
        &mut out,
    )
    .unwrap();
    assert!(p.done);
    assert_eq!(p.claude_suggestion, None);
    p.observe_claude_suggestion(
        &json!({"type":"prompt_suggestion","session_id":"thread","suggestion":"Run the tests"}),
    );
    assert_eq!(p.claude_suggestion.as_deref(), Some("Run the tests"));
}

#[test]
fn claude_suggests_only_after_a_successfully_sent_human_input_in_this_chat() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    let cancel = AtomicBool::new(false);
    p.claude_background.insert("background".into());
    let hint =
        json!({"type":"prompt_suggestion","session_id":"thread","suggestion":"Check the fix"});
    for (id, internal) in [("human", false), ("peer", true), ("human-again", false)] {
        let message = LiveInput {
            id: id.into(),
            text: "Check the build".into(),
            internal,
            ..Default::default()
        };
        out.clear();
        p.send_input(message, &mut out, &cancel, |_| Ok(()))
            .unwrap();
        let wire: Value = serde_json::from_slice(&out).unwrap();
        p.frame(
            json!({"type":"result","subtype":"success","user_message_uuid":wire["uuid"],"result":"Ready"}),
            &mut out,
        ).unwrap();
        let rejected = LiveInput {
            id: "refused".into(),
            text: "Not admitted".into(),
            internal: !internal,
            ..Default::default()
        };
        assert!(p
            .send_input(rejected, &mut out, &cancel, |_| Err("Rejected".into()))
            .is_err());
        p.observe_claude_suggestion(&hint);
        assert_eq!(
            p.claude_suggestion.as_deref(),
            (!internal).then_some("Check the fix")
        );
    }
    p.request.provider_id = None;
    p.claude_suggestion = None;
    p.observe_claude_suggestion(&json!({"type":"prompt_suggestion","suggestion":"Unbound"}));
    assert_eq!(p.claude_suggestion, None);
}

#[test]
fn claude_waits_for_the_exact_live_message_across_intermediate_and_duplicate_results() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    p.claude_inputs.sent("original".to_string(), false);
    let message = LiveInput {
        id: "later".into(),
        text: "Now check the footer".into(),
        ..Default::default()
    };
    p.send_input(message.clone(), &mut out, &AtomicBool::new(false), |_| {
        Ok(())
    })
    .unwrap();
    let wire: Value = serde_json::from_slice(&out).unwrap();
    let first = json!({"type":"result","subtype":"success","user_message_uuid":"original","result":"First"});
    for _ in 0..2 {
        let events = p.frame(first.clone(), &mut out).unwrap();
        p.frame(
            json!({"type":"prompt_suggestion","session_id":"thread","suggestion":"Stale"}),
            &mut out,
        )
        .unwrap();
        assert_eq!(p.claude_suggestion, None);
        assert!(!events
            .iter()
            .any(|e| matches!(e, Event::Done | Event::InputAccepted(_))));
        assert!(!p.done);
    }
    let events=p.frame(json!({"type":"result","subtype":"success","user_message_uuids":[wire["uuid"]],"result":"Second"}),&mut out).unwrap();
    assert!(events.contains(&Event::InputAccepted(message)));
    assert!(events.contains(&Event::Done));
}

#[test]
fn a_silent_claude_follow_up_does_not_abort_or_pin_the_original_turn() {
    for answered_first in [true, false] {
        let mut p = protocol(Kind::Claude);
        let mut out = Vec::new();
        p.claude_inputs.sent("first".into(), false);
        p.send_input(
            LiveInput {
                id: "later".into(),
                text: "follow up".into(),
                ..Default::default()
            },
            &mut out,
            &AtomicBool::new(false),
            |_| Ok(()),
        )
        .unwrap();
        let answer = json!({"type":"result","user_message_uuid":"first","result":"Done"});
        if answered_first {
            p.frame(answer.clone(), &mut out).unwrap();
            p.lifecycle_tick(Instant::now(), &mut out).unwrap();
            assert!(!p.done);
        }
        p.pending_input.as_mut().unwrap().sent -= Duration::from_secs(31);
        assert!(
            matches!(p.expire_input(), Some(Event::InputFailed { id, uncertain: true, .. }) if id == "later")
        );
        p.lifecycle_tick(Instant::now(), &mut out).unwrap();
        assert_eq!(p.done, answered_first);
        if !answered_first {
            p.frame(answer, &mut out).unwrap();
            assert!(p.done);
        }
    }
}

#[test]
fn stop_during_input_admission_prevents_the_write() {
    let mut p = protocol(Kind::Codex);
    let mut out = Vec::new();
    let stop = AtomicBool::new(false);
    let message = LiveInput {
        id: "one".into(),
        text: "Pause here".into(),
        ..Default::default()
    };
    assert!(p
        .send_input(message, &mut out, &stop, |_| {
            stop.store(true, Ordering::Release);
            Ok(())
        })
        .is_err());
    assert!(out.is_empty());
}

#[test]
fn codex_exit_keeps_the_reason_without_startup_trace_noise() {
    let noise = r#"{"level":"WARN","fields":{"message":"MCP server startup failed","server_name":"unused"}}"#;
    let failure = r#"{"level":"ERROR","fields":{"message":"Cannot read settings","error":"permission denied","file":"private-path"}}"#;
    let plain = "Choose a different configuration.";
    let summary = "Codex exited before completing the turn.";
    assert_eq!(codex::exit_message(noise), summary);
    assert_eq!(
        codex::exit_message(&format!("{noise}\n{failure}\n{failure}\n{plain}\n{noise}")),
        format!("{summary}\nCannot read settings — permission denied\n{plain}")
    );
    assert!(codex::exit_message(&"🦀".repeat(1000)).chars().count() < 850);
}

#[test]
fn provider_exit_or_stop_is_bounded_even_with_inherited_pipes_or_a_partial_write() {
    use std::os::unix::fs::PermissionsExt;
    for case in ["interrupt", "stall-write", "exit"] {
        let blocked_write = case == "stall-write";
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("codex-fixture");
        std::fs::write(
            &binary,
            r##"#!/usr/bin/env python3
import json, os, pathlib, subprocess, sys, time
def independent_tool():
    # A tool in its own session can hold both output pipes after the CLI dies.
    subprocess.Popen(["/bin/sleep", "4"], stdin=subprocess.DEVNULL, start_new_session=True)
def send(frame):
    print(json.dumps(frame), flush=True)
for line in sys.stdin:
    frame=json.loads(line)
    req=frame.get('method')
    if req=="initialize":
        send({"id":frame["id"],"result":{}})
    elif req=="thread/start":
        send({"id":frame["id"],"result":{"thread":{"id":"thread"}}})
    elif req=="turn/start":
        pathlib.Path('pid').write_text(str(os.getpid()))
        send({"id":frame["id"],"result":{"turn":{"id":"turn"}}})
        if pathlib.Path('exit').exists():
            print(json.dumps({"level":"WARN","fields":{"message":"optional service offline"}}), file=sys.stderr)
            print("Failed to save the thread", file=sys.stderr, flush=True)
            independent_tool()
            break
        if pathlib.Path('stall-write').exists():
            sys.stdin.read(1)
            pathlib.Path('partial').touch()
            time.sleep(12)
    elif req=="turn/interrupt":
        independent_tool()
        pathlib.Path('interrupted').touch()
        time.sleep(12)
"##,
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(dir.path().join(case), "").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let root = dir.path().to_owned();
        let (tx, rx) = mpsc::channel();
        let (ready, events) = mpsc::channel();
        let worker = thread::spawn(move || {
            run_with_controls(
                Request {
                    kind: Kind::Codex,
                    binary,
                    cwd: root,
                    prompt: "first".into(),
                    provider_id: None,
                    model: None,
                    settings: Default::default(),
                },
                flag,
                Some(rx),
                |batch| {
                    if batch.contains(&Event::Ready) {
                        ready.send(()).unwrap();
                    }
                    Ok(())
                },
            )
        });
        events.recv_timeout(Duration::from_secs(5)).unwrap();
        if blocked_write {
            let message = LiveInput {
                id: "large".into(),
                text: "m".repeat(512 * 1024),
                ..Default::default()
            };
            tx.send(Control {
                id: message.id.clone(),
                decision: Decision::Send(message),
            })
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !dir.path().join("partial").exists() {
                assert!(
                    Instant::now() < deadline,
                    "fixture never received a partial message"
                );
                thread::sleep(Duration::from_millis(5));
            }
        }
        let start = Instant::now();
        if case != "exit" {
            cancel.store(true, Ordering::Release);
        }
        let error = worker.join().unwrap().unwrap_err();
        if case == "exit" {
            assert!(error.contains("exited before completing"), "{error}");
            assert!(error.contains("Failed to save the thread"), "{error}");
            assert!(!error.contains("optional service"), "{error}");
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{case} blocked until {:?}",
            start.elapsed()
        );
        assert_eq!(dir.path().join("interrupted").exists(), case == "interrupt");
        let pid = std::fs::read_to_string(dir.path().join("pid"))
            .unwrap()
            .parse::<i32>()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
