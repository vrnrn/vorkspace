use super::*;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use vorkspace_core::analytics::Total;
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

#[test]
fn claude_prompt_suggestion_survives_exit_without_becoming_history() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().canonicalize().unwrap();
    let binary = cwd.join("mock-claude");
    std::fs::write(&binary, r#"#!/bin/sh
set -eu
for arg do
    case "$arg" in
        --prompt-suggestions) touch enabled ;;
        --session-id) capture=yes; continue ;;
    esac
    if [ "${capture:-}" = yes ]; then session="$arg"; capture=no; fi
done
read -r init
echo '{"type":"control_response","response":{"request_id":"native-init","subtype":"success"}}'
read -r prompt
echo '{"type":"prompt_suggestion","session_id":"stale","suggestion":"Wrong chat"}'
echo '{"type":"result","result":"All tests passed."}'
read -r context
hint() { printf '{"type":"prompt_suggestion","session_id":"%s","suggestion":"Run lint"}\n' "$session"; }
if [ -f early ]; then hint; fi
echo '{"type":"control_response","response":{"request_id":"native-context","subtype":"error"}}'
if read -r extra; then exit 1; fi
if [ ! -f early ]; then hint; fi
echo '{"type":"prompt_suggestion","session_id":"another","suggestion":"Wrong chat"}'
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let db = Store::test(&cwd.join("sessions.db")).unwrap();
    db.share_for_test(&[cwd.to_str().unwrap()]).unwrap();
    let store = Arc::new(Mutex::new(db));
    for (early, internal) in [(false, false), (true, false), (true, true)] {
        if early {
            std::fs::write(cwd.join("early"), "").unwrap();
        }
        let _ = std::fs::remove_file(cwd.join("enabled"));
        let summary = locked(&store)
            .unwrap()
            .create("claude", cwd.to_str().unwrap())
            .unwrap();
        let id = summary.id;
        let (updates, output) = async_channel::unbounded();
        let (_control, controls) = std::sync::mpsc::channel();
        run_turn_using(
            TurnInput {
                compact: false,
                message_id: vorkspace_core::session::new_id(),
                summary,
                prompt: "Check the build".into(),
                settings: Settings {
                    internal_message: internal,
                    ..Default::default()
                },
            },
            controls,
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            updates,
            |_| Some(binary.clone()),
        );
        let update = std::iter::from_fn(|| output.try_recv().ok())
            .last()
            .unwrap();
        let settled = update.settlement().unwrap();
        assert_eq!(settled.outcome, TurnOutcome::Completed, "{}", update.status);
        assert_eq!(cwd.join("enabled").exists(), !internal);
        assert_eq!(
            settled.prompt_suggestion.as_deref(),
            (!internal).then_some("Run lint")
        );
        let db = locked(&store).unwrap();
        assert_ne!(
            db.session(id).unwrap().unwrap().provider_id.as_deref(),
            Some("stale")
        );
        assert!(db.composer_draft(id).unwrap().is_none());
        let history = db.load(id).unwrap();
        assert_eq!(history.rows.last().unwrap().text, "All tests passed.");
        assert!(history.rows.iter().all(|r| !r.text.contains("Run lint")));
    }
}

fn check_claude_runs(
    root: &std::path::Path,
    resume: bool,
    results: &str,
    expected: &[(u64, u64)],
) -> BTreeMap<String, Total> {
    let path = root.join("sessions.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let cwd = root.canonicalize().unwrap();
    let summary = store.create("claude", cwd.to_str().unwrap()).unwrap();
    let id = summary.id;
    store.share_for_test(&[&summary.cwd]).unwrap();
    if resume {
        store.replace_provider_thread_for_test(id, "existing-claude-thread");
    }
    drop(store);
    let binary = root.join("mock-claude");
    std::fs::write(
        &binary,
        r#"#!/bin/sh
IFS= read -r init || exit 1
echo '{"type":"control_response","response":{"request_id":"native-init","subtype":"success"}}'
IFS= read -r prompt || exit 2
RESULTS
IFS= read -r context || exit 3
echo '{"type":"control_response","response":{"request_id":"native-context","subtype":"error"}}'
# Claude persists cumulative usage only when it can exit normally.
if IFS= read -r unexpected; then exit 5; fi
touch wrote-totals
"#
        .replace("RESULTS", results),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    for &(input, output) in expected {
        let store = Store::open_vorkspace(&path).unwrap();
        let summary = store.session(id).unwrap().unwrap();
        let (updates, receive) = async_channel::unbounded();
        let (_controls, control_rx) = std::sync::mpsc::channel();
        run_turn_using(
            TurnInput {
                compact: false,
                message_id: vorkspace_core::session::new_id(),
                summary,
                prompt: "Check the build".into(),
                settings: Settings::default(),
            },
            control_rx,
            Arc::new(Mutex::new(store)),
            Arc::new(AtomicBool::new(false)),
            updates,
            |_| Some(binary.clone()),
        );
        let mut metrics = None;
        let mut completed = false;
        while let Ok(update) = receive.try_recv() {
            metrics = update.metrics.or(metrics);
            if let Some(settled) = update.settlement() {
                assert_eq!(settled.outcome, TurnOutcome::Completed, "{}", update.status);
                completed = true;
            }
        }
        assert!(completed);
        let metrics = metrics.expect("Claude reported usage for this run");
        assert_eq!(
            (metrics.input_tokens, metrics.output_tokens),
            (input, output)
        );
        let db = Store::open_vorkspace(&path).unwrap();
        let receipts = db.turn_receipts(id).unwrap();
        assert_eq!(
            receipts[receipts.keys().max().unwrap()].metrics,
            Some(metrics)
        );
    }
    let store = Store::open_vorkspace(&path).unwrap();
    let (history, _) = store.usage_history(&Default::default()).unwrap();
    // Combine days so a midnight boundary cannot split a test's charges.
    let mut by_model = BTreeMap::<String, Total>::new();
    for (_, key, total) in history.iter() {
        by_model.entry(key.model.clone()).or_default().merge(total);
    }
    by_model
}

#[test]
fn claude_bills_background_results_and_only_the_increment_after_reopen() {
    let root = tempfile::tempdir().unwrap();
    let results = r#"case " $* " in
*" --resume "*)
test -e wrote-totals || exit 4
echo '{"type":"result","result":"Resumed","usage":{"input_tokens":80,"output_tokens":20},"modelUsage":{"claude-opus-5-6":{"inputTokens":100500,"outputTokens":20100},"claude-sonnet-5-6":{"inputTokens":80,"outputTokens":20}}}'
;;
*)
echo '{"type":"system","subtype":"task_started","task_id":"helper","is_backgrounded":true}'
echo '{"type":"result","result":"Checking","usage":{"input_tokens":100000,"output_tokens":20000},"modelUsage":{"claude-opus-5-6":{"inputTokens":100000,"outputTokens":20000}}}'
echo '{"type":"system","subtype":"task_notification","task_id":"helper","status":"completed"}'
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Verified"}]}}'
echo '{"type":"result","usage":{"input_tokens":500,"output_tokens":100},"modelUsage":{"claude-opus-5-6":{"inputTokens":100500,"outputTokens":20100}}}'
;;
esac"#;
    let totals = check_claude_runs(root.path(), false, results, &[(100_500, 20_100), (80, 20)]);
    assert_eq!(totals.len(), 2);
    let opus = totals["claude-opus-5-6"];
    assert_eq!(opus.tokens, [100500, 0, 0, 20100]);
    assert!((opus.usd() - 0.804).abs() < 1e-10);
    assert_eq!(totals["claude-sonnet-5-6"].tokens, [80, 0, 0, 20]);
}

#[test]
fn claude_resume_without_saved_counters_only_charges_new_work() {
    let root = tempfile::tempdir().unwrap();
    // The CLI already has 1,000 input and 200 output tokens on this thread.
    let results = r#"if test -e wrote-totals; then
echo '{"type":"result","result":"Next","usage":{"input_tokens":5,"output_tokens":4},"modelUsage":{"claude-opus-5-6":{"inputTokens":1015,"outputTokens":210}}}'
else
echo '{"type":"result","result":"Resumed","usage":{"input_tokens":10,"output_tokens":2},"modelUsage":{"claude-opus-5-6":{"inputTokens":1010,"outputTokens":202}}}'
fi"#;
    let totals = check_claude_runs(root.path(), true, results, &[(10, 2), (5, 8)]);
    assert_eq!(totals.len(), 1);
    assert_eq!(totals["claude-opus-5-6"].tokens, [15, 0, 0, 10]);
}

#[test]
fn claude_resume_with_reset_counters_can_match_the_previous_run() {
    let root = tempfile::tempdir().unwrap();
    let result = r#"echo '{"type":"result","result":"Ready","usage":{"input_tokens":10,"output_tokens":2},"modelUsage":{"claude-opus-5-6":{"inputTokens":10,"outputTokens":2}}}'"#;
    let totals = check_claude_runs(root.path(), false, result, &[(10, 2), (10, 2)]);
    assert_eq!(totals.len(), 1);
    assert_eq!(totals["claude-opus-5-6"].tokens, [20, 0, 0, 4]);
}
