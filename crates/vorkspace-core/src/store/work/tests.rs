use super::*;
use crate::{
    bot::{TaskOutcome, TaskResult},
    store::AppCommandAdmission,
};

struct Setup {
    root: tempfile::TempDir,
    db: Store,
    chief: String,
    river: String,
}

fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let cwd = root
        .path()
        .canonicalize()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let db = Store::open_vorkspace(&root.path().join("workspace.db")).unwrap();
    db.initialize_main_bot(Some(&cwd)).unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let chief = roster.bots[0].id.clone();
    let mut member = roster.draft();
    member.name = "River".into();
    let river = roster.create(member).unwrap().id.clone();
    for bot in &mut roster.bots {
        bot.session_id = Some(db.create("codex", &cwd).unwrap().id);
    }
    roster.save(&db).unwrap();
    for bot in &roster.bots {
        accept_request(&db, bot.session_id.unwrap(), &bot.id);
    }
    Setup {
        root,
        db,
        chief,
        river,
    }
}

fn create(db: &Store, title: &str, owner: &str) -> String {
    db.edit_work_item("tasks.create", &json!({"title":title,"owner":owner}))
        .unwrap()
        .1
}
fn caller(db: &Store, owner: &str) -> i64 {
    Roster::load(db)
        .unwrap()
        .get(owner)
        .unwrap()
        .session_id
        .unwrap()
}
fn accept_request(db: &Store, session: i64, attempt: &str) {
    db.accept_test_request(session, attempt).unwrap();
}
fn working_call(f: &Setup, owner: &str, id: &str) -> Call {
    let session = caller(&f.db, owner);
    let input = json!({"title":"Verify the fix","instructions":"Test the actual fix","ticket":id});
    let request_id = crate::bot::new_id();
    let action = "sessions.start".to_string();
    f.db.admit_app_command(session, &request_id, &action, &input)
        .unwrap();
    Call {
        session,
        request_id,
        action,
        input,
        request_origin: Some(RequestOrigin {
            session,
            message_id: owner.into(),
        }),
        run_id: None,
        peer_hop: 0,
        peer_request: None,
        reply: std::sync::mpsc::channel().0,
    }
}
fn queue(f: &Setup, owner: &str, id: &str, provider: &str) -> Result<i64, String> {
    queue_for(f, owner, id, provider, owner)
}
fn queue_for(
    f: &Setup,
    owner: &str,
    id: &str,
    provider: &str,
    request: &str,
) -> Result<i64, String> {
    let db = &f.db;
    let mut call = working_call(f, owner, id);
    call.request_origin.as_mut().unwrap().message_id = request.into();
    let (_, session, result) =
        db.start_work_session(owner, &call, provider, &Default::default())?;
    assert_eq!(result["ticket"], id);
    assert_eq!(
        result["note"].as_str().unwrap().contains("paused"),
        db.work_queue_paused()?
    );
    assert_eq!(
        db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)?,
        AppCommandAdmission::Completed(Ok(result))
    );
    Ok(session.id)
}
fn finish(db: &Store, owner: &str, session: i64, outcome: TaskOutcome) {
    let mut r = Roster::load(db).unwrap();
    let t = r
        .get_mut(owner)
        .unwrap()
        .tasks
        .iter_mut()
        .find(|t| t.session == session)
        .unwrap();
    t.queued_prompt = None;
    t.result = Some(TaskResult {
        outcome,
        summary: "Checked the patch".into(),
        finished_at: now_ms(),
        batch: None,
        delivered: false,
        end_row: None,
        history_revision: None,
    });
    r.save(db).unwrap();
}

#[test]
fn start_checks_the_saved_owner_requirements_and_dependencies() {
    let f = setup();
    let db = &f.db;
    let chief = caller(db, &f.chief);
    let river = caller(db, &f.river);
    let first = create(db, "Prepare the build", &f.chief);
    let id = create(db, "Verify the build", &f.chief);
    let revision = db.ticket(&id).unwrap().revision;
    db.check_task_start(&id, revision, &f.chief, chief).unwrap();
    db.edit_work(
        "tasks.update",
        &json!({"id":id,"owner":f.river,"dependencies":[first]}),
    )
    .unwrap();
    let new = db.ticket(&id).unwrap().revision;
    let error = db.check_task_start(&id, new, &f.river, river).unwrap_err();
    assert!(error.contains(&first));
    db.edit_work("tasks.update", &json!({"id":first,"status":"done"}))
        .unwrap();
    assert!(db.check_task_start(&id, new, &f.chief, chief).is_err());
    assert!(db.check_task_start(&id, new, &f.river, chief).is_err());
    assert!(db.check_task_start(&id, revision, &f.river, river).is_err());
    db.check_task_start(&id, new, &f.river, river).unwrap();
    db.edit_work(
        "tasks.update",
        &json!({"id":id,"criteria":["Verify rollback"]}),
    )
    .unwrap();
    assert!(db.check_task_start(&id, new, &f.river, river).is_err());
}

#[test]
fn start_rechecks_activity_even_when_a_queued_session_did_not_change_the_revision() {
    let f = setup();
    let db = &f.db;
    let chat = caller(db, &f.chief);
    let id = create(db, "Exercise offline mode", &f.chief);
    let revision = db.ticket(&id).unwrap().revision;
    queue(&f, &f.chief, &id, "codex").unwrap();
    let queued = db.ticket(&id).unwrap();
    assert_eq!(queued.revision, revision);
    assert!(!queued.can_start());
    assert!(db.check_task_start(&id, revision, &f.chief, chat).is_err());
    db.take_waiting_sessions().unwrap();
    let running = db.ticket(&id).unwrap();
    assert_eq!(running.status, Status::InProgress);
    assert!(!running.can_start());
    assert!(db
        .check_task_start(&id, running.revision, &f.chief, chat)
        .is_err());
    let mut ticket = running;
    for state in ["Stopped", "Failed", "Removed"] {
        ticket.sessions[0].state = state.into();
        assert!(ticket.can_start());
    }
    ticket.sessions[0].state = "Completed".into();
    assert!(!ticket.can_start());
    ticket.sessions.clear();
    for status in [
        Status::Blocked,
        Status::NeedsInput,
        Status::InReview,
        Status::Done,
        Status::Cancelled,
    ] {
        ticket.status = status;
        assert!(!ticket.can_start());
    }
}

#[test]
fn tickets_outlive_chats_and_reassignment_preserves_each_contribution() {
    let mut f = setup();
    let db = &f.db;
    let (_, epic) = db
        .edit_work_item("epics.create", &json!({"title":"Collaborative undo"}))
        .unwrap();
    let (_, id) = db
        .edit_work_item(
            "tasks.create",
            &json!({"title":"Undo last edit","epic":epic,"criteria":["Undo keeps remote edits"]}),
        )
        .unwrap();
    let ticket = db.ticket(&id).unwrap();
    assert!(ticket.sessions.is_empty());
    assert_eq!(ticket.owner, f.chief);
    assert!(queue(&f, &f.river, &id, "codex").is_err());
    let s = queue(&f, &f.chief, &id, "codex").unwrap();
    assert_eq!(db.ticket(&id).unwrap().sessions[0].state, "Queued");
    assert!(db
        .edit_work("tasks.update", &json!({"id":id,"owner":f.river}))
        .is_err());
    assert_eq!(db.take_waiting_sessions().unwrap().1.len(), 1);
    assert!(db
        .edit_work("tasks.update", &json!({"id":id,"status":"done"}))
        .is_err());
    assert_eq!(db.ticket(&id).unwrap().status, Status::InProgress);
    finish(db, &f.chief, s, TaskOutcome::Failed);
    assert_eq!(db.ticket(&id).unwrap().status, Status::InProgress);
    let old = db.ticket(&id).unwrap().revision;
    db.edit_work(
        "tasks.update",
        &json!({"id":id,"owner":f.river,"revision":old,"note":"Needs concurrency work."}),
    )
    .unwrap();
    assert!(db
        .edit_work(
            "tasks.update",
            &json!({"id":id,"owner":f.chief,"revision":old})
        )
        .is_err());
    let t = queue(&f, &f.river, &id, "claude").unwrap();
    assert_eq!(db.take_waiting_sessions().unwrap().1[0].1.session, t);
    finish(db, &f.river, t, TaskOutcome::Done);
    assert_eq!(db.ticket(&id).unwrap().status, Status::InProgress);
    db.edit_work(
        "tasks.log",
        &json!({"id":id,"note":"Two-client test passed.","artifact":"undo.log"}),
    )
    .unwrap();
    db.edit_work("tasks.update", &json!({"id":id,"status":"done"}))
        .unwrap();
    assert!(queue(&f, &f.river, &id, "codex").is_err());
    let done = db.ticket(&id).unwrap();
    assert_eq!(done.sessions.len(), 2);
    assert_eq!(
        (
            done.sessions[0].state.as_str(),
            done.sessions[1].state.as_str()
        ),
        ("Failed", "Completed")
    );
    assert_eq!(done.sessions[0].bot, f.chief);
    assert_eq!(done.sessions[1].bot, f.river);
    assert_eq!(done.artifacts, ["undo.log"]);
    assert!(done
        .log
        .iter()
        .any(|l| l.actor == f.river && l.session == Some(t)));
    f.db.delete(s).unwrap();
    drop(f.db);
    let db = Store::open_existing(&f.root.path().join("workspace.db")).unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::Done);
    assert_eq!(db.ticket(&id).unwrap().epic, Some(epic));
    assert_eq!(db.work_board().unwrap().tickets.len(), 1);
    db.edit_work("tasks.update", &json!({"id":id,"status":"todo"}))
        .unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::Todo);
}

#[test]
fn paused_queue_survives_restart_and_keeps_limits_prompts_and_priorities() {
    let f = setup();
    let db = &f.db;
    let ticket = create(db, "Index", &f.chief);
    let active = queue(&f, &f.chief, &ticket, "codex").unwrap();
    assert_eq!(db.take_waiting_sessions().unwrap().1[0].1.session, active);
    let waiting = queue(&f, &f.chief, &ticket, "codex").unwrap();
    let other = Store::open_existing(&f.root.path().join("workspace.db")).unwrap();
    assert!(!other.work_queue_paused().unwrap());
    db.set_work_queue_paused(true).unwrap();
    assert!(other.take_waiting_sessions().unwrap().1.is_empty());
    let urgent = create(db, "Hot fix", &f.river);
    db.edit_work("tasks.update", &json!({"id":urgent,"priority":"urgent"}))
        .unwrap();
    let urgent_session = queue(&f, &f.river, &urgent, "codex").unwrap();
    let cancel = queue(&f, &f.chief, &ticket, "codex").unwrap();
    db.cancel_queued_session(cancel).unwrap();
    finish(db, &f.chief, active, TaskOutcome::Done);
    let limits = ExecutionLimits {
        global: 1,
        per_bot: 1,
    };
    other.set_execution_limits(limits).unwrap();
    let restarted = Store::open_existing(&f.root.path().join("workspace.db")).unwrap();
    assert!(restarted.work_queue_paused().unwrap());
    let before = db.ticket(&ticket).unwrap();
    assert!(restarted.take_waiting_sessions().unwrap().1.is_empty());
    assert_eq!(db.ticket(&ticket).unwrap(), before);
    restarted.set_work_queue_paused(false).unwrap();
    assert_eq!(db.execution_limits().unwrap(), limits);
    let first = db.take_waiting_sessions().unwrap().1;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1.session, urgent_session);
    assert!(other.take_waiting_sessions().unwrap().1.is_empty());
    finish(db, &f.river, urgent_session, TaskOutcome::Done);
    let next = other.take_waiting_sessions().unwrap().1;
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].1.session, waiting);
    assert_eq!(next[0].2, "Test the actual fix");
    let prompt = db
        .working_session_prompt(
            &f.chief,
            waiting,
            next[0].1.message_id.as_deref().unwrap(),
            &next[0].2,
        )
        .unwrap();
    assert!(prompt.contains("Vorkspace released this session"));
    assert!(prompt.contains("Separate task holds and approvals still apply"));
    assert_eq!(
        crate::bot::tasks::working_brief(&prompt),
        Some(("Test the actual fix", Some(ticket.as_str())))
    );
    finish(db, &f.chief, waiting, TaskOutcome::Done);
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
}

#[test]
fn queue_survives_restart_honors_both_limits_and_never_reissues_a_taken_prompt() {
    let f = setup();
    let db = &f.db;
    assert_eq!(
        db.execution_limits().unwrap(),
        ExecutionLimits {
            global: 6,
            per_bot: 3
        }
    );
    assert!(db
        .set_execution_limits(ExecutionLimits {
            global: 0,
            per_bot: 1
        })
        .is_err());
    assert!(db
        .set_execution_limits(ExecutionLimits {
            global: 1,
            per_bot: 65
        })
        .is_err());
    db.set_execution_limits(ExecutionLimits {
        global: 2,
        per_bot: 1,
    })
    .unwrap();
    let a = create(db, "Design", &f.chief);
    let b = create(db, "Regression", &f.chief);
    let c = create(db, "Race test", &f.river);
    db.edit_work("tasks.update", &json!({"id":b,"priority":"urgent"}))
        .unwrap();
    let first = queue(&f, &f.chief, &a, "codex").unwrap();
    let urgent = queue(&f, &f.chief, &b, "codex").unwrap();
    let other = queue(&f, &f.river, &c, "claude").unwrap();
    let path = f.root.path().join("workspace.db");
    drop(f.db);
    let db = Store::open_existing(&path).unwrap();
    let second = Store::open_existing(&path).unwrap();
    let ready = db.take_waiting_sessions().unwrap().1;
    assert_eq!(
        ready.iter().map(|s| s.1.session).collect::<Vec<_>>(),
        [urgent, other]
    );
    assert_eq!(ready[0].2, "Test the actual fix");
    assert!(second.take_waiting_sessions().unwrap().1.is_empty());
    finish(&db, &f.river, other, TaskOutcome::Done);
    assert!(
        second.take_waiting_sessions().unwrap().1.is_empty(),
        "per-Bot limit"
    );
    db.set_execution_limits(ExecutionLimits {
        global: 1,
        per_bot: 2,
    })
    .unwrap();
    assert!(
        second.take_waiting_sessions().unwrap().1.is_empty(),
        "global limit"
    );
    db.set_execution_limits(ExecutionLimits {
        global: 2,
        per_bot: 2,
    })
    .unwrap();
    assert_eq!(
        second.take_waiting_sessions().unwrap().1[0].1.session,
        first
    );
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    let before = db.ticket(&b).unwrap().log.len();
    finish(&db, &f.chief, urgent, TaskOutcome::Done);
    let mut roster = Roster::load(&second).unwrap();
    roster.get_mut(&f.chief).unwrap().tasks[1]
        .result
        .as_mut()
        .unwrap()
        .delivered = true;
    roster.save(&second).unwrap();
    assert_eq!(
        db.ticket(&b).unwrap().log.len(),
        before + 1,
        "delivery must not repeat a work log"
    );
}

#[test]
fn invalid_edits_roll_back_and_dependencies_cannot_form_cycles() {
    let f = setup();
    let db = &f.db;
    assert!(db
        .edit_work("tasks.create", &json!({"title":"Invalid","epic":"E-404"}))
        .is_err());
    assert!(db
        .edit_work(
            "tasks.create",
            &json!({"title":"Invalid","owner":"missing"})
        )
        .is_err());
    let a = create(db, "A", &f.chief);
    assert_eq!(a, "T-1");
    let b = create(db, "B", &f.chief);
    db.edit_work("tasks.update", &json!({"id":b,"dependencies":[a]}))
        .unwrap();
    assert!(db
        .edit_work("tasks.update", &json!({"id":a,"dependencies":[b]}))
        .is_err());
    assert!(db
        .edit_work("tasks.update", &json!({"id":b,"status":"done"}))
        .is_err());
    assert!(db
        .edit_work("tasks.log", &json!({"id":b,"actor":"forged","note":"OK"}))
        .is_err());
    assert!(queue(&f, &f.chief, &b, "codex").is_err());
    assert!(db.ticket(&b).unwrap().sessions.is_empty());
    db.edit_work("tasks.update", &json!({"id":a,"status":"done"}))
        .unwrap();
    queue(&f, &f.chief, &b, "codex").unwrap();
    db.edit_work("tasks.update", &json!({"id":b,"status":"blocked"}))
        .unwrap();
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    db.edit_work("tasks.update", &json!({"id":b,"status":"in-progress"}))
        .unwrap();
    assert_eq!(db.take_waiting_sessions().unwrap().1.len(), 1);
}

#[test]
fn removing_a_teammate_hands_open_work_to_chief_without_rewriting_history() {
    let f = setup();
    let db = &f.db;
    let a = create(db, "A", &f.river);
    let b = create(db, "B", &f.river);
    db.edit_work("tasks.update", &json!({"id":b,"status":"done"}))
        .unwrap();
    let mut roster = Roster::load(db).unwrap();
    roster.bots.retain(|b| b.id != f.river);
    roster.save(db).unwrap();
    assert_eq!(db.ticket(&a).unwrap().owner, f.chief);
    assert_eq!(db.ticket(&b).unwrap().owner, f.river);
    assert!(db
        .ticket(&a)
        .unwrap()
        .log
        .last()
        .unwrap()
        .text
        .contains("River"));
}

#[test]
fn bot_actions_link_the_exact_human_request_and_commit_once_with_their_receipt() {
    let f = setup();
    let db = &f.db;
    let session = caller(db, &f.chief);
    let attempt = f.chief.as_str();
    let action = "tasks.create";
    let input = json!({"title":"Build undo","owner":f.river});
    let mut call = Call {
        session,
        request_id: "create".into(),
        action: action.into(),
        input: input.clone(),
        request_origin: Some(RequestOrigin {
            session,
            message_id: attempt.into(),
        }),
        run_id: None,
        peer_hop: 0,
        peer_request: None,
        reply: std::sync::mpsc::channel().0,
    };
    assert!(
        db.run_work_command(&f.chief, &call).is_err(),
        "no admitted receipt"
    );
    assert!(db.work_board().unwrap().tickets.is_empty());
    db.admit_app_command(session, "create", action, &input)
        .unwrap();
    assert!(db.run_work_command(&f.river, &call).is_err());
    let result = db.run_work_command(&f.chief, &call).unwrap();
    assert_eq!(
        db.admit_app_command(session, "create", action, &input)
            .unwrap(),
        AppCommandAdmission::Completed(Ok(result.clone()))
    );
    assert!(
        db.run_work_command(&f.chief, &call).is_err(),
        "the receipt was already consumed"
    );
    let board = db.work_board().unwrap();
    assert_eq!(board.tickets.len(), 1);
    assert_eq!(board.tickets[0].origin, call.request_origin);
    assert_eq!(board.tickets[0].owner, f.river);
    let id = board.tickets[0].id.clone();
    let mut roster = Roster::load(db).unwrap();
    let river = roster.get_mut(&f.river).unwrap();
    river.owe_answer_for("handoff".into(), &f.chief, 1, call.request_origin.clone());
    river.asks[0].ticket = Some(id.clone());
    call.session = river.session_id.unwrap();
    roster.save(db).unwrap();
    call.peer_request = Some("handoff".into());
    call.action = "tasks.log".into();
    call.request_id = "progress".into();
    call.input = json!({"id":id,"note":"Tested undo"});
    db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
        .unwrap();
    db.run_work_command(&f.river, &call).unwrap();
    assert_eq!(db.ticket(&id).unwrap().log.last().unwrap().actor, f.river);
    call.action = "tasks.update".into();
    call.input = json!({"id":id,"owner":f.chief});
    call.request_id = "handoff-back".into();
    db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
        .unwrap();
    assert!(db.run_work_command(&f.river, &call).is_err());
}

#[test]
fn rejected_and_duplicate_launches_leave_no_blank_sessions_or_history() {
    let f = setup();
    let db = &f.db;
    let a = create(db, "Keep existing jobs", &f.chief);
    let initial = db.sessions().unwrap().len();
    let mut stale = working_call(&f, &f.chief, &a);
    stale.request_origin.as_mut().unwrap().message_id = "stale".into();
    assert!(db
        .start_work_session(&f.chief, &stale, "codex", &Default::default())
        .is_err());
    assert!(queue(&f, &f.river, &a, "codex").is_err());
    assert!(queue(&f, &f.chief, "T-404", "codex").is_err());
    let mut mismatch = working_call(&f, &f.chief, &a);
    mismatch.input["title"] = "Changed after admission".into();
    assert!(db
        .start_work_session(&f.chief, &mismatch, "codex", &Default::default())
        .is_err());
    assert_eq!(db.sessions().unwrap().len(), initial);
    assert_eq!(db.ticket(&a).unwrap().revision, 1);
    let launch = working_call(&f, &f.chief, &a);
    let start = || db.start_work_session(&f.chief, &launch, "codex", &Default::default());
    assert!(start().is_ok());
    assert!(start().is_err());
    assert_eq!(db.sessions().unwrap().len(), initial + 1);
    assert_eq!(db.ticket(&a).unwrap().sessions.len(), 1);
}

#[test]
fn queued_work_rechecks_access_and_wrong_ticket_for_an_assignment_is_rejected() {
    let f = setup();
    let db = &f.db;
    let a = create(db, "Inspect the logs", &f.river);
    let b = create(db, "Repair migrations", &f.river);
    let mut call = working_call(&f, &f.river, &b);
    call.request_origin = Some(RequestOrigin {
        session: caller(db, &f.chief),
        message_id: f.chief.clone(),
    });
    call.peer_request = Some("handoff".into());
    let mut r = Roster::load(db).unwrap();
    let worker = r.get_mut(&f.river).unwrap();
    worker.owe_answer_for("handoff".into(), &f.chief, 1, call.request_origin.clone());
    worker.asks[0].ticket = Some(a.clone());
    r.save(db).unwrap();
    assert!(db
        .start_work_session(&f.river, &call, "codex", &Default::default())
        .unwrap_err()
        .contains("assigned ticket"));
    assert!(db.ticket(&b).unwrap().sessions.is_empty());
    let session = queue(&f, &f.river, &b, "codex").unwrap();
    let (_, mut ready) = db.take_waiting_sessions().unwrap();
    let (_, task, _) = ready.pop().unwrap();
    let msg = task.message_id.unwrap();
    assert!(db
        .working_session_prompt(&f.river, session, &msg, "Continue")
        .is_ok());
    assert!(db
        .working_session_prompt(&f.river, session, "stale", "Continue")
        .is_err());
    let actor = caller(db, &f.river);
    let mut settings = db.agent_preferences(actor).unwrap().unwrap();
    settings.plan = true;
    db.save_agent_preferences(actor, &settings).unwrap();
    assert!(db
        .working_session_prompt(&f.river, session, &msg, "Continue")
        .is_err());
    assert!(queue(&f, &f.river, &a, "codex").is_err());
    settings.plan = false;
    db.save_agent_preferences(actor, &settings).unwrap();
    finish(db, &f.river, session, TaskOutcome::Done);
    let mut r = Roster::load(db).unwrap();
    let job = r.get_mut(&f.river).unwrap().tasks.first_mut().unwrap();
    job.message_id = Some("continue".into());
    job.result = None;
    job.peer_request = call.peer_request;
    job.request_origin = call.request_origin;
    job.queued_prompt = Some("Run another job".into());
    assert!(r.save(db).is_err());
    assert!(!db.ticket(&b).unwrap().sessions[0].active());
}

#[test]
fn a_worker_gets_current_requirements_without_other_chats_or_work_log() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Repair the queue", &f.chief);
    let session = queue(&f, &f.chief, &id, "codex").unwrap();
    db.edit_work("tasks.update",&json!({"id":id,"description":"Same-time events keep their order.","criteria":["Expired claims are rejected."]})).unwrap();
    db.edit_work(
        "tasks.log",
        &json!({"id":id,"note":"Private unrelated work log"}),
    )
    .unwrap();
    let (_, mut ready) = db.take_waiting_sessions().unwrap();
    let (_, task, brief) = ready.pop().unwrap();
    let prompt = db
        .working_session_prompt(&f.chief, session, &task.message_id.unwrap(), &brief)
        .unwrap();
    assert!(prompt.contains("Same-time events keep their order."));
    assert!(prompt.contains("Expired claims are rejected."));
    assert!(prompt.contains(&id));
    assert!(!prompt.contains("Private unrelated work log") && !prompt.contains(&f.chief));
    assert!(prompt.ends_with("Test the actual fix"));
}

fn handoff(f: &Setup, id: &str) -> Call {
    let mut call = working_call(f, &f.river, id);
    call.request_origin = Some(RequestOrigin {
        session: caller(&f.db, &f.chief),
        message_id: f.chief.clone(),
    });
    call.peer_request = Some("handoff".into());
    let mut r = Roster::load(&f.db).unwrap();
    let worker = r.get_mut(&f.river).unwrap();
    worker.owe_answer_for("handoff".into(), &f.chief, 1, call.request_origin.clone());
    worker.asks[0].ticket = Some(id.to_string());
    worker.asks[0].main_assignment = true;
    r.save(&f.db).unwrap();
    call
}

#[test]
fn the_ticket_keeps_the_handoff_but_bot_reads_stay_bounded_and_manual_notes_survive() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Verify the recording", &f.river);
    handoff(&f, &id);
    let tail = "Playback still needs review.";
    let answer = format!("**Exported** a movie.\n\n{}\n{tail}", "🦀".repeat(2300));
    db.record_teammate_reply(
        &f.river,
        "handoff",
        None,
        &answer,
        crate::work::ReplySource {
            completed: true,
            ..Default::default()
        },
    )
    .unwrap();
    let note = "a".repeat(2400);
    db.edit_work("tasks.log", &json!({"id":id,"note":note}))
        .unwrap();
    let mut read = working_call(&f, &f.chief, &id);
    read.action = "tasks.read".into();
    read.input = json!({"id":id,"logLimit":2});
    let result = db.run_work_command(&f.chief, &read).unwrap();
    let log = result["log"].as_array().unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0]["text"], crate::response::limit(&answer, 2048));
    assert_eq!(log[1]["text"], note);
    let ticket = db.ticket(&id).unwrap();
    let report = &ticket.log[ticket.log.len() - 2];
    assert_eq!(report.text, answer);
    assert_eq!(report.report_from, Some(caller(db, &f.river)));
    assert!(report.long_report());
    assert!(!ticket.log.last().unwrap().long_report());
}

#[test]
fn only_a_successful_dispatch_is_quiet_and_the_final_report_still_arrives() {
    use crate::{bot::AskState, work::ReplySource};
    for (status, completed, quiet) in [
        ("in-progress", true, true),
        ("in-progress", false, false),
        ("blocked", true, false),
    ] {
        let f = setup();
        let db = &f.db;
        let id = create(db, "Verify backups", &f.river);
        let call = handoff(&f, &id);
        let (_, session, _) = db
            .start_work_session(&f.river, &call, "codex", &Default::default())
            .unwrap();
        assert_eq!(db.take_waiting_sessions().unwrap().1.len(), 1);
        db.edit_work("tasks.update", &json!({"id":id,"status":status}))
            .unwrap();
        let source = ReplySource {
            completed,
            ..Default::default()
        };
        for _ in 0..2 {
            let saved = db
                .record_teammate_reply(
                    &f.river,
                    "handoff",
                    None,
                    "Starting the backup check.",
                    source,
                )
                .unwrap();
            let ask = &saved.get(&f.river).unwrap().asks[0];
            assert_eq!(ask.state, AskState::Delegated);
            assert_eq!(ask.pending_answer().is_none(), quiet);
            assert_eq!(
                db.ticket(&id)
                    .unwrap()
                    .log
                    .iter()
                    .filter(|e| e.text == "Starting the backup check.")
                    .count(),
                usize::from(quiet)
            );
        }
        finish(db, &f.river, session.id, TaskOutcome::Done);
        let mut r = Roster::load(db).unwrap();
        let worker = r.get_mut(&f.river).unwrap();
        if !quiet {
            worker.answer_received("handoff", AskState::Delegated);
        }
        worker.tasks[0].result.as_mut().unwrap().delivered = true;
        r.save(db).unwrap();
        let saved = db
            .record_teammate_reply(
                &f.river,
                "handoff",
                Some("batch-1"),
                "The backups match.",
                ReplySource {
                    completed: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let ask = &saved.get(&f.river).unwrap().asks[0];
        assert_eq!(
            ask.pending_answer(),
            Some((AskState::Finished, "The backups match."))
        );
        assert_eq!(
            db.ticket(&id).unwrap().log.last().unwrap().text,
            "The backups match."
        );
    }
}

#[test]
fn assignment_cannot_change_hands_during_dispatch_or_before_the_owner_reports() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Verify backups", &f.river);
    let call = handoff(&f, &id);
    let reassign = || db.edit_work("tasks.update", &json!({"id":id,"owner":f.chief}));
    assert!(reassign().unwrap_err().contains("finish responding"));
    let (_, session, _) = db
        .start_work_session(&f.river, &call, "codex", &Default::default())
        .unwrap();
    db.take_waiting_sessions().unwrap();
    let source = crate::work::ReplySource {
        completed: true,
        ..Default::default()
    };
    db.record_teammate_reply(&f.river, "handoff", None, "Started", source)
        .unwrap();
    finish(db, &f.river, session.id, TaskOutcome::Done);
    assert!(reassign().unwrap_err().contains("finish responding"));
    let mut r = Roster::load(db).unwrap();
    r.get_mut(&f.river).unwrap().tasks[0]
        .result
        .as_mut()
        .unwrap()
        .delivered = true;
    r.save(db).unwrap();
    db.record_teammate_reply(&f.river, "handoff", Some("batch-1"), "Checked.", source)
        .unwrap();
    reassign().unwrap();
    assert_eq!(db.ticket(&id).unwrap().owner, f.chief);
}

#[test]
fn linked_question_cannot_be_orphaned_by_a_ticket_edit() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Define retry behavior", &f.chief);
    let mut call = working_call(&f, &f.chief, &id);
    call.request_id = "question".into();
    call.action = "user.ask".into();
    call.input = json!({"ticket":id,"question":"Retry forever?"});
    db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
        .unwrap();
    db.publish_main_action(&f.chief, &call).unwrap();
    let waiting = db.ticket(&id).unwrap();
    assert_eq!(waiting.status, Status::NeedsInput);
    for status in [
        "done",
        "cancelled",
        "in-progress",
        "todo",
        "blocked",
        "in-review",
    ] {
        assert!(db
            .edit_work("tasks.update", &json!({"id":id,"status":status}))
            .unwrap_err()
            .contains("open question"));
        assert_eq!(db.ticket(&id).unwrap(), waiting);
    }
    db.edit_work(
        "tasks.log",
        &json!({"id":id,"note":"Still waiting for a decision."}),
    )
    .unwrap();
    assert!(db.has_open_ticket_question(&id).unwrap());
    assert!(db
        .bot_question(call.session)
        .unwrap()
        .unwrap()
        .contains("Retry forever?"));
    db.settle_local_submission(&f.chief, "completed", None)
        .unwrap();
    accept_request(db, call.session, "answer");
    assert!(!db.has_open_ticket_question(&id).unwrap());
    db.edit_work("tasks.update", &json!({"id":id,"status":"done"}))
        .unwrap();
}

#[test]
fn saturated_queues_do_not_read_ineligible_tickets_or_delay_another_owner() {
    let f = setup();
    let db = &f.db;
    let first = create(db, "Add retries", &f.chief);
    let deferred = create(db, "Review migration", &f.chief);
    let other = create(db, "Update tests", &f.river);
    db.set_execution_limits(ExecutionLimits {
        global: 1,
        per_bot: 1,
    })
    .unwrap();
    queue(&f, &f.chief, &first, "codex").unwrap();
    db.take_waiting_sessions().unwrap();
    queue(&f, &f.chief, &deferred, "codex").unwrap();
    let second = queue(&f, &f.river, &other, "claude").unwrap();
    // A failed decode would prove we read a queued ticket when no slot was available.
    let key = format!("work/ticket/{deferred}");
    let original = db.setting(&key).unwrap().unwrap();
    db.save_setting(&key, "cannot decode").unwrap();
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    db.set_execution_limits(ExecutionLimits {
        global: 2,
        per_bot: 1,
    })
    .unwrap();
    let ready = db.take_waiting_sessions().unwrap().1;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].1.session, second);
    db.set_execution_limits(ExecutionLimits {
        global: 3,
        per_bot: 2,
    })
    .unwrap();
    assert!(db.take_waiting_sessions().is_err());
    db.save_setting(&key, &original).unwrap();
    db.edit_work("tasks.update", &json!({"id":deferred,"status":"blocked"}))
        .unwrap();
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    db.edit_work("tasks.update", &json!({"id":deferred,"status":"todo"}))
        .unwrap();
    assert_eq!(db.take_waiting_sessions().unwrap().1.len(), 1);
}

#[test]
fn work_tools_page_only_matching_items_and_keep_counts_and_request_identity() {
    let f = setup();
    let db = &f.db;
    let (.., e1) = db
        .edit_work_item("epics.create", &json!({"title":"Release"}))
        .unwrap();
    let (.., e2) = db
        .edit_work_item("epics.create", &json!({"title":"Search"}))
        .unwrap();
    let mut call = working_call(&f, &f.chief, "T-1");
    let request = call.request_origin.clone();
    let a = create(db, "Out of scope", &f.river);
    let b = create(db, "Retry stale reads", &f.chief);
    let c = create(db, "Retry uploads", &f.chief);
    let d = create(db, "Out of scope", &f.chief);
    for (index, id) in [&a, &b, &c, &d].into_iter().enumerate() {
        let mut t = db.ticket(id).unwrap();
        t.epic = Some(if id == &d { e2.clone() } else { e1.clone() });
        if id == &b {
            t.origin = request.clone();
        }
        t.updated_at = 10000 + index as u64;
        db.put_ticket(&t).unwrap();
    }
    queue(&f, &f.chief, &c, "codex").unwrap();
    let mut query = |action: &str, input: Value| {
        call.action = action.into();
        call.input = input;
        db.run_work_command(&f.chief, &call).unwrap()
    };
    let mut filter = json!({"owner":f.chief,"epic":e1,"status":"todo","limit":1});
    let first = query("tasks.list", filter.clone());
    assert_eq!(first["total"], 2);
    assert_eq!(first["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(first["tasks"][0]["id"], c);
    assert_eq!(first["tasks"][0]["activeSessions"], 1);
    assert_eq!(first["tasks"][0]["thisRequest"], false);
    assert!(first["tasks"][0].get("log").is_none());
    filter["offset"] = 1.into();
    let second = query("tasks.list", filter.clone());
    assert_eq!(second["tasks"][0]["id"], b);
    assert_eq!(second["tasks"][0]["thisRequest"], true);
    filter["offset"] = u64::MAX.into();
    assert_eq!(query("tasks.list", filter), json!({"tasks":[],"total":2}));
    assert_eq!(
        query("tasks.list", json!({"status":"in-progress"})),
        json!({"tasks":[],"total":0})
    );
    let epics = db.work_board().unwrap().epics;
    let e = query("epics.list", json!({"offset":1,"limit":1}));
    assert_eq!(e["total"], 2);
    assert_eq!(e["epics"].as_array().unwrap().len(), 1);
    assert_eq!(e["epics"][0]["id"], epics[1].id);
    let mut t = db.ticket(&b).unwrap();
    for seq in 1..=120 {
        t.append(&f.chief, format!("Checked {seq}"), None);
    }
    db.put_ticket(&t).unwrap();
    let latest = query("tasks.read", json!({"id":b}));
    assert_eq!(latest["logTotal"], 121);
    assert_eq!(latest["logOffset"], 0);
    assert_eq!(latest["log"].as_array().unwrap().len(), 50);
    assert_eq!(latest["log"][0]["text"], "Checked 71");
    assert_eq!(latest["log"][49]["text"], "Checked 120");
    let earlier = query("tasks.read", json!({"id":b,"logOffset":50,"logLimit":3}));
    assert_eq!(earlier["log"][0]["text"], "Checked 68");
    assert_eq!(earlier["log"][2]["text"], "Checked 70");
    assert_eq!(
        query("tasks.read", json!({"id":b,"logOffset":u64::MAX}))["log"],
        json!([])
    );
    assert_eq!(
        query("tasks.read", json!({"id":b,"logLimit":999}))["log"]
            .as_array()
            .unwrap()
            .len(),
        100
    );
    assert_eq!(db.ticket(&b).unwrap().log.len(), 121);

    // These two collections are independent. A broken, unrelated record in
    // one must not prevent listing the other.
    let key = format!("work/ticket/{a}");
    let original = db.setting(&key).unwrap().unwrap();
    db.save_setting(&key, "invalid").unwrap();
    assert_eq!(query("epics.list", json!({}))["total"], 2);
    db.save_setting(&key, &original).unwrap();
    db.save_setting(&format!("work/epic/{e1}"), "invalid")
        .unwrap();
    assert_eq!(query("tasks.list", json!({}))["total"], 4);
}

#[test]
fn archived_owner_cannot_orphan_a_pending_decision_in_chiefs_chat() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Retry uploads", &f.river);
    let mut call = working_call(&f, &f.chief, &id);
    call.request_id = "question".into();
    call.action = "user.ask".into();
    call.input = json!({"ticket":id,"question":"Keep queued work?"});
    db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
        .unwrap();
    db.publish_main_action(&f.chief, &call).unwrap();
    let chat = caller(db, &f.river);
    db.settle_local_submission(&f.river, "completed", None)
        .unwrap();
    assert!(db
        .edit_work("tasks.update", &json!({"id":id,"owner":f.chief}))
        .unwrap_err()
        .contains("open question"));
    assert!(db
        .archive_teammate(&f.river, "River", Some(chat))
        .unwrap_err()
        .contains("question"));
    assert_eq!(db.ticket(&id).unwrap().owner, f.river);
    assert!(db.has_open_ticket_question(&id).unwrap());
    db.settle_local_submission(&f.chief, "completed", None)
        .unwrap();
    accept_request(db, call.session, "answer");
    db.archive_teammate(&f.river, "River", Some(chat)).unwrap();
    assert_eq!(db.ticket(&id).unwrap().owner, f.chief);
}

fn session_call(f: &Setup, id: i64, command: &str) -> Call {
    Call {
        run_id: None,
        peer_hop: 0,
        peer_request: None,
        request_origin: Some(RequestOrigin {
            session: caller(&f.db, &f.chief),
            message_id: f.chief.clone(),
        }),
        session: caller(&f.db, &f.chief),
        action: command.into(),
        request_id: crate::bot::new_id(),
        input: if command == "sessions.send" {
            json!({"id":id,"message":"Recheck against the new schema"})
        } else {
            json!({"id":id})
        },
        reply: std::sync::mpsc::channel().0,
    }
}

#[test]
fn live_input_checks_the_current_request_but_refusal_restores_the_original_answer() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Check the export", &f.chief);
    let session = queue(&f, &f.chief, &id, "codex").unwrap();
    let (_, original, _) = db.take_waiting_sessions().unwrap().1.pop().unwrap();
    accept_request(db, session, original.message_id.as_ref().unwrap());
    let ticket = db.ticket(&id).unwrap();
    let read = || Roster::load(db).unwrap().get(&f.chief).unwrap().tasks[0].clone();
    let mut call = session_call(&f, session, "sessions.send");
    db.settle_local_submission(&f.chief, "completed", None)
        .unwrap();
    accept_request(db, call.session, "correct");

    assert!(db.prepare_work_steer(&original, &call, "stale").is_err());
    call.request_origin.as_mut().unwrap().message_id = "correct".into();
    let owner = call.session;
    call.session = caller(db, &f.river);
    assert!(db
        .prepare_work_steer(&original, &call, "wrong-bot")
        .is_err());
    call.session = owner;
    assert_eq!(read(), original);
    let (_, prompt) = db.prepare_work_steer(&original, &call, "update").unwrap();
    assert!(prompt.contains("Recheck against the new schema"));
    let updated = read();
    assert_eq!(updated.request_origin, original.request_origin);
    assert_eq!(updated.message_id.as_deref(), Some("update"));
    assert!(
        db.prepare_work_steer(&updated, &call, "overlap").is_err(),
        "a second correction cannot displace a message that never reached the worker"
    );
    assert!(db.prepare_work_steer(&original, &call, "late").is_err());
    assert!(db
        .restore_work_message(&original, "late")
        .unwrap()
        .is_none());
    assert_eq!(read(), updated);

    db.settle_local_submission("correct", "completed", None)
        .unwrap();
    accept_request(db, owner, "moved-on");
    db.restore_work_message(&original, "update")
        .unwrap()
        .unwrap();
    assert_eq!(read(), original);
    assert_eq!(db.ticket(&id).unwrap(), ticket);
    let indexed = |message: &str| {
        db.bot_work_record(
            original.request_origin.as_ref().unwrap(),
            &format!("task-{session}-{message}"),
        )
        .unwrap()
        .unwrap()
    };
    assert!(indexed("update").superseded);
    assert!(!indexed(original.message_id.as_ref().unwrap()).superseded);
}

#[test]
fn only_a_confirmed_message_in_the_running_turn_can_be_replaced() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Check the export", &f.chief);
    let session = queue(&f, &f.chief, &id, "codex").unwrap();
    let (_, start, _) = db.take_waiting_sessions().unwrap().1.pop().unwrap();
    let opening = start.message_id.as_ref().unwrap();
    let call = session_call(&f, session, "sessions.send");
    let read = || Roster::load(db).unwrap().get(&f.chief).unwrap().tasks[0].clone();
    let prepare = |message| db.prepare_work_steer(&read(), &call, message);
    assert!(prepare("premature").is_err());
    accept_request(db, session, opening);
    prepare("first").unwrap();
    let first = read();
    let receipt = db
        .begin_live_input(
            &db.test_source(session).unwrap(),
            opening,
            crate::store::SubmissionInput {
                attempt_id: "first-attempt".into(),
                user_turn_id: "first".into(),
                payload_json: "{}".into(),
                user_turn: Some(
                    json!({"id":"first","role":"user","text":"Use ten frames","internal":true}),
                ),
            },
        )
        .unwrap();
    assert!(prepare("still-unconfirmed").is_err());
    let tx = db.write_transaction().unwrap();
    db.settle_live_input(&tx, &receipt, "completed", None)
        .unwrap();
    tx.commit().unwrap();
    prepare("second").unwrap();
    db.restore_work_message(&first, "second").unwrap().unwrap();
    assert_eq!(read(), first);
    db.settle_local_submission(opening, "completed", None)
        .unwrap();
    accept_request(db, session, "unrelated");
    assert!(prepare("different-turn").is_err());
    assert_eq!(read(), first);
}

#[test]
fn stop_and_resume_commit_with_their_receipt_and_only_for_the_expected_run() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Update schema", &f.chief);
    let session = queue(&f, &f.chief, &id, "codex").unwrap();
    let read = || Roster::load(db).unwrap().get(&f.chief).unwrap().tasks[0].clone();
    let admit = |c: &Call| {
        db.admit_app_command(c.session, &c.request_id, &c.action, &c.input)
            .unwrap()
    };
    let initial = read();
    let stop = session_call(&f, session, "sessions.stop");
    let change = |task: &crate::bot::BotTask, c: &Call| db.revise_work_session(&f.chief, task, c);
    let waiting = db.ticket(&id).unwrap();
    assert!(change(&initial, &stop).is_err(), "no command receipt");
    assert_eq!(db.ticket(&id).unwrap(), waiting);
    assert_eq!(read(), initial);
    assert_eq!(admit(&stop), AppCommandAdmission::Admitted);
    let (_, value) = change(&initial, &stop).unwrap();
    assert_eq!(admit(&stop), AppCommandAdmission::Completed(Ok(value)));
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    assert!(read().result.as_ref().unwrap().delivered);
    let stopped = db.ticket(&id).unwrap();
    assert_eq!(stopped.sessions[0].state, "Stopped");
    let resume = session_call(&f, session, "sessions.send");
    let ended = read();
    assert!(change(&ended, &resume).is_err(), "no receipt");
    assert_eq!(db.ticket(&id).unwrap(), stopped);
    assert_eq!(read(), ended);
    assert_eq!(admit(&resume), AppCommandAdmission::Admitted);
    db.set_work_queue_paused(true).unwrap();
    let (_, value) = change(&ended, &resume).unwrap();
    assert!(value["note"].as_str().unwrap().contains("paused"));
    assert_eq!(admit(&resume), AppCommandAdmission::Completed(Ok(value)));
    let current = read();
    assert_ne!(current.message_id, initial.message_id);
    assert_eq!(
        current.queued_prompt.as_deref(),
        Some("Recheck against the new schema")
    );
    let stale = session_call(&f, session, "sessions.stop");
    assert_eq!(admit(&stale), AppCommandAdmission::Admitted);
    assert!(change(&initial, &stale).unwrap_err().contains("changed"));
    assert_eq!(read(), current);
    let second = Store::open_existing(&f.root.path().join("workspace.db")).unwrap();
    assert!(second.take_waiting_sessions().unwrap().1.is_empty());
    db.set_work_queue_paused(false).unwrap();
    let jobs = second.take_waiting_sessions().unwrap().1;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].1.message_id, current.message_id);
    assert_eq!(jobs[0].2, "Recheck against the new schema");
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());
    let t = db.ticket(&id).unwrap();
    assert_eq!(
        t.sessions.len(),
        1,
        "a continuation reuses its provider session"
    );
    assert_eq!(t.sessions[0].state, "Running");
    assert_eq!(
        t.log
            .iter()
            .filter(|l| l.text.starts_with("Stopped"))
            .count(),
        1
    );
}

#[test]
fn a_peer_cannot_stop_another_request_or_continue_a_handed_off_session() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Pending checks", &f.river);
    let s = queue(&f, &f.river, &id, "codex").unwrap();
    let info = || Roster::load(db).unwrap().get(&f.river).unwrap().tasks[0].clone();
    let initial = info();
    let assignment = handoff(&f, &id);
    let mut stop = session_call(&f, s, "sessions.stop");
    stop.session = assignment.session;
    stop.peer_request = assignment.peer_request;
    stop.request_origin = assignment.request_origin;
    db.admit_app_command(stop.session, &stop.request_id, &stop.action, &stop.input)
        .unwrap();
    assert!(db
        .revise_work_session(&f.river, &initial, &stop)
        .unwrap_err()
        .contains("another request"));
    assert_eq!(info(), initial);
    finish(db, &f.river, s, TaskOutcome::Done);
    let mut r = Roster::load(db).unwrap();
    let owner = r.get_mut(&f.river).unwrap();
    owner.tasks[0].result.as_mut().unwrap().delivered = true;
    owner.asks.clear();
    r.save(db).unwrap();
    db.edit_work("tasks.update", &json!({"id":id,"owner":f.chief}))
        .unwrap();
    let mut resume = session_call(&f, s, "sessions.send");
    resume.session = assignment.session;
    resume.request_origin = initial.request_origin;
    db.admit_app_command(
        resume.session,
        &resume.request_id,
        &resume.action,
        &resume.input,
    )
    .unwrap();
    let previous = info();
    assert!(db
        .revise_work_session(&f.river, &previous, &resume)
        .unwrap_err()
        .contains("current owner"));
    assert_eq!(info(), previous);
    assert_eq!(db.ticket(&id).unwrap().owner, f.chief);
}

#[test]
fn a_user_stop_survives_report_delivery_but_leaves_unrelated_work_and_new_requests_alone() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Fix sync", &f.chief);
    let session = queue(&f, &f.chief, &id, "codex").unwrap();
    db.take_waiting_sessions().unwrap();
    let sibling = queue(&f, &f.chief, &id, "codex").unwrap();
    finish(db, &f.chief, session, TaskOutcome::Stopped);
    let mut roster = Roster::load(db).unwrap();
    let stopped = &mut roster.get_mut(&f.chief).unwrap().tasks[0];
    let result = stopped.result.as_mut().unwrap();
    result.delivered = true;
    result.batch = Some("sent".into());
    roster.save(db).unwrap();

    let reopened = Store::open_existing(&f.root.path().join("workspace.db")).unwrap();
    let old = reopened.ticket(&id).unwrap();
    let count = db.sessions().unwrap().len();
    let resume = session_call(&f, session, "sessions.send");
    db.admit_app_command(
        resume.session,
        &resume.request_id,
        &resume.action,
        &resume.input,
    )
    .unwrap();
    let task = &roster.get(&f.chief).unwrap().tasks[0];
    let message = reopened
        .revise_work_session(&f.chief, task, &resume)
        .unwrap_err();
    assert!(message.contains("new request"), "{message}");
    assert_eq!(queue(&f, &f.chief, &id, "codex").unwrap_err(), message);
    assert_eq!(db.ticket(&id).unwrap(), old);
    assert_eq!(db.sessions().unwrap().len(), count);
    let launches = db.take_waiting_sessions().unwrap().1;
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].1.session, sibling);
    let other = create(db, "Fix search", &f.chief);
    queue(&f, &f.chief, &other, "codex").unwrap();

    db.settle_local_submission(&f.chief, "completed", None)
        .unwrap();
    accept_request(db, resume.session, "try-again");
    queue_for(&f, &f.chief, &id, "codex", "try-again").unwrap();
}

#[test]
fn closing_or_cancelling_releases_a_session_that_can_never_start() {
    let f = setup();
    let db = &f.db;
    let first = create(db, "First", &f.chief);
    let second = create(db, "Second", &f.chief);
    db.edit_work("tasks.update", &json!({"id":first,"status":"done"}))
        .unwrap();
    db.edit_work("tasks.update", &json!({"id":second,"dependencies":[first]}))
        .unwrap();
    let session = queue(&f, &f.chief, &second, "codex").unwrap();
    for (status, reason) in [
        ("todo", "Waiting on T-1"),
        (
            "cancelled",
            "T-1 was cancelled. Remove it from this task’s dependencies",
        ),
    ] {
        db.edit_work("tasks.update", &json!({"id":first,"status":status}))
            .unwrap();
        assert!(db.take_waiting_sessions().unwrap().1.is_empty());
        let board = db.work_board().unwrap();
        let ticket = board.tickets.iter().find(|t| t.id == second).unwrap();
        assert_eq!(ticket.waiting_on(&board.tickets).as_deref(), Some(reason));
    }
    let task = |session| {
        Roster::load(db)
            .unwrap()
            .get(&f.chief)
            .unwrap()
            .tasks
            .iter()
            .find(|t| t.session == session)
            .unwrap()
            .clone()
    };
    // Cancel only the session. The task stays open and its Bot is told.
    db.cancel_queued_session(session).unwrap();
    let result = task(session).result.unwrap();
    assert_eq!(result.outcome, TaskOutcome::Stopped);
    assert!(!result.delivered, "the owner still hears about it");
    assert_eq!(db.ticket(&second).unwrap().sessions[0].state, "Stopped");
    assert!(db.cancel_queued_session(session).is_err(), "only once");

    // Closing the task withdraws whatever is still queued with it.
    db.edit_work("tasks.update", &json!({"id":second,"dependencies":[]}))
        .unwrap();
    assert!(queue(&f, &f.chief, &second, "codex")
        .unwrap_err()
        .contains("new request"));
    let chat = caller(db, &f.chief);
    db.settle_local_submission(&f.chief, "completed", None)
        .unwrap();
    accept_request(db, chat, "retry");
    let again = queue_for(&f, &f.chief, &second, "codex", "retry").unwrap();
    db.edit_work("tasks.update", &json!({"id":second,"status":"cancelled"}))
        .unwrap();
    assert_eq!(task(again).result.unwrap().outcome, TaskOutcome::Stopped);
    assert!(db.take_waiting_sessions().unwrap().1.is_empty());

    // Work that is actually running still has to be stopped first.
    db.edit_work("tasks.update", &json!({"id":second,"status":"todo"}))
        .unwrap();
    db.settle_local_submission("retry", "completed", None)
        .unwrap();
    accept_request(db, chat, "reopen");
    let running = queue_for(&f, &f.chief, &second, "codex", "reopen").unwrap();
    assert_eq!(db.take_waiting_sessions().unwrap().1.len(), 1);
    assert!(db.cancel_queued_session(running).is_err());
    assert!(db
        .edit_work("tasks.update", &json!({"id":second,"status":"done"}))
        .is_err());
}

#[test]
fn log_entries_never_conflict_with_an_open_edit_but_status_changes_do() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Work", &f.chief);
    let opened = db.ticket(&id).unwrap().revision;
    db.edit_work(
        "tasks.log",
        &json!({"id":id,"note":"First finding","artifact":"report.md"}),
    )
    .unwrap();
    queue(&f, &f.chief, &id, "codex").unwrap();
    db.edit_work(
        "tasks.update",
        &json!({"id":id,"revision":opened,"title":"Renamed"}),
    )
    .unwrap();
    let edited = db.ticket(&id).unwrap().revision;
    db.take_waiting_sessions().unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::InProgress);
    assert!(db
        .edit_work(
            "tasks.update",
            &json!({"id":id,"revision":edited,"status":"in-review"})
        )
        .is_err());
    assert!(
        db.edit_work("tasks.update", &json!({"id":id,"status":"needs-input"}))
            .is_err(),
        "only an open question marks a task as needing input"
    );
}

#[test]
fn one_request_cannot_start_unbounded_work() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Loop", &f.chief);
    db.set_execution_limits(ExecutionLimits {
        global: 64,
        per_bot: 64,
    })
    .unwrap();
    for _ in 0..crate::work::RUNS_PER_REQUEST {
        let session = queue(&f, &f.chief, &id, "codex").unwrap();
        db.take_waiting_sessions().unwrap();
        finish(db, &f.chief, session, TaskOutcome::Done);
    }
    let sessions = db.sessions().unwrap().len();
    let error = queue(&f, &f.chief, &id, "codex").unwrap_err();
    assert!(error.contains("ask the user"), "{error}");
    assert_eq!(db.sessions().unwrap().len(), sessions, "nothing half-made");
}

#[test]
fn chief_can_review_and_rework_as_many_rounds_as_a_request_needs() {
    use crate::bot::peers;
    let f = setup();
    let roster = Roster::load(&f.db).unwrap();
    let (chief, river) = (roster.get(&f.chief).unwrap(), roster.get(&f.river).unwrap());
    let origin = Some(RequestOrigin {
        session: chief.session_id.unwrap(),
        message_id: "ask".into(),
    });
    let mut depth = 0;
    for _ in 0..12 {
        let (prompt, sent) =
            peers::request_for_main(chief, "Rework it", None, depth, "id".into(), origin.clone())
                .unwrap();
        assert_eq!(peers::origin(&prompt).unwrap().hop, 1);
        let (reply, back) = peers::reply_for(river, "Done", sent, None, origin.clone()).unwrap();
        assert!(peers::origin(&reply).is_some());
        depth = back;
    }
    // A chain that keeps going deeper still ends.
    let mut depth = 0;
    let passed = (0..12)
        .map_while(|_| {
            peers::request_for(river, "You do it", depth, "id".into(), origin.clone())
                .ok()
                .map(|(_, next)| depth = next)
        })
        .count();
    assert_eq!(passed, usize::from(peers::MAX_HOPS));
}

#[test]
fn only_the_user_or_the_main_bot_accepts_finished_work() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Fix undo", &f.river);
    let set = |owner: &str, status: &str| {
        let mut call = working_call(&f, owner, &id);
        call.action = "tasks.update".into();
        call.input = json!({"id":id,"status":status});
        call.request_id = crate::bot::new_id();
        db.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
            .unwrap();
        db.run_work_command(owner, &call)
    };
    assert!(set(&f.river, "done").unwrap_err().contains("in-review"));
    set(&f.river, "in-review").unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::InReview);
    set(&f.chief, "done").unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::Done);
    db.edit_work("tasks.update", &json!({"id":id,"status":"in-review"}))
        .unwrap();
    db.edit_work("tasks.update", &json!({"id":id,"status":"done"}))
        .unwrap();
    assert_eq!(db.ticket(&id).unwrap().status, Status::Done);
}

#[test]
fn history_grows_beside_the_ticket_and_reads_back_in_order() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Long task", &f.chief);
    let size = || {
        let raw = db.setting(&format!("{TICKET}{id}")).unwrap().unwrap();
        raw.len()
    };
    let before = size();
    for n in 0..150 {
        db.edit_work(
            "tasks.log",
            &json!({"id":id,"note":format!("Note {n} {}", "x".repeat(500))}),
        )
        .unwrap();
    }
    assert!(
        size() <= before + 4,
        "a note leaves the ticket itself alone"
    );
    let ticket = db.ticket(&id).unwrap();
    assert_eq!((ticket.log.len(), ticket.entries), (151, 151));
    assert!(ticket.log.windows(2).all(|pair| pair[0].at <= pair[1].at));
    let page = db.ticket_log(&id, 149, 151).unwrap();
    assert_eq!(page, ticket.log[149..]);
    assert!(page[1].text.starts_with("Note 149"));
    assert!(db.work_board().unwrap().tickets[0].log.is_empty());
}

#[test]
fn old_finished_sessions_leave_the_roster_but_keep_their_owner_and_ticket() {
    let f = setup();
    let db = &f.db;
    let id = create(db, "Many sessions", &f.chief);
    let mut sessions = Vec::new();
    for _ in 0..60 {
        let session = queue(&f, &f.chief, &id, "codex").unwrap();
        db.take_waiting_sessions().unwrap();
        finish(db, &f.chief, session, TaskOutcome::Done);
        sessions.push(session);
    }
    let load = || Roster::load(db).unwrap();
    assert_eq!(
        load().get(&f.chief).unwrap().tasks.len(),
        60,
        "nothing leaves before its report is delivered"
    );
    let mut roster = load();
    for task in &mut roster.get_mut(&f.chief).unwrap().tasks {
        task.result.as_mut().unwrap().delivered = true;
    }
    roster.save(db).unwrap();
    let roster = load();
    let chief = roster.get(&f.chief).unwrap();
    assert_eq!((chief.tasks.len(), chief.past_tasks.len()), (50, 10));
    assert_eq!(chief.past_tasks[0].session, sessions[0]);
    assert_eq!(chief.past_tasks[0].outcome, TaskOutcome::Done);
    assert_eq!(roster.of_task(sessions[0]).unwrap().id, f.chief);
    let owners = roster.task_owners();
    for session in sessions {
        assert_eq!(owners[&session], roster.of_task(session).unwrap().id);
    }
    if let Some(chat) = chief.session_id {
        assert!(!owners.contains_key(&chat));
    }
    let ticket = db.ticket(&id).unwrap();
    assert!(ticket.sessions.iter().all(|s| s.state == "Completed"));
    assert!(!ticket
        .log
        .iter()
        .any(|entry| entry.text.starts_with("Removed")));
}

#[test]
fn an_unedited_window_adopts_a_publication_and_an_edited_one_still_merges() {
    let f = setup();
    let db = &f.db;
    let mut idle = Roster::load(db).unwrap().fork();
    let mut editing = Roster::load(db).unwrap().fork();
    editing.get_mut(&f.chief).unwrap().specialty = "Local edit".into();
    let mut remote = Roster::load(db).unwrap();
    remote.get_mut(&f.river).unwrap().name = "Brook".into();
    let committed = remote.save_snapshot(db).unwrap();
    for (window, specialty) in [(&mut idle, ""), (&mut editing, "Local edit")] {
        assert!(window.rebase_onto(&committed).unwrap());
        assert_eq!(window.get(&f.river).unwrap().name, "Brook");
        assert_eq!(window.get(&f.chief).unwrap().specialty, specialty);
        assert!(!window.rebase_onto(&committed).unwrap());
    }
    // The adopted copy is a correct starting point for the next edit.
    idle.get_mut(&f.chief).unwrap().color = 0x123456;
    let saved = idle.save_snapshot(db).unwrap();
    assert_eq!(saved.get(&f.river).unwrap().name, "Brook");
    assert_eq!(saved.get(&f.chief).unwrap().color, 0x123456);
}
