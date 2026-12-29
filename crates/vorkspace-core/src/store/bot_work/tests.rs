use super::*;
use crate::bot::{Bot, TaskOutcome, TaskResult};

fn setup(store: &Store) -> (Roster, RequestOrigin, i64) {
    let source = store.create("codex", "/project").unwrap().id;
    let worker = store.create("codex", "/project").unwrap().id;
    let mut roster = Roster::default();
    roster.bots.push(Bot {
        session_id: Some(source),
        ..Bot::default()
    });
    roster.save(store).unwrap();
    (
        roster,
        RequestOrigin {
            session: source,
            message_id: "human-message".into(),
        },
        worker,
    )
}

fn task(origin: Option<RequestOrigin>, session: i64, message: &str) -> BotTask {
    BotTask {
        ticket: None,
        queued_prompt: None,
        session,
        request_origin: origin,
        title: "Check build".into(),
        started_at: 1,
        message_id: Some(message.into()),
        peer_request: None,
        peer_hop: 0,
        result: None,
    }
}

fn finish(task: &mut BotTask, boundary: usize) {
    task.result = Some(TaskResult {
        outcome: TaskOutcome::Done,
        finished_at: 2,
        history_revision: None,
        summary: "Build passes".into(),
        end_row: Some(boundary),
        batch: Some("result-batch".into()),
        delivered: false,
    });
}

fn submission(store: &Store, session: i64, message: &str, phase: &str) {
    store.conn.execute("INSERT INTO local_submissions(attempt_id,user_turn_id,session_id,signature,phase,owner_pid,owner_instance,created_at,updated_at) VALUES(?1,?2,?3,'test',?4,1,'test',1,1)",params![format!("attempt-{message}"),message,session,phase]).unwrap();
}

#[test]
fn explicit_work_survives_restart_and_keeps_the_first_result_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = Store::test(&path).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), worker, "first"));
    roster.save(&store).unwrap();
    finish(&mut roster.bots[0].tasks[0], 12);
    roster.save(&store).unwrap();
    roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = true;
    roster.save(&store).unwrap();
    roster.bots[0].tasks[0].message_id = Some("second".into());
    roster.bots[0].tasks[0].result = None;
    roster.save(&store).unwrap();
    drop(store);
    let store = Store::test(&path).unwrap();
    let page = store.bot_request_work(&origin, None, 50).unwrap();
    assert_eq!(page.work.len(), 2);
    let first = page
        .work
        .iter()
        .find(|record| record.id.ends_with("first"))
        .unwrap();
    let BotWorkKind::Task { task } = &first.kind else {
        panic!("task")
    };
    assert_eq!(task.result.as_ref().unwrap().end_row, Some(12));
    assert_eq!(
        task.result.as_ref().unwrap().batch.as_deref(),
        Some("result-batch")
    );
    assert_eq!(first.delivery, BotWorkDelivery::Accepted);
    let summary = &store.bot_request_history(None, 50).unwrap().requests[0];
    assert_eq!(summary.progress.unwrap().session_count, 1);
    assert_eq!(
        (
            summary.progress.unwrap().task_count,
            summary.progress.unwrap().finished_tasks,
            summary.progress.unwrap().delivered_tasks
        ),
        (2, 1, 1)
    );
}

#[test]
fn a_bot_stopping_its_own_task_neither_awaits_nor_claims_a_report() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    let mut stop = task(Some(origin.clone()), worker, "stop");
    finish(&mut stop, 2);
    let result = stop.result.as_mut().unwrap();
    result.outcome = TaskOutcome::Stopped;
    result.delivered = true;
    result.batch = None;
    roster.bots[0].tasks.push(stop);
    roster.save(&store).unwrap();
    assert_eq!(
        store.bot_request_work(&origin, None, 6).unwrap().work[0].delivery,
        BotWorkDelivery::NotNeeded
    );
    assert_eq!(
        store.bot_request_history(None, 6).unwrap().requests[0]
            .progress
            .unwrap(),
        BotRequestProgress {
            session_count: 1,
            task_count: 1,
            finished_tasks: 1,
            stopped_tasks: 1,
            no_report_needed: 1,
            ..Default::default()
        }
    );
}

#[test]
fn request_summaries_distinguish_task_outcome_from_report_delivery_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = Store::test(&path).unwrap();
    let (mut roster, origin, first) = setup(&store);
    let mut failed = task(Some(origin.clone()), first, "failed-run");
    finish(&mut failed, 2);
    failed.result.as_mut().unwrap().outcome = TaskOutcome::Failed;
    let second = store.create("codex", "/project").unwrap().id;
    let mut stopped = task(Some(origin.clone()), second, "stopped-run");
    finish(&mut stopped, 2);
    let result = stopped.result.as_mut().unwrap();
    result.outcome = TaskOutcome::Stopped;
    result.batch = Some("stopped-report".into());
    let third = store.create("codex", "/project").unwrap().id;
    roster.bots[0].tasks = vec![
        failed,
        stopped,
        task(Some(origin.clone()), third, "running"),
    ];
    roster.save(&store).unwrap();
    submission(&store, origin.session, "result-batch", "accepted");
    submission(&store, origin.session, "stopped-report", "dispatching");
    drop(store);

    let store = Store::test(&path).unwrap();
    let read = || {
        store.bot_request_history(None, 6).unwrap().requests[0]
            .progress
            .unwrap()
    };
    let before = BotRequestProgress {
        session_count: 3,
        task_count: 3,
        finished_tasks: 2,
        failed_tasks: 1,
        stopped_tasks: 1,
        delivered_tasks: 1,
        unconfirmed_deliveries: 1,
        ..Default::default()
    };
    assert_eq!(read(), before);
    store
        .conn
        .execute(
            "UPDATE local_submissions SET outcome='failed' WHERE user_turn_id='stopped-report'",
            [],
        )
        .unwrap();
    assert_eq!(
        read(),
        BotRequestProgress {
            failed_deliveries: 1,
            unconfirmed_deliveries: 0,
            ..before
        }
    );
}

#[test]
fn unknown_legacy_and_unrelated_requests_are_never_inferred() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0].tasks.push(task(None, worker, "legacy"));
    roster.save(&store).unwrap();
    assert!(store
        .bot_request_history(None, 50)
        .unwrap()
        .requests
        .is_empty());
    roster.bots[0].tasks[0].request_origin = Some(origin.clone());
    roster.save(&store).unwrap();
    let other = RequestOrigin {
        message_id: "another-request".into(),
        ..origin.clone()
    };
    roster.bots[0].tasks[0].message_id = Some("new".into());
    roster.bots[0].tasks[0].request_origin = Some(other.clone());
    roster.save(&store).unwrap();
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests.len(),
        2
    );
    assert!(store.bot_request_work(&origin, None, 50).unwrap().work[0].superseded);
    assert!(!store.bot_request_work(&other, None, 50).unwrap().work[0].superseded);
}

#[test]
fn peer_final_delivery_survives_ask_removal_and_acknowledgement_is_distinct() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, peer_session) = setup(&store);
    let sender = roster.bots[0].id.clone();
    let mut peer = Bot {
        session_id: Some(peer_session),
        ..Bot::default()
    };
    peer.owe_answer_for("request".into(), &sender, 1, Some(origin.clone()));
    roster.bots.push(peer);
    roster.save(&store).unwrap();
    submission(&store, origin.session, "peer-request-started", "accepted");
    assert_eq!(
        store.bot_request_work(&origin, None, 50).unwrap().work[0].delivery,
        BotWorkDelivery::Pending
    );
    let progress = || {
        store.bot_request_history(None, 6).unwrap().requests[0]
            .progress
            .unwrap()
    };
    assert_eq!(
        progress(),
        BotRequestProgress {
            peer_count: 1,
            ..Default::default()
        }
    );
    roster.bots[1].answer_ask("request", None, "Done");
    roster.bots[1].asks[0].answer_end_row = Some(31);
    roster.save(&store).unwrap();
    submission(&store, origin.session, "peer-request-answer", "dispatching");
    assert_eq!(
        store.bot_request_work(&origin, None, 50).unwrap().work[0].delivery,
        BotWorkDelivery::Unconfirmed
    );
    assert_eq!(
        progress(),
        BotRequestProgress {
            peer_count: 1,
            answered_peers: 1,
            unconfirmed_deliveries: 1,
            ..Default::default()
        }
    );
    store.conn.execute("UPDATE local_submissions SET phase='accepted' WHERE user_turn_id='peer-request-answer'",[]).unwrap();
    assert_eq!(
        progress(),
        BotRequestProgress {
            peer_count: 1,
            answered_peers: 1,
            delivered_peers: 1,
            ..Default::default()
        }
    );
    roster.bots[1].answer_received("request", AskState::Finished);
    roster.save(&store).unwrap();
    assert!(roster.bots[1].asks.is_empty());
    let record = &store.bot_request_work(&origin, None, 50).unwrap().work[0];
    assert_eq!(record.delivery, BotWorkDelivery::Accepted);
    assert!(matches!(
        record.kind,
        BotWorkKind::Peer {
            answer_end_row: Some(31),
            ..
        }
    ));
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests[0]
            .progress
            .unwrap()
            .delivered_peers,
        1
    );
}

#[test]
fn source_or_worker_deletion_prunes_work_and_a_new_owner_cannot_relabel_it() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), worker, "first"));
    roster.save(&store).unwrap();
    let original = roster.bots[0].id.clone();
    roster.bots[0].session_id = None;
    roster.bots.push(Bot {
        session_id: Some(origin.session),
        ..Bot::default()
    });
    finish(&mut roster.bots[0].tasks[0], 10);
    roster.save(&store).unwrap();
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests[0].bot_id,
        original
    );
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests[0]
            .progress
            .unwrap()
            .finished_tasks,
        0
    );
    store.delete(worker).unwrap();
    assert!(store
        .bot_request_work(&origin, None, 50)
        .unwrap()
        .work
        .is_empty());
    store.delete(origin.session).unwrap();
    assert!(store
        .bot_request_history(None, 50)
        .unwrap()
        .requests
        .is_empty());
}

#[test]
fn resetting_the_requesting_bot_keeps_existing_work_and_its_owner() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    let owner = roster.bots[0].id.clone();
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), worker, "first"));
    let peer_session = store.create("codex", "/project").unwrap().id;
    let mut peer = Bot {
        session_id: Some(peer_session),
        ..Bot::default()
    };
    peer.owe_answer_for("peer-request".into(), &owner, 1, Some(origin.clone()));
    roster.bots.push(peer);
    roster.save(&store).unwrap();
    complete_initial(
        &store,
        worker,
        "first",
        "Check",
        "The original result",
        false,
    );

    roster.bots[0].session_id = Some(store.create("codex", "/project").unwrap().id);
    roster.bots[0].asks.clear();
    roster.save(&store).unwrap();
    finish(&mut roster.bots[0].tasks[0], 2);
    roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = true;
    roster.bots[1].answer_ask("peer-request", None, "Peer finished");
    let later = store.create("codex", "/project").unwrap().id;
    roster.bots[1]
        .tasks
        .push(task(Some(origin.clone()), later, "descendant"));
    roster.save(&store).unwrap();

    let summary = &store.bot_request_history(None, 50).unwrap().requests[0];
    assert_eq!(summary.bot_id, owner);
    assert_eq!(
        (
            summary.progress.unwrap().task_count,
            summary.progress.unwrap().finished_tasks,
            summary.progress.unwrap().delivered_tasks
        ),
        (2, 1, 1)
    );
    let work = store.bot_request_work(&origin, None, 50).unwrap().work;
    let original = work
        .iter()
        .find(|record| record.id.ends_with("first"))
        .unwrap();
    assert_eq!(
        store.bot_work_result(original, 100).unwrap().unwrap().text,
        "The original result"
    );
    assert!(work.iter().any(|record| matches!(
        record.kind,
        BotWorkKind::Peer {
            state: AskState::Finished,
            ..
        }
    )));

    // Retaining a known root does not infer new requests in the abandoned chat.
    let unknown = RequestOrigin {
        message_id: "not-indexed-before-reset".into(),
        ..origin.clone()
    };
    roster.bots[1].tasks[0].message_id = Some("unowned-attempt".into());
    roster.bots[1].tasks[0].request_origin = Some(unknown.clone());
    roster.save(&store).unwrap();
    assert!(store
        .bot_request_work(&unknown, None, 50)
        .unwrap()
        .work
        .is_empty());
    roster.bots.remove(0);
    roster.save(&store).unwrap();
    assert!(store
        .bot_request_history(None, 50)
        .unwrap()
        .requests
        .is_empty());
}

#[test]
fn task_reporting_uses_captured_sources_and_never_replaces_edited_answers() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin), worker, "first"));
    roster.save(&store).unwrap();
    let answer = "verified ".repeat(1600);
    complete_initial(&store, worker, "first", "Check", &answer, false);
    let end = store.load(worker).unwrap().rows.len();
    finish(&mut roster.bots[0].tasks[0], end);
    // A stale UI revision cannot erase provenance captured by settlement.
    roster.bots[0].tasks[0]
        .result
        .as_mut()
        .unwrap()
        .history_revision = Some(-1);
    roster.save(&store).unwrap();
    let task = &roster.bots[0].tasks[0];
    let report = store.bot_task_report(task).unwrap().unwrap();
    assert_eq!(report.0.chars().count(), 12_001);
    assert!(
        report.0.chars().count() > 4000,
        "reports retain their larger existing bound"
    );
    store
        .deliver_message(worker, end, &[row("user", "test")], "later")
        .unwrap();
    store
        .write_rows(
            worker,
            end + 1,
            &[row("assistant", "An unrelated later answer")],
        )
        .unwrap();
    assert_eq!(store.bot_task_report(task).unwrap().unwrap().0, report.0);
    store
        .write_rows(worker, 1, &[row("assistant", "Edited replacement")])
        .unwrap();
    assert!(store.bot_task_report(task).unwrap().is_none());
}

#[test]
fn pre_index_task_results_need_a_matching_completion_revision() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    complete_initial(&store, worker, "pre-index", "Check", "Original", false);
    let mut completed = task(Some(origin), worker, "pre-index");
    finish(&mut completed, 2);
    completed.result.as_mut().unwrap().history_revision =
        Some(store.session_history_revision(worker).unwrap());
    assert_eq!(
        store.bot_task_report(&completed).unwrap().unwrap().0,
        "Original"
    );
    let mut legacy = completed.clone();
    legacy.request_origin = None;
    assert_eq!(
        store.bot_task_report(&legacy).unwrap().unwrap().0,
        "Original"
    );
    legacy.result.as_mut().unwrap().history_revision = None;
    assert!(store.bot_task_report(&legacy).unwrap().is_none());

    store
        .write_rows(
            worker,
            1,
            &[row("assistant", "Replacement before indexing")],
        )
        .unwrap();
    assert!(store.bot_task_report(&completed).unwrap().is_none());
    roster.bots[0].tasks.push(completed.clone());
    roster.save(&store).unwrap();
    assert!(store.bot_task_report(&completed).unwrap().is_none());
}

fn peer_chain(store: &Store, delegated: bool) -> (Roster, RequestOrigin, i64) {
    let (mut roster, origin, middle_session) = setup(store);
    let middle = Bot {
        session_id: Some(middle_session),
        ..Bot::default()
    };
    let mut worker = Bot {
        session_id: Some(store.create("codex", "/project").unwrap().id),
        ..Bot::default()
    };
    worker.owe_answer_for("chain-request".into(), &middle.id, 2, Some(origin.clone()));
    if delegated {
        let mut task = task(
            Some(origin.clone()),
            store.create("codex", "/project").unwrap().id,
            "delegated-task",
        );
        task.peer_request = Some("chain-request".into());
        worker.tasks.push(task);
    }
    worker.answer_ask("chain-request", None, "Finished reply");
    roster.bots.extend([middle, worker]);
    roster.save(store).unwrap();
    (roster, origin, middle_session)
}

#[test]
fn an_intermediate_recipient_reset_retargets_an_unsent_peer_reply() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, old_session) = peer_chain(&store, false);
    let new_session = store.create("codex", "/project").unwrap().id;
    roster.bots[1].session_id = Some(new_session);
    roster.save(&store).unwrap();
    let record = store
        .bot_work_record(&origin, "peer-chain-request")
        .unwrap()
        .unwrap();
    assert_ne!(old_session, new_session);
    assert_eq!(record.delivery_session, Some(new_session));
    submission(&store, new_session, "peer-chain-request-answer", "accepted");
    roster.bots[2].answer_received("chain-request", AskState::Finished);
    roster.save(&store).unwrap();
    let record = store
        .bot_work_record(&origin, "peer-chain-request")
        .unwrap()
        .unwrap();
    assert_eq!(record.delivery, BotWorkDelivery::Accepted);
    assert_eq!(
        store.bot_request_history(None, 1).unwrap().requests[0]
            .progress
            .unwrap()
            .delivered_peers,
        1
    );
}

#[test]
fn recipient_reset_preserves_the_target_of_every_attempted_peer_delivery() {
    for (phase, expected) in [
        ("accepted", BotWorkDelivery::Accepted),
        ("dispatching", BotWorkDelivery::Unconfirmed),
        ("settled", BotWorkDelivery::Failed),
    ] {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let (mut roster, origin, old_session) = peer_chain(&store, false);
        submission(&store, old_session, "peer-chain-request-answer", phase);
        if expected == BotWorkDelivery::Failed {
            store.conn.execute("UPDATE local_submissions SET outcome='failed' WHERE user_turn_id='peer-chain-request-answer'", []).unwrap();
        }
        roster.bots[1].session_id = Some(store.create("codex", "/project").unwrap().id);
        roster.save(&store).unwrap();
        let record = store
            .bot_work_record(&origin, "peer-chain-request")
            .unwrap()
            .unwrap();
        assert_eq!(record.delivery_session, Some(old_session));
        assert_eq!(record.delivery, expected);
        if expected == BotWorkDelivery::Accepted {
            roster.bots[2].answer_received("chain-request", AskState::Finished);
            roster.save(&store).unwrap();
            assert_eq!(
                store
                    .bot_work_record(&origin, "peer-chain-request")
                    .unwrap()
                    .unwrap()
                    .delivery,
                expected
            );
        }
    }
}

#[test]
fn recipient_reset_resolves_the_old_acknowledgement_before_moving_the_final_reply() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, old_session) = peer_chain(&store, true);
    submission(
        &store,
        old_session,
        "peer-chain-request-started",
        "accepted",
    );
    let new_session = store.create("codex", "/project").unwrap().id;
    roster.bots[1].session_id = Some(new_session);
    roster.save(&store).unwrap();
    assert_eq!(
        store
            .bot_work_record(&origin, "peer-chain-request")
            .unwrap()
            .unwrap()
            .delivery_session,
        Some(old_session)
    );
    roster.bots[2].answer_received("chain-request", AskState::Delegated);
    roster.save(&store).unwrap();
    let record = store
        .bot_work_record(&origin, "peer-chain-request")
        .unwrap()
        .unwrap();
    assert_eq!(record.delivery_session, Some(new_session));
    assert_eq!(
        record.delivery,
        BotWorkDelivery::Pending,
        "an acknowledgement never confirms a final reply"
    );
}

#[test]
fn history_and_work_pages_are_bounded_and_roster_failure_rolls_back_the_index() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    for index in 0..3 {
        let mut task = task(
            Some(RequestOrigin {
                message_id: format!("request-{index}"),
                ..origin.clone()
            }),
            worker,
            &format!("message-{index}"),
        );
        task.title = "é".repeat(10000);
        roster.bots[0].tasks = vec![task];
        roster.save(&store).unwrap();
    }
    let first = store.bot_request_history(None, 1).unwrap();
    assert_eq!(first.requests.len(), 1);
    assert!(first.has_more);
    let second = store.bot_request_history(first.before.as_ref(), 1).unwrap();
    assert_ne!(first.requests[0].origin, second.requests[0].origin);
    assert!(
        store
            .bot_request_work(&first.requests[0].origin, None, 50)
            .unwrap()
            .work[0]
            .title
            .chars()
            .count()
            <= 161
    );
    let before = store.setting("bot-roster").unwrap();
    store.conn.execute_batch("CREATE TRIGGER reject_work BEFORE INSERT ON settings WHEN NEW.key GLOB 'bot-work/*/failing/*' BEGIN SELECT RAISE(ABORT,'index failed'); END;").unwrap();
    roster.bots[0].tasks[0].request_origin = Some(RequestOrigin {
        message_id: "failing".into(),
        ..origin
    });
    assert!(roster.save(&store).unwrap_err().contains("index failed"));
    assert_eq!(store.setting("bot-roster").unwrap(), before);
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests.len(),
        3
    );
}

fn row(role: &str, text: &str) -> crate::transcript::Row {
    crate::transcript::Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

#[test]
fn start_buttons_show_the_ticket_title_only_for_the_exact_linked_request() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    let (_, ticket) = store
        .edit_work_item(
            "tasks.create",
            &serde_json::json!({"owner":roster.bots[0].id,"title":"Verify index recovery"}),
        )
        .unwrap();
    let prompt = crate::work::start_request(&ticket);
    store
        .deliver_test_prompt(origin.session, 0, &origin.message_id, &prompt)
        .unwrap();
    let mut run = task(Some(origin.clone()), worker, "first");
    run.ticket = Some(ticket.clone());
    roster.bots[0].tasks.push(run);
    roster.save(&store).unwrap();
    let page = store.bot_request_history(None, 1).unwrap();
    assert_eq!(
        page.requests[0].title,
        format!("{ticket} · Verify index recovery")
    );
    assert_eq!(
        store
            .bot_request_prompt(&origin, 160)
            .unwrap()
            .unwrap()
            .text,
        prompt
    );
    let records = store.bot_request_work(&origin, None, 1).unwrap().work;
    let manual = format!("{prompt} Use staging only.");
    assert_eq!(store.request_title(manual.clone(), &records), manual);
    assert_eq!(store.request_title(prompt.clone(), &[]), prompt);
}

#[test]
fn exact_prompt_and_result_evidence_survive_continuation_and_reject_edits() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    store
        .deliver_message(
            origin.session,
            0,
            &[row("user", "test")],
            &origin.message_id,
        )
        .unwrap();
    let preview = store.bot_request_prompt(&origin, 2).unwrap().unwrap();
    assert_eq!(
        (
            preview.start_row,
            preview.end_row,
            preview.text.as_str(),
            preview.truncated
        ),
        (0, 1, "te", true)
    );
    store
        .deliver_message(worker, 0, &[row("user", "test")], "worker-first")
        .unwrap();
    store
        .write_rows(worker, 1, &[row("assistant", "The first verified result")])
        .unwrap();
    let mut task = task(Some(origin.clone()), worker, "worker-first");
    finish(&mut task, 2);
    task.result.as_mut().unwrap().history_revision =
        Some(store.session_history_revision(worker).unwrap());
    roster.bots[0].tasks.push(task);
    roster.save(&store).unwrap();
    let saved = store
        .bot_request_work(&origin, None, 50)
        .unwrap()
        .work
        .remove(0);
    assert!(saved.evidence.is_some());
    assert_eq!(
        store.bot_request_history(None, 1).unwrap().requests[0].title,
        "test"
    );
    let evidence = store.bot_work_result(&saved, 4000).unwrap().unwrap();
    assert_eq!(
        (evidence.start_row, evidence.end_row, evidence.text.as_str()),
        (1, 2, "The first verified result")
    );
    store
        .deliver_message(worker, 2, &[row("user", "test")], "worker-second")
        .unwrap();
    store
        .write_rows(worker, 3, &[row("assistant", "A later unrelated answer")])
        .unwrap();
    assert_eq!(
        store.bot_work_result(&saved, 4000).unwrap().unwrap().text,
        "The first verified result"
    );
    roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = true;
    roster.save(&store).unwrap();
    let current = store.bot_work_record(&origin, &saved.id).unwrap().unwrap();
    assert_eq!(
        current.evidence, saved.evidence,
        "receipt publication preserves exact source evidence"
    );
    store
        .write_rows(worker, 1, &[row("assistant", "An edited version")])
        .unwrap();
    assert!(store.bot_work_result(&saved, 4000).unwrap().is_none());
    store
        .write_rows(origin.session, 0, &[row("user", "Edited request")])
        .unwrap();
    assert!(store.bot_request_prompt(&origin, 4000).unwrap().is_none());
    assert!(store.bot_request_history(None, 1).unwrap().requests[0]
        .title
        .is_empty());
    store.delete(worker).unwrap();
    assert!(store.bot_work_result(&saved, 4000).unwrap().is_none());
}

#[test]
fn changed_revision_missing_locator_and_internal_prompt_never_offer_guessed_evidence() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    store
        .deliver_message(worker, 0, &[row("user", "test")], "worker-first")
        .unwrap();
    store
        .write_rows(worker, 1, &[row("assistant", "Original")])
        .unwrap();
    let revision = store.session_history_revision(worker).unwrap();
    store
        .write_rows(worker, 1, &[row("assistant", "Edited before indexing")])
        .unwrap();
    let mut task = task(Some(origin.clone()), worker, "worker-first");
    finish(&mut task, 2);
    task.result.as_mut().unwrap().history_revision = Some(revision);
    roster.bots[0].tasks.push(task);
    roster.save(&store).unwrap();
    let record = store
        .bot_request_work(&origin, None, 50)
        .unwrap()
        .work
        .remove(0);
    assert!(record.evidence.is_none());
    assert!(store.bot_request_prompt(&origin, 4000).unwrap().is_none());
    let input = crate::store::SubmissionInput {
        attempt_id: "internal-attempt".into(),
        user_turn_id: origin.message_id.clone(),
        payload_json: "{}".into(),
        user_turn: Some(
            serde_json::json!({"id":origin.message_id,"role":"user","text":"private internal machinery","internal":true}),
        ),
    };
    store
        .reserve_local_submission(origin.session, input)
        .unwrap();
    let input = store
        .dispatch_local_submission("internal-attempt")
        .unwrap()
        .receipt;
    store
        .write_history_rows(
            store.write_transaction().unwrap(),
            origin.session,
            0,
            &[row("bot-system", "private internal machinery")],
            Some(crate::store::Prompt::LiveInput {
                input: &input,
                receipt: None,
            }),
            None,
        )
        .unwrap();
    assert!(store.bot_request_prompt(&origin, 4000).unwrap().is_none());
    assert!(!store.bot_request_history(None, 50).unwrap().requests[0]
        .title
        .contains("private"));
}

#[test]
fn per_request_work_pages_return_each_saved_attempt_once_and_owner_deletion_prunes_records() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    for index in 0..3 {
        let mut next = task(Some(origin.clone()), worker, &format!("attempt-{index}"));
        next.started_at += index;
        finish(&mut next, 2);
        let result = next.result.as_mut().unwrap();
        if index == 0 {
            result.outcome = TaskOutcome::Failed;
        }
        result.delivered = true;
        roster.bots[0].tasks = vec![next];
        roster.save(&store).unwrap();
    }
    let progress = store.bot_request_history(None, 1).unwrap().requests[0]
        .progress
        .unwrap();
    assert_eq!(progress.session_count, 1);
    assert_eq!(progress.task_count, 3);
    assert_eq!(progress.finished_tasks, 3);
    assert_eq!(progress.failed_tasks, 1);
    assert_eq!(progress.delivered_tasks, 3);
    let first = store.bot_request_work(&origin, None, 1).unwrap();
    assert_eq!(first.work.len(), 1);
    assert!(first.has_more);
    let second = store
        .bot_request_work(&origin, first.after.as_deref(), 1)
        .unwrap();
    let third = store
        .bot_request_work(&origin, second.after.as_deref(), 1)
        .unwrap();
    assert_ne!(first.work[0].id, second.work[0].id);
    assert_ne!(second.work[0].id, third.work[0].id);
    assert!(!third.has_more);
    roster.bots.clear();
    roster.save(&store).unwrap();
    assert!(store
        .bot_request_history(None, 50)
        .unwrap()
        .requests
        .is_empty());
    assert!(store
        .bot_work_record(&origin, &first.work[0].id)
        .unwrap()
        .is_none());
}

#[test]
fn accepted_task_receipt_projects_delivery_before_roster_acknowledgement() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    let mut task = task(Some(origin.clone()), worker, "worker");
    finish(&mut task, 2);
    roster.bots[0].tasks.push(task);
    roster.save(&store).unwrap();
    submission(&store, origin.session, "result-batch", "dispatching");
    assert_eq!(
        store.bot_request_work(&origin, None, 50).unwrap().work[0].delivery,
        BotWorkDelivery::Unconfirmed
    );
    store
        .conn
        .execute(
            "UPDATE local_submissions SET phase='accepted' WHERE user_turn_id='result-batch'",
            [],
        )
        .unwrap();
    assert_eq!(
        store.bot_request_work(&origin, None, 50).unwrap().work[0].delivery,
        BotWorkDelivery::Accepted
    );
    assert_eq!(
        store.bot_request_history(None, 50).unwrap().requests[0]
            .progress
            .unwrap()
            .delivered_tasks,
        1
    );
    assert!(!roster.bots[0].tasks[0].result.as_ref().unwrap().delivered);
}

fn message_input(
    attempt: &str,
    message: &str,
    text: &str,
    internal: bool,
) -> crate::store::SubmissionInput {
    crate::store::SubmissionInput {
        attempt_id: attempt.into(),
        user_turn_id: message.into(),
        payload_json: "{}".into(),
        user_turn: Some(serde_json::json!({
            "id": message,
            "role": "user",
            "text": text,
            "internal": internal,
        })),
    }
}

fn complete_initial(
    store: &Store,
    session: i64,
    message: &str,
    prompt: &str,
    answer: &str,
    internal: bool,
) {
    let attempt = format!("attempt-{message}");
    let source = store.test_source(session).unwrap();
    store
        .reserve_local_submission(session, message_input(&attempt, message, prompt, internal))
        .unwrap();
    store.dispatch_submission(&source, &attempt).unwrap();
    let mut writer = store.start_turn_history(session).unwrap();
    let rows = [
        row(if internal { "bot-system" } else { "user" }, prompt),
        row("assistant", answer),
    ];
    store
        .write_turn_rows(
            session,
            0,
            &rows,
            Some(crate::store::Prompt::Initial {
                source: &source,
                attempt: &attempt,
                title: None,
                settings: &crate::agent::Settings::default(),
                receipt: &crate::agent::TurnInfo::default(),
            }),
            &mut writer,
        )
        .unwrap();
    store
        .settle_local_submission(&attempt, "completed", None)
        .unwrap();
}

#[test]
fn durable_task_and_peer_sources_do_not_depend_on_the_ui_history_revision() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), worker, "task-first"));
    roster.save(&store).unwrap();
    complete_initial(
        &store,
        worker,
        "task-first",
        "Run check",
        "Durable task answer",
        false,
    );
    finish(&mut roster.bots[0].tasks[0], 2);
    roster.bots[0].tasks[0]
        .result
        .as_mut()
        .unwrap()
        .history_revision = Some(-1);
    roster.save(&store).unwrap();
    let task = store
        .bot_request_work(&origin, None, 50)
        .unwrap()
        .work
        .remove(0);
    assert_eq!(
        store.bot_work_result(&task, 100).unwrap().unwrap().text,
        "Durable task answer"
    );
    let session = store.create("codex", "/project").unwrap().id;
    let mut peer = Bot {
        session_id: Some(session),
        ..Bot::default()
    };
    peer.owe_answer_for(
        "peer-request".into(),
        &roster.bots[0].id,
        1,
        Some(origin.clone()),
    );
    roster.bots.push(peer);
    roster.save(&store).unwrap();
    let prompt = crate::bot::peers::request_for(
        &roster.bots[0],
        "Review",
        0,
        "peer-request".into(),
        Some(origin.clone()),
    )
    .unwrap()
    .0;
    complete_initial(
        &store,
        session,
        "peer-request",
        &prompt,
        "Durable peer answer",
        true,
    );
    roster.bots[1].answer_ask("peer-request", None, "Durable peer answer");
    roster.bots[1].asks[0].answer_end_row = Some(2);
    roster.bots[1].asks[0].answer_history_revision = Some(-1);
    roster.save(&store).unwrap();
    let work = store.bot_request_work(&origin, None, 50).unwrap();
    let peer = work
        .work
        .iter()
        .find(|record| matches!(record.kind, BotWorkKind::Peer { .. }))
        .unwrap();
    assert_eq!(
        store.bot_work_result(peer, 100).unwrap().unwrap().text,
        "Durable peer answer"
    );
    complete_initial(
        &store,
        session,
        "direct-followup",
        "Ordinary user request",
        "Unrelated answer",
        false,
    );
    assert_eq!(
        store.bot_work_result(peer, 100).unwrap().unwrap().text,
        "Durable peer answer"
    );
}

#[test]
fn a_single_large_request_has_bounded_progress_and_keeps_access_to_older_work() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, worker) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), worker, "first"));
    roster.save(&store).unwrap();
    let template = store
        .bot_request_work(&origin, None, 1)
        .unwrap()
        .work
        .remove(0);
    let prefix = work_key(&origin, "");
    let copy = |first: usize, last: usize| {
        store
            .conn
            .execute(
                "WITH RECURSIVE attempts(n) AS (
                SELECT ?1 UNION ALL SELECT n+1 FROM attempts WHERE n<?2
             )
             INSERT INTO settings(key,value)
             SELECT ?3 || 'attempt-' || n, json_set(?4,'$.id','attempt-' || n)
             FROM attempts",
                params![first, last, prefix, encoded(&template).unwrap()],
            )
            .unwrap();
    };
    copy(2, BotRequestProgress::LIMIT);
    let page = store.bot_request_history(None, 1).unwrap();
    assert_eq!(
        page.requests[0].progress.unwrap().task_count,
        BotRequestProgress::LIMIT
    );
    copy(BotRequestProgress::LIMIT + 1, 10_000);
    let page = store.bot_request_history(None, 1).unwrap();
    assert_eq!(page.requests[0].progress, None);
    let first = store.bot_request_work(&origin, None, 6).unwrap();
    let second = store
        .bot_request_work(&origin, first.after.as_deref(), 6)
        .unwrap();
    assert_eq!(second.work.len(), 6);
    assert_ne!(first.work[0].id, second.work[0].id);
    // A payload beyond the progress limit cannot affect the header. This
    // deliberately breaks JSON parsing to catch an accidental full scan.
    store
        .save_setting(&format!("{prefix}zzz"), "broken")
        .unwrap();
    assert_eq!(
        store.bot_request_history(None, 1).unwrap().requests[0].progress,
        None
    );
}

#[test]
fn request_history_uses_an_ordered_key_seek_at_large_archive_sizes() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (roster, origin, _) = setup(&store);
    let tx = store.write_transaction().unwrap();
    for number in 0..10_000 {
        let origin = RequestOrigin {
            message_id: format!("message-{number}"),
            ..origin.clone()
        };
        let header = Header {
            origin: origin.clone(),
            bot_id: roster.bots[0].id.clone(),
            updated_at: number,
        };
        store
            .save_setting(&root_key(&origin), &encoded(&header).unwrap())
            .unwrap();
        store
            .save_setting(&order_key(&origin, number), &root_key(&origin))
            .unwrap();
    }
    tx.commit().unwrap();
    let plan = store
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {HISTORY_QUERY}"))
        .unwrap()
        .query_map(
            params![
                ORDER,
                "bot-request-order0",
                "\u{10ffff}",
                MAX_RECORD_BYTES as i64,
                51
            ],
            |row| row.get::<_, String>(3),
        )
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        !plan.iter().any(|line| line.contains("TEMP B-TREE")),
        "{plan:?}"
    );
    assert!(
        plan.iter()
            .any(|line| line.contains("SEARCH o USING PRIMARY KEY")),
        "{plan:?}"
    );
    let first = store.bot_request_history(None, 50).unwrap();
    let second = store
        .bot_request_history(first.before.as_ref(), 50)
        .unwrap();
    assert_eq!((first.requests.len(), second.requests.len()), (50, 50));
    assert!(first
        .requests
        .iter()
        .all(|a| second.requests.iter().all(|b| a.origin != b.origin)));
    assert!(first.requests.last().unwrap().updated_at > second.requests[0].updated_at);
}

#[test]
fn a_confirmed_live_peer_input_keeps_its_exact_result_at_initial_turn_settlement() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, session) = setup(&store);
    let mut peer = Bot {
        session_id: Some(session),
        ..Bot::default()
    };
    peer.owe_answer_for(
        "live-request".into(),
        &roster.bots[0].id,
        1,
        Some(origin.clone()),
    );
    roster.bots.push(peer);
    roster.save(&store).unwrap();
    let initial = crate::bot::peers::request_for(
        &roster.bots[0],
        "Review",
        0,
        "live-request".into(),
        Some(origin.clone()),
    )
    .unwrap()
    .0;
    let source = store.test_source(session).unwrap();
    store
        .reserve_local_submission(
            session,
            message_input("initial-peer-attempt", "live-request", &initial, true),
        )
        .unwrap();
    store
        .dispatch_submission(&source, "initial-peer-attempt")
        .unwrap();
    let mut writer = store.start_turn_history(session).unwrap();
    let mut rows = vec![row("bot-system", &initial)];
    store
        .write_turn_rows(
            session,
            0,
            &rows,
            Some(crate::store::Prompt::Initial {
                source: &source,
                attempt: "initial-peer-attempt",
                title: None,
                settings: &crate::agent::Settings::default(),
                receipt: &crate::agent::TurnInfo::default(),
            }),
            &mut writer,
        )
        .unwrap();
    let followup = crate::bot::peers::request_for(
        &roster.bots[0],
        "Include the follow-up",
        0,
        "live-request".into(),
        Some(origin.clone()),
    )
    .unwrap()
    .0;
    let input = store
        .begin_live_input(
            &source,
            "initial-peer-attempt",
            message_input("live-peer-attempt", "live-peer-input", &followup, true),
        )
        .unwrap();
    rows.push(row("bot-system", &followup));
    store
        .write_turn_rows(
            session,
            1,
            &rows,
            Some(crate::store::Prompt::LiveInput {
                input: &input,
                receipt: None,
            }),
            &mut writer,
        )
        .unwrap();
    let enclosing = || {
        store
            .bot_peer_request_submission(session, "live-request")
            .unwrap()
            .unwrap()
    };
    assert_eq!(enclosing().attempt_id, "initial-peer-attempt");
    assert_eq!(enclosing().phase, "accepted");
    rows.push(row("assistant", "Exact answer to the confirmed live input"));
    store
        .write_turn_rows(session, 2, &rows, None, &mut writer)
        .unwrap();
    store
        .settle_local_submission("initial-peer-attempt", "completed", None)
        .unwrap();
    assert_eq!(enclosing().attempt_id, "initial-peer-attempt");
    assert_eq!(enclosing().outcome.as_deref(), Some("completed"));
    roster.bots[1].answer_ask(
        "live-request",
        None,
        "Exact answer to the confirmed live input",
    );
    roster.bots[1].asks[0].answer_end_row = Some(3);
    roster.bots[1].asks[0].answer_history_revision = Some(-1);
    roster.save(&store).unwrap();
    let record = store
        .bot_request_work(&origin, None, 50)
        .unwrap()
        .work
        .remove(0);
    assert_eq!(
        store.bot_work_result(&record, 1000).unwrap().unwrap().text,
        "Exact answer to the confirmed live input"
    );
}

#[test]
fn a_task_continued_while_running_keeps_its_latest_exact_result_without_ui_revision() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (mut roster, origin, session) = setup(&store);
    roster.bots[0]
        .tasks
        .push(task(Some(origin.clone()), session, "initial-task"));
    roster.save(&store).unwrap();
    let source = store.test_source(session).unwrap();
    store
        .reserve_local_submission(
            session,
            message_input(
                "task-attempt",
                "initial-task",
                "Initial instructions",
                false,
            ),
        )
        .unwrap();
    store.dispatch_submission(&source, "task-attempt").unwrap();
    let mut writer = store.start_turn_history(session).unwrap();
    let mut rows = vec![row("user", "Initial instructions")];
    store
        .write_turn_rows(
            session,
            0,
            &rows,
            Some(crate::store::Prompt::Initial {
                source: &source,
                attempt: "task-attempt",
                title: None,
                settings: &crate::agent::Settings::default(),
                receipt: &crate::agent::TurnInfo::default(),
            }),
            &mut writer,
        )
        .unwrap();
    roster.bots[0].tasks[0].message_id = Some("task-followup".into());
    roster.save(&store).unwrap();
    let input = store
        .begin_live_input(
            &source,
            "task-attempt",
            message_input(
                "task-live-attempt",
                "task-followup",
                "Updated instructions",
                false,
            ),
        )
        .unwrap();
    rows.push(row("user", "Updated instructions"));
    store
        .write_turn_rows(
            session,
            1,
            &rows,
            Some(crate::store::Prompt::LiveInput {
                input: &input,
                receipt: None,
            }),
            &mut writer,
        )
        .unwrap();
    rows.push(row("assistant", "Exact result for the updated task"));
    store
        .write_turn_rows(session, 2, &rows, None, &mut writer)
        .unwrap();
    store
        .settle_local_submission("task-attempt", "completed", None)
        .unwrap();
    finish(&mut roster.bots[0].tasks[0], 3);
    roster.bots[0].tasks[0]
        .result
        .as_mut()
        .unwrap()
        .history_revision = Some(-1);
    roster.save(&store).unwrap();
    let page = store.bot_request_work(&origin, None, 50).unwrap();
    assert_eq!(page.work.len(), 2);
    let original = page
        .work
        .iter()
        .find(|record| record.id.ends_with("initial-task"))
        .unwrap();
    assert!(original.superseded);
    let progress = store.bot_request_history(None, 1).unwrap().requests[0]
        .progress
        .unwrap();
    assert_eq!((progress.session_count, progress.task_count), (1, 1));
    assert!(original.evidence.is_none());
    let current = page
        .work
        .iter()
        .find(|record| record.id.ends_with("task-followup"))
        .unwrap();
    assert_eq!(
        store.bot_work_result(current, 1000).unwrap().unwrap().text,
        "Exact result for the updated task"
    );
}
