use super::*;
use std::os::unix::fs::PermissionsExt;
use vorkspace_core::{agent::Decision, agent::LiveInput};

#[test]
fn startup_failure_leaves_the_draft_and_attachments_intact() {
    let root = tempfile::tempdir().unwrap();
    let db = Store::test(&root.path().join("sessions.db")).unwrap();
    let summary = db.create("codex", root.path().to_str().unwrap()).unwrap();
    db.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    let attachment = root.path().join("brief.txt");
    std::fs::write(&attachment, "Review").unwrap();
    let draft = serde_json::json!({"text":"Check this","cwd":summary.cwd,"attachments":[{"path":attachment}],"selectionStart":0,"selectionEnd":0});
    let origin = vorkspace_core::session::new_id();
    db.save_composer_draft(id, &origin, &draft).unwrap();
    let store = Arc::new(Mutex::new(db));
    let (updates, receive) = async_channel::bounded(32);
    let (_control, controls) = std::sync::mpsc::channel();
    run_turn_using(
        TurnInput {
            compact: false,
            message_id: origin.clone(),
            summary,
            prompt: "Check this".into(),
            settings: Settings {
                attachments: vec![attachment],
                ..Default::default()
            },
        },
        controls,
        store.clone(),
        Arc::new(AtomicBool::new(false)),
        updates,
        |_| Some("/usr/bin/false".into()),
    );
    let update = std::iter::from_fn(|| receive.try_recv().ok())
        .last()
        .unwrap();
    assert!(update.finished());
    assert_eq!(update.settlement().unwrap().outcome, TurnOutcome::Failed);
    assert!(
        !update.status.is_empty() && update.status != "Ready",
        "{}",
        update.status
    );
    let db = locked(&store).unwrap();
    assert!(db.load(id).unwrap().rows.is_empty());
    assert!(db.session(id).unwrap().unwrap().has_default_title());
    assert_eq!(db.composer_draft(id).unwrap().unwrap().payload, draft);
    assert_eq!(
        db.local_submissions(id).unwrap()[0].outcome.as_deref(),
        Some("failed")
    );
}

#[test]
fn accepted_input_publishes_its_working_receipt_before_provider_output() {
    let fixture = tempfile::tempdir().unwrap();
    let binary = fixture.path().join("mock-provider");
    std::fs::write(
        &binary,
        r#"#!/usr/bin/env python3
import json, os, sys, time
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    value = json.loads(line)
    method = value.get('method')
    if method == 'initialize':
        send({'id': value['id'], 'result': {}})
    elif method == 'thread/start':
        send({'id': value['id'], 'result': {'thread': {'id': 'thread'}}})
    elif method == 'turn/start':
        send({'id': value['id'], 'result': {'turn': {'id': 'turn'}}})
        send({'method': 'item/started', 'params': {'item': {'id': 'tool', 'type': 'commandExecution', 'command': 'cargo check', 'status': 'inProgress'}}})
        send({'method': 'item/completed', 'params': {'item': {'id': 'tool', 'type': 'commandExecution', 'command': 'cargo check', 'status': 'completed', 'aggregatedOutput': 'Checked'}}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'before', 'delta': 'Before'}})
    elif method == 'turn/steer':
        send({'id': value['id'], 'result': {'turnId':'turn'}})
        # Keep the provider silent until the UI has received the receipt.
        deadline = time.monotonic() + 4
        while not os.path.exists('receipt-observed'):
            assert time.monotonic() < deadline, 'Working receipt never arrived'
            time.sleep(0.01)
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'after', 'delta': 'After'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
        break
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open_vorkspace(&fixture.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", fixture.path().to_str().unwrap())
        .unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let session = summary.id;
    let text = "Change direction\nwith more detail";
    let draft = serde_json::json!({"cwd":summary.cwd,"text":text,"selectionStart":0,"selectionEnd":0,"attachments":[]});
    let origin = vorkspace_core::session::new_id();
    store.save_composer_draft(session, &origin, &draft).unwrap();
    let message = LiveInput {
        id: origin.clone(),
        text: text.into(),
        ..Default::default()
    };
    let store = Arc::new(Mutex::new(store));
    let worker_store = store.clone();
    let (updates, receive) = async_channel::bounded(64);
    let (controls, control_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        run_turn_using(
            TurnInput {
                compact: false,
                message_id: vorkspace_core::session::new_id(),
                summary,
                prompt: "Start working".into(),
                settings: Settings {
                    turn_model: Some(vorkspace_core::agent::TurnInfo {
                        provider: "codex".into(),
                        model: "Chosen Model".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
            control_rx,
            worker_store,
            Arc::new(AtomicBool::new(false)),
            updates,
            |_| Some(binary),
        );
    });
    let mut receipt_seen = false;
    let mut tool_seen = false;
    let final_status = loop {
        let update = receive
            .recv_blocking()
            .expect("Runtime closed before its final update");
        if update
            .transcript
            .rows()
            .iter()
            .any(|row| row.role == "tool")
            && !receipt_seen
        {
            tool_seen = true;
        }
        if update.turn_ready {
            controls
                .send(Control {
                    id: message.id.clone(),
                    decision: Decision::Send(message.clone()),
                })
                .unwrap();
        }
        if !update.finished()
            && matches!(&update.input_result, Some((id, Ok(()))) if id==&message.id)
        {
            let prompt = update
                .transcript
                .rows()
                .iter()
                .position(Row::is_prompt)
                .unwrap();
            let response = update.transcript.rows().last().unwrap();
            assert_eq!(response.role, "assistant");
            assert!(response.first && response.text.is_empty());
            assert!(prompt < update.transcript.rows().len() - 1);
            let store = locked(&store).unwrap();
            assert!(store.composer_draft(session).unwrap().is_none());
            let receipts = store.local_submissions(session).unwrap();
            assert_eq!(receipts.len(), 2);
            let live = receipts
                .iter()
                .find(|r| r.user_turn_id == message.id)
                .unwrap();
            assert_eq!(live.outcome.as_deref(), Some("completed"));
            assert!(receipts.iter().any(|r| r.phase == "accepted"));
            let saved = store.load(session).unwrap();
            assert_eq!(saved.rows.last().unwrap(), response);
            let turn = saved.rows.len() - 1;
            let turns = store.turn_receipts(session).unwrap();
            assert_eq!(turns[&turn].provider, "codex");
            assert_eq!(turns[&turn].model, "Chosen Model");
            assert!(turns[&turn].duration_ms.is_none());
            receipt_seen = true;
            std::fs::write(fixture.path().join("receipt-observed"), "ready").unwrap();
        }
        if update.finished() {
            break update.status;
        }
    };
    worker.join().unwrap();
    assert_eq!(final_status, "Ready");
    assert!(tool_seen);
    assert!(receipt_seen);
    assert!(
        locked(&store)
            .unwrap()
            .local_submissions(session)
            .unwrap()
            .iter()
            .all(|r| r.outcome.as_deref() == Some("completed"))
    );
    let saved = locked(&store).unwrap().load(session).unwrap();
    let after = saved.rows.iter().find(|row| row.text == "After").unwrap();
    assert_eq!(after.role, "assistant");
    assert_eq!(saved.rows.last(), Some(after));
}

#[test]
fn provider_disconnect_keeps_an_uncertain_receipt_and_blocks_replay_before_spawn() {
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("disconnect-provider");
    std::fs::write(&binary,r#"#!/usr/bin/env python3
import json,sys
for line in sys.stdin:
    value=json.loads(line)
    if value.get('method')=='initialize':
        print(json.dumps({'id':value['id'],'result':{}}),flush=True)
    elif value.get('method')=='thread/start':
        print(json.dumps({'id':value['id'],'result':{'thread':{'id':'disconnect-thread'}}}),flush=True)
    elif value.get('method')=='turn/start':
        open('provider-received','w').write('accepted input')
        break
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open_vorkspace(&directory.path().join("sessions.db")).unwrap();
    let summary = store
        .create("codex", directory.path().to_str().unwrap())
        .unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    let db = Arc::new(Mutex::new(store));
    for retry in [false, true] {
        let (tx, rx) = async_channel::bounded(64);
        let (_controls, control_rx) = std::sync::mpsc::channel();
        let binary = binary.clone();
        let summary = locked(&db).unwrap().session(id).unwrap().unwrap();
        run_turn_using(
            TurnInput {
                compact: false,
                message_id: "stable-prompt".into(),
                summary,
                prompt: "Saved request".into(),
                settings: Settings::default(),
            },
            control_rx,
            db.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
            |_| Some(binary),
        );
        let updates: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(updates.last().unwrap().finished());
        assert!(
            !updates
                .iter()
                .any(|u| matches!(u.transition, TurnTransition::MessageAccepted(_))),
            "a pipe write alone is not a provider acknowledgement"
        );
        if retry {
            assert!(updates.last().unwrap().status.contains("not replayed"));
            assert!(!directory.path().join("provider-received").exists());
        } else {
            assert!(directory.path().join("provider-received").exists());
            std::fs::remove_file(directory.path().join("provider-received")).unwrap();
        }
        let store = locked(&db).unwrap();
        let receipt = store.latest_unconfirmed_submission(id).unwrap().unwrap();
        assert_eq!(receipt.user_turn.unwrap()["text"], "Saved request");
        assert_eq!(store.local_submissions(id).unwrap().len(), 1);
    }
}

#[test]
fn a_live_refusal_after_completion_or_stop_preserves_the_exact_draft() {
    for text in ["finish", "stop", "closed-input"] {
        let root = tempfile::tempdir().unwrap();
        let binary = root.path().join("mock-provider");
        std::fs::write(&binary,r#"#!/usr/bin/env python3
import json, os, pathlib, sys, time
def send(x): print(json.dumps(x),flush=True)
for line in sys.stdin:
    req=json.loads(line)
    method=req['method']
    if method=='initialize':
        send({'id':req['id'],'result':{}})
    elif method=='thread/start':
        send({'id':req['id'],'result':{'thread':{'id':'bound'}}})
    elif method=='turn/start':
        send({'id':req['id'],'result':{'turn':{'id':'turn'}}})
    elif method=='turn/steer':
        live=req['id']
        case=req['params']['input'][0]['text']
        if case!='finish':
            if case=='closed-input':
                os.close(0)
            send({'method':'item/agentMessage/delta','params':{'itemId':'progress','delta':'pending'}})
            if case=='stop':
                continue
            deadline=time.monotonic()+4
            while not pathlib.Path('cancelled').exists():
                assert time.monotonic()<deadline
                time.sleep(.01)
            time.sleep(.08)
            send({'id':live,'error':{'message':'refused'}})
            break
        send({'method':'turn/completed','params':{'turn':{'id':'turn','status':'completed'}}})
        send({'id':live,'error':{'message':'refused'}})
        break
    elif method=='turn/interrupt':
        send({'id':req['id'],'result':{}})
        send({'id':live,'error':{'message':'refused'}})
        break
"#).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let db = Store::test(&root.path().join("test.db")).unwrap();
        let summary = db.create("codex", root.path().to_str().unwrap()).unwrap();
        db.share_for_test(&[&summary.cwd]).unwrap();
        let id = summary.id;
        let draft = serde_json::json!({"cwd":summary.cwd,"text":text,"selectionStart":1,"selectionEnd":2,"attachments":[]});
        let origin = vorkspace_core::session::new_id();
        db.save_composer_draft(id, &origin, &draft).unwrap();
        let store = Arc::new(Mutex::new(db));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let worker_store = store.clone();
        let (tx, rx) = async_channel::bounded(16);
        let (controls, input) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_turn_using(
                TurnInput {
                    compact: false,
                    summary,
                    prompt: "first".into(),
                    message_id: vorkspace_core::session::new_id(),
                    settings: Settings {
                        ..Default::default()
                    },
                },
                input,
                worker_store,
                flag,
                tx,
                |_| Some(binary),
            )
        });
        loop {
            let update = rx.recv_blocking().unwrap();
            if update.turn_ready {
                let msg = LiveInput {
                    id: origin.clone(),
                    text: text.into(),
                    ..Default::default()
                };
                controls
                    .send(Control {
                        id: msg.id.clone(),
                        decision: Decision::Send(msg),
                    })
                    .unwrap();
            }
            if text != "finish"
                && update
                    .transcript
                    .rows()
                    .iter()
                    .any(|row| row.text == "pending")
            {
                cancel.store(true, Ordering::Release);
                std::fs::write(root.path().join("cancelled"), "").unwrap();
            }
            if update.finished() {
                assert_eq!(
                    update.input_result,
                    Some((origin.clone(), Err("refused".into())))
                );
                break;
            }
        }
        worker.join().unwrap();
        let db = locked(&store).unwrap();
        assert_eq!(
            db.session(id).unwrap().unwrap().provider_id.as_deref(),
            Some("bound")
        );
        assert_eq!(db.composer_draft(id).unwrap().unwrap().payload, draft);
        let live = db
            .local_submissions(id)
            .unwrap()
            .into_iter()
            .find(|r| r.user_turn_id == origin.clone())
            .unwrap();
        assert_eq!(live.outcome.as_deref(), Some("failed"));
        assert!(db.latest_unconfirmed_submission(id).unwrap().is_none());
        if text == "stop" {
            let initial = db.local_submissions(id).unwrap().remove(0);
            assert_eq!(initial.outcome.as_deref(), Some("interrupted"));
        }
    }
}
