use super::*;

#[test]
fn an_ordinary_context_flush_preserves_an_independently_replaced_thread() {
    {
        for source_thread in [None, Some("admitted-thread")] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("context.db");
            let open = { Store::test };
            let owner = open(&path).unwrap();
            let id = owner.create("codex", "/fixture").unwrap().id;
            owner
                .save_agent_preferences(id, &Settings::default())
                .unwrap();
            if let Some(thread) = source_thread {
                owner.provider_id(id, thread).unwrap();
            }
            let peer = open(&path).unwrap();
            let database = Arc::new(Mutex::new(owner));
            let now = Instant::now();
            let mut pending = PendingSave::new(now);
            let mut source = locked(&database).unwrap().test_source(id).unwrap();
            let current = vorkspace_core::context::Usage {
                used: 8000,
                window: Some(10000),
            };
            let stale = vorkspace_core::context::Usage {
                used: 9000,
                window: Some(10000),
            };
            peer.provider_id(id, "replacement-thread").unwrap();
            peer.save_context_usage(id, &current).unwrap();
            pending.context_changed();
            pending
                .flush(&database, &source, &Transcript::default(), &stale, now)
                .unwrap();
            assert_eq!(peer.context_usage(id).unwrap(), Some(current));

            source.provider_id = Some("superseded-observation".into());
            pending.context_changed();
            pending
                .flush(&database, &source, &Transcript::default(), &stale, now)
                .unwrap();
            assert_eq!(peer.context_usage(id).unwrap(), Some(current));

            peer.provider_id(id, "current-observation").unwrap();
            source.provider_id = Some("current-observation".into());
            pending.context_changed();
            pending
                .flush(&database, &source, &Transcript::default(), &stale, now)
                .unwrap();
            assert_eq!(peer.context_usage(id).unwrap(), Some(stale));
        }
    }
}

fn conversation() -> (
    Database,
    i64,
    Transcript,
    vorkspace_core::store::TurnHistory,
) {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript.append("Prompt");
    transcript.begin("assistant");
    let mut writer = store.start_turn_history(session.id).unwrap();
    store
        .write_turn_rows(session.id, 0, &transcript.rows, None, &mut writer)
        .unwrap();
    (Arc::new(Mutex::new(store)), session.id, transcript, writer)
}

#[test]
fn token_batches_coalesce_but_final_stop_flush_preserves_all_pending_rows() {
    let (store, id, mut transcript, writer) = conversation();
    let now = Instant::now();
    let mut pending = PendingSave::new(now);
    pending.writer = Some(writer);
    let source = locked(&store).unwrap().test_source(id).unwrap();
    for text in ["One ", "two ", "three"] {
        pending.changed(transcript.append(text));
    }
    assert!(!pending.due(false, now + Duration::from_millis(200)));
    assert!(pending.due(false, now + SAVE_INTERVAL));
    assert!(
        locked(&store).unwrap().load(id).unwrap().rows[1]
            .text
            .is_empty()
    );
    let stopped = transcript.begin("error");
    transcript.append("Stopped");
    pending.changed(stopped);
    pending
        .flush(&store, &source, &transcript, &Default::default(), now)
        .unwrap();
    assert_eq!(
        locked(&store).unwrap().load(id).unwrap().rows,
        transcript.rows
    );
    assert!(!pending.due(true, now));
}

#[test]
fn accepted_live_message_flushes_prior_tokens_and_its_receipt_atomically() {
    let (store, id, mut transcript, writer) = conversation();
    let now = Instant::now();
    let mut pending = PendingSave::new(now);
    pending.writer = Some(writer);
    pending.changed(transcript.append("Still streaming"));
    let from = transcript.begin("user");
    transcript.append("Next");
    let input = locked(&store).unwrap().test_live_input(id, "live");
    pending
        .accept(
            &store,
            id,
            from,
            &transcript,
            vorkspace_core::store::Prompt::LiveInput {
                input: &input,
                receipt: None,
            },
            now,
        )
        .unwrap();
    let store = locked(&store).unwrap();
    assert_eq!(store.load(id).unwrap().rows, transcript.rows);
    let (delivery, _) = store
        .local_submission_by_message(id, "live")
        .unwrap()
        .unwrap();
    assert_eq!(delivery.outcome.as_deref(), Some("completed"));
}

#[test]
fn settled_turn_receipt_persists_without_a_view_and_keeps_newer_picker_settings() {
    let (store, id, transcript, _) = conversation();
    let mut settings = locked(&store)
        .unwrap()
        .agent_preferences(id)
        .unwrap()
        .unwrap();
    settings.revision = 42;
    settings.model = Some("next-turn-model".into());
    locked(&store)
        .unwrap()
        .save_agent_preferences(id, &settings)
        .unwrap();
    let started_at = transcript.rows[0].sent_at.unwrap();
    locked(&store)
        .unwrap()
        .seed_turn(
            id,
            1,
            vorkspace_core::agent::TurnInfo {
                provider: "codex".into(),
                model: "Turn Model".into(),
                model_id: Some("turn-model".into()),
                provider_turn_id: Some("turn-id".into()),
                started_at: Some(started_at),
                duration_ms: Some(9000),
                completed_at: Some(started_at + 9000),
                context_breakdown: Some(Box::new(vorkspace_core::context::Breakdown {
                    categories: vec![vorkspace_core::context::Category {
                        name: "Output".into(),
                        tokens: 5,
                        ..Default::default()
                    }],
                    ..Default::default()
                })),
                billing: vec![],
                habit_output: None,
                metrics: Some(vorkspace_core::agent::TurnMetrics {
                    output_tokens: 5,
                    ..Default::default()
                }),
            },
        )
        .unwrap();
    let store = locked(&store).unwrap();
    let turns = store.turn_receipts(id).unwrap();
    let saved = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(saved.revision, 42);
    assert_eq!(saved.model.as_deref(), Some("next-turn-model"));
    assert_eq!(turns[&1].context_breakdown.as_ref().unwrap().used(), 5);
    assert_eq!(turns[&1].model, "Turn Model");
    assert_eq!(turns[&1].duration_ms, Some(9000));
    assert_eq!(turns[&1].provider_turn_id.as_deref(), Some("turn-id"));
    assert_eq!(store.load(id).unwrap().rows, transcript.rows);
}

#[test]
fn stop_before_dispatch_preserves_the_input_and_earlier_transcript() {
    let (store, id, history, _) = conversation();
    let summary = locked(&store).unwrap().sessions().unwrap().pop().unwrap();
    let (tx, rx) = async_channel::bounded(8);
    let (_control, controls) = std::sync::mpsc::channel();
    run_turn_using(
        TurnInput {
            compact: false,
            message_id: "next".into(),
            summary,
            prompt: "Still pending".into(),
            settings: Settings::default(),
        },
        controls,
        store.clone(),
        Arc::new(AtomicBool::new(true)),
        tx,
        |_| None, // No real CLI lookup or launch, even if cancellation regresses.
    );
    let result = rx.try_recv().unwrap();
    assert!(result.finished());
    assert_eq!(result.status, "Ready");
    assert!(matches!(result.transcript, TranscriptPatch::Unchanged));
    let owner = locked(&store).unwrap();
    assert_eq!(history.rows, owner.load(id).unwrap().rows);
    assert!(owner.local_submissions(id).unwrap().is_empty());
    assert!(rx.try_recv().is_err());
}

#[test]
fn streaming_overlap_preserves_both_writes_the_draft_and_provider_session() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let mut summary = store.create("codex", dir.path().to_str().unwrap()).unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    store.provider_id(id, "fixture-thread").unwrap();
    summary.provider_id = Some("fixture-thread".into());
    let mut history = Transcript::default();
    history.begin("user");
    history.append("Earlier prompt");
    store.write_rows(id, 0, &history.rows).unwrap();
    let store = Arc::new(Mutex::new(store));
    let binary = dir.path().join("provider");
    std::fs::write(&binary, r#"#!/usr/bin/env python3
import json, sys, pathlib, time
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    value = json.loads(line)
    if value.get('id') == 1:
        send({'id': 1, 'result': {}})
    elif value.get('id') == 2:
        send({'id': 2, 'result': {'thread': {'id': 'fixture-thread'}}})
    elif value.get('id') == 3:
        send({'id': 3, 'result': {'turn': {'id': 'active-turn'}}})
        for _ in range(500):
            if pathlib.Path("release").exists(): break
            time.sleep(.01)
        else: raise TimeoutError("competing write did not finish")
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'answer', 'delta': 'Competing model output'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let draft = serde_json::json!({"cwd":"/project","text":"Unsent successor","attachments":[],"selectionStart":0,"selectionEnd":0});
    let (tx, rx) = async_channel::unbounded();
    let (_control, controls) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let worker_store = store.clone();
        scope.spawn(move || {
            run_turn_using(
                TurnInput {
                    compact: false,
                    message_id: vorkspace_core::session::new_id(),
                    summary,
                    prompt: "The competing prompt".into(),
                    settings: Settings::default(),
                },
                controls,
                worker_store,
                Arc::new(AtomicBool::new(false)),
                tx,
                |_| Some(binary),
            )
        });
        let admitted = rx.recv_blocking().unwrap();
        assert_eq!(admitted.transcript.rows()[0].text, "The competing prompt");
        let mut other = Store::open_vorkspace(&path).unwrap();
        let mut winner = other.load(id).unwrap();
        let from = winner.append("Durable other version");
        other.write_rows(id, from, &winner.rows[from..]).unwrap();
        other.save_composer_draft(id, "other", &draft).unwrap();
        // A view can observe the winner without renewing the stale worker.
        assert_eq!(locked(&store).unwrap().load(id).unwrap().rows, winner.rows);
        std::fs::write(dir.path().join("release"), "").unwrap();
    });
    let finished = std::iter::from_fn(|| rx.try_recv().ok())
        .find(|update| update.finished())
        .unwrap();
    let settlement = finished.settlement().unwrap();
    assert!(settlement.refresh_history);
    assert_eq!(
        settlement.outcome,
        TurnOutcome::Completed,
        "{}",
        finished.status
    );
    let reopened = Store::read_vorkspace(&path).unwrap();
    let saved = reopened.load(id).unwrap();
    for text in [
        "The competing prompt",
        "Durable other version",
        "Competing model output",
    ] {
        assert_eq!(
            saved.rows.iter().filter(|row| row.text == text).count(),
            1,
            "{text}"
        );
    }
    assert_eq!(reopened.composer_draft(id).unwrap().unwrap().payload, draft);
    assert_eq!(
        reopened
            .session(id)
            .unwrap()
            .unwrap()
            .provider_id
            .as_deref(),
        Some("fixture-thread")
    );
}
