use super::*;
use crate::{
    agent::{AccessMode, Settings},
    bot::RequestOrigin,
    store::{AppCommandAdmission, HireDecision, SubmissionInput, TeamSize},
};

pub(super) fn submit(db: &Store, session: i64, id: &str, internal: bool, accept: bool) {
    let reservation = db
        .reserve_local_submission(
            session,
            SubmissionInput {
                attempt_id: id.into(),
                user_turn_id: id.into(),
                payload_json: json!({"text":"a request"}).to_string(),
                user_turn: Some(
                    json!({"id":id,"role":"user","text":"a request","internal":internal}),
                ),
            },
        )
        .unwrap();
    assert!(reservation.created);
    assert!(db.dispatch_local_submission(id).unwrap().claimed);
    if accept {
        let tx = db.write_transaction().unwrap();
        db.accept_dispatch(&tx, session, id).unwrap();
        tx.commit().unwrap();
    }
}

pub(super) fn setup(db: &Store) -> (i64, String) {
    db.initialize_main_bot(Some("/repo")).unwrap();
    let mut roster = Roster::load(db).unwrap();
    let session = db
        .create_configured(
            "codex",
            "/repo",
            Some("Chief"),
            &Settings {
                model: Some("chosen".into()),
                effort: Some("high".into()),
                access: AccessMode::FullAccess,
                ..Default::default()
            },
        )
        .unwrap()
        .id;
    roster.bots[0].session_id = Some(session);
    roster.save(db).unwrap();
    submit(db, session, "original", false, true);
    (session, roster.bots[0].id.clone())
}

pub(super) fn command(db: &Store, session: i64, id: &str, action: &str, input: Value) -> Call {
    assert_eq!(
        db.admit_app_command(session, id, action, &input).unwrap(),
        AppCommandAdmission::Admitted
    );
    Call {
        session,
        request_id: id.into(),
        action: action.into(),
        input,
        request_origin: Some(RequestOrigin {
            session,
            message_id: "original".into(),
        }),
        run_id: None,
        peer_request: None,
        peer_hop: 0,
        reply: std::sync::mpsc::channel().0,
    }
}

pub(super) fn create(db: &Store, session: i64, id: &str) -> Call {
    command(
        db,
        session,
        id,
        "bots.create",
        json!({"name":"Patch", "specialty":"Tests for   the CLI", "reason":"We repeatedly need help validating CLI releases."}),
    )
}

pub(super) fn team_size(db: &Store) -> TeamSize {
    let team = db.team().unwrap();
    team.size(
        &Roster::load(db).unwrap(),
        db.team_lead().unwrap().as_deref(),
    )
}

fn add_teammates(db: &Store, count: usize) {
    let mut roster = Roster::load(db).unwrap();
    for _ in 0..count {
        let mut bot = roster.draft();
        bot.name = format!("Teammate {}", roster.bots.len());
        roster.create(bot).unwrap();
    }
    roster.save(db).unwrap();
}

#[test]
fn a_proposal_survives_reopen_without_adding_a_teammate_or_blocking_chief() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (session, owner) = setup(&db);
    let call = create(&db, session, "add");
    let (roster, result) = db.publish_main_action(&owner, &call).unwrap();
    assert_eq!(roster.bots.len(), 1);
    assert!(result.get("id").is_none());
    assert_eq!(result["pending"], true);
    assert_eq!(result["budget"], 5);
    assert_eq!(result["headcount"], 0);
    assert!(db.bot_question(session).unwrap().is_none());
    assert_eq!(
        db.admit_app_command(session, "add", &call.action, &call.input)
            .unwrap(),
        AppCommandAdmission::Completed(Ok(result.clone()))
    );
    assert!(db
        .publish_main_action(&owner, &create(&db, session, "duplicate"))
        .is_err());
    let ask = command(
        &db,
        session,
        "choice",
        "user.ask",
        json!({"question":"Release today?"}),
    );
    db.publish_main_action(&owner, &ask).unwrap();
    drop(db);
    let db = Store::open_vorkspace(&path).unwrap();
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 1);
    let team = db.team().unwrap();
    assert_eq!(team.proposals.len(), 1);
    let proposal = &team.proposals[0];
    assert_eq!(proposal.id, result["proposalId"]);
    let roster = db
        .review_hire(&proposal.id, HireDecision::Hire(team_size(&db)))
        .unwrap();
    assert_eq!(roster.bots.len(), 2);
    let bot = roster.get(&proposal.candidate.id).unwrap();
    assert_eq!(bot.label(), "Patch");
    assert_eq!(bot.specialty, "Tests for the CLI");
    assert_eq!(bot.created_by.as_ref(), Some(&owner));
    assert_eq!(bot.projects, roster.bots[0].projects);
    assert!(bot.session_id.is_none());
    let initial = bot.initial_configuration.as_ref().unwrap();
    assert_eq!(initial.provider, "codex");
    assert_eq!(initial.settings.model.as_deref(), Some("chosen"));
    assert_eq!(initial.settings.effort.as_deref(), Some("high"));
    assert_eq!(initial.settings.access, AccessMode::Auto);
    assert!(initial.soul.is_none() && !initial.settings.plan);
    assert_eq!(db.sessions().unwrap().len(), 1);
    assert!(db.team().unwrap().proposals.is_empty());
    assert_eq!(db.team().unwrap().history[0].action, "hired");
    assert_eq!(
        db.bot_question(session).unwrap().as_deref(),
        Some("Release today?")
    );
    assert!(db
        .review_hire(&proposal.id, HireDecision::Hire(team_size(&db)))
        .is_err());
    assert!(db.review_hire(&proposal.id, HireDecision::Decline).is_err());
}

#[test]
fn pending_hires_keep_distinct_faces_when_approved_out_of_order() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    db.publish_main_action(&owner, &create(&db, session, "first"))
        .unwrap();
    let second = command(
        &db,
        session,
        "second",
        "bots.create",
        json!({"name":"Robin","specialty":"Interface design","reason":"Help with layouts."}),
    );
    db.publish_main_action(&owner, &second).unwrap();
    let mut pending = db.team().unwrap().proposals;
    pending.sort_by_key(|p| p.candidate.name.clone());
    assert_eq!(pending.len(), 2);
    assert_ne!(pending[0].candidate.color, pending[1].candidate.color);
    assert_ne!(pending[0].candidate.shape, pending[1].candidate.shape);
    for proposal in pending.iter().rev() {
        let roster = db
            .review_hire(&proposal.id, HireDecision::Hire(team_size(&db)))
            .unwrap();
        let approved = roster.get(&proposal.candidate.id).unwrap();
        assert_eq!(approved.color, proposal.candidate.color);
        assert_eq!(approved.shape, proposal.candidate.shape);
    }
}

#[test]
fn only_an_explicit_decision_can_raise_the_five_teammate_budget() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    add_teammates(&db, 4);
    let size = team_size(&db);
    assert_eq!(
        size,
        TeamSize {
            headcount: 4,
            budget: 5
        }
    );
    let (_, result) = db
        .publish_main_action(&owner, &create(&db, session, "candidate"))
        .unwrap();
    let id = result["proposalId"].as_str().unwrap();
    // A different window claimed the fifth seat while the card was open.
    add_teammates(&db, 1);
    assert!(db.review_hire(id, HireDecision::Hire(size)).is_err());
    assert!(db
        .review_hire(id, HireDecision::Hire(team_size(&db)))
        .is_err());
    db.review_hire(id, HireDecision::Decline).unwrap();
    assert_eq!(db.team().unwrap().history[0].action, "declined");
    let repeat = db
        .publish_main_action(&owner, &create(&db, session, "repeat"))
        .unwrap_err();
    assert!(repeat.contains("declined"), "{repeat}");
    let insufficient = command(
        &db,
        session,
        "missing-case",
        "bots.create",
        json!({
            "name":"Jordan", "specialty":"Deployment", "reason":"Regular deployments"
        }),
    );
    let missing = db.publish_main_action(&owner, &insufficient).unwrap_err();
    assert!(missing.contains("evidence"), "{missing}");
    assert!(db.team().unwrap().proposals.is_empty());
    let expansion = command(
        &db,
        session,
        "expand",
        "bots.create",
        json!({
            "name":"River","specialty":"Release automation","reason":"We need permanent ownership of shipping.",
            "evidence":"The last four releases waited on signing. Existing maintainers are committed to the next migration."
        }),
    );
    let (_, result) = db.publish_main_action(&owner, &expansion).unwrap();
    assert_eq!(result["expansion"], true);
    let id = result["proposalId"].as_str().unwrap();
    assert_eq!(
        team_size(&db),
        TeamSize {
            headcount: 5,
            budget: 5
        }
    );
    // An interrupted decision changes neither budget nor membership.
    db.conn.execute_batch("CREATE TRIGGER reject_hire BEFORE DELETE ON settings WHEN OLD.key LIKE 'team-hire/%' BEGIN SELECT RAISE(ABORT,'write failure'); END;").unwrap();
    assert!(db
        .review_hire(id, HireDecision::Hire(team_size(&db)))
        .is_err());
    assert_eq!(
        team_size(&db),
        TeamSize {
            headcount: 5,
            budget: 5
        }
    );
    assert_eq!(db.team().unwrap().proposals.len(), 1);
    db.conn.execute_batch("DROP TRIGGER reject_hire").unwrap();
    db.review_hire(id, HireDecision::Hire(team_size(&db)))
        .unwrap();
    assert_eq!(
        team_size(&db),
        TeamSize {
            headcount: 6,
            budget: 6
        }
    );
}

#[test]
fn stale_or_invalid_proposals_never_add_an_identity() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    for (index, reason) in [
        Value::Null,
        json!("  "),
        json!("bad\0text"),
        json!("z".repeat(1201)),
    ]
    .into_iter()
    .enumerate()
    {
        let invalid = command(
            &db,
            session,
            &format!("invalid-{index}"),
            "bots.create",
            json!({
                "name":"Patch","specialty":"Reviews","reason":reason
            }),
        );
        assert!(db.publish_main_action(&owner, &invalid).is_err());
    }
    let (_, result) = db
        .publish_main_action(&owner, &create(&db, session, "candidate"))
        .unwrap();
    let id = result["proposalId"].as_str().unwrap();
    db.save_ui_state(r#"{"main_bot":"another"}"#).unwrap();
    assert!(db
        .review_hire(id, HireDecision::Hire(team_size(&db)))
        .is_err());
    assert!(db.review_hire(id, HireDecision::Decline).is_err());
    assert_eq!(db.team().unwrap().history.len(), 1);
    assert_eq!(db.team().unwrap().history[0].action, "expired");
    assert!(db.team().unwrap().proposals.is_empty());
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 1);
}

#[test]
fn changing_the_main_bot_releases_the_name_and_seat_even_after_switching_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("team.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (session, owner) = setup(&db);
    add_teammates(&db, 4);
    let (_, proposed) = db
        .publish_main_action(&owner, &create(&db, session, "candidate"))
        .unwrap();
    let id = proposed["proposalId"].as_str().unwrap();
    let same = json!({"main_bot":owner,"other":"layout change"}).to_string();
    assert!(!db.save_ui_state_with_hires(&same).unwrap());
    assert_eq!(db.team().unwrap().proposals.len(), 1);
    let other = Roster::load(&db).unwrap().bots[1].id.clone();
    let changed = json!({"main_bot":other}).to_string();
    db.conn.execute_batch("CREATE TRIGGER refuse_expiry BEFORE DELETE ON settings WHEN OLD.key LIKE 'team-hire/%' BEGIN SELECT RAISE(ABORT,'hold'); END;").unwrap();
    assert!(db.save_ui_state(&changed).is_err());
    assert_eq!(db.team_lead().unwrap().as_ref(), Some(&owner));
    assert_eq!(db.team().unwrap().proposals.len(), 1);
    assert!(db.team().unwrap().history.is_empty());
    db.conn.execute_batch("DROP TRIGGER refuse_expiry").unwrap();
    assert!(db.save_ui_state_with_hires(&changed).unwrap());
    assert!(!db.save_ui_state_with_hires(&same).unwrap());
    drop(db);
    let db = Store::open_existing(&path).unwrap();
    let team = db.team().unwrap();
    assert!(team.proposals.is_empty());
    assert_eq!(team.history.len(), 1);
    assert_eq!(team.history[0].action, "expired");
    assert_eq!(team.history[0].name, "Patch");
    assert!(db
        .review_hire(id, HireDecision::Hire(team_size(&db)))
        .is_err());
    let (_, fresh) = db
        .publish_main_action(&owner, &create(&db, session, "candidate-again"))
        .unwrap();
    assert_ne!(fresh["proposalId"], proposed["proposalId"]);
    assert_eq!(fresh["expansion"], false);
    assert_eq!(team_size(&db).headcount, 4);
}

#[test]
fn replacing_the_chat_retires_its_proposal_and_closes_the_linked_question() {
    use crate::work::Status;
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    let (_, proposed) = db
        .publish_main_action(&owner, &create(&db, session, "candidate"))
        .unwrap();
    let (_, ticket) = db
        .edit_work_item("tasks.create", &json!({"title":"Check the parser"}))
        .unwrap();
    let question = command(
        &db,
        session,
        "ask",
        "user.ask",
        json!({"ticket":ticket,"question":"Should unknown fields fail validation?"}),
    );
    db.publish_main_action(&owner, &question).unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    let mut roster = Roster::load(&db).unwrap();
    roster.get_mut(&owner).unwrap().name = "New name".into();
    roster.save(&db).unwrap();
    assert_eq!(db.team().unwrap().proposals.len(), 1);
    assert_eq!(db.ticket(&ticket).unwrap().status, Status::NeedsInput);
    roster.get_mut(&owner).unwrap().session_id = None;
    roster.save(&db).unwrap();
    assert!(db.bot_question(session).unwrap().is_none());
    let t = db.ticket(&ticket).unwrap();
    assert_eq!(t.status, Status::Blocked);
    assert_eq!(t.log.last().unwrap().actor, "system");
    let team = db.team().unwrap();
    assert!(team.proposals.is_empty());
    assert_eq!(team.history[0].action, "expired");
    let new_chat = db.create("codex", "/repo").unwrap().id;
    roster.get_mut(&owner).unwrap().session_id = Some(new_chat);
    roster.save(&db).unwrap();
    submit(&db, new_chat, "fresh", false, true);
    let mut call = create(&db, new_chat, "candidate-again");
    call.request_origin.as_mut().unwrap().message_id = "fresh".into();
    let (_, fresh) = db.publish_main_action(&owner, &call).unwrap();
    assert_ne!(fresh["proposalId"], proposed["proposalId"]);
    assert_eq!(db.team().unwrap().proposals.len(), 1);
}

#[test]
fn archive_and_restore_keep_identity_saved_documents_and_chat_without_a_new_grant() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (_, lead) = setup(&db);
    let mut roster = Roster::load(&db).unwrap();
    let mut bot = roster.draft();
    bot.name = "Patch".into();
    let id = bot.id.clone();
    let session = db.create("codex", "/repo").unwrap().id;
    bot.session_id = Some(session);
    roster.hidden_sessions.push(session);
    roster.create(bot).unwrap();
    roster.save(&db).unwrap();
    db.conn.execute("INSERT INTO bot_documents(bot_id,id,kind,title,summary,body,created_at,updated_at) VALUES(?1,'doc','document','Saved','Brief','Kept',12,12)",[&id]).unwrap();
    let memory = "Remember the CLI parser decisions.";
    let root = crate::store::bot_root(&db);
    crate::bot::files::save(&root, &id, "MEMORY.md", memory, None).unwrap();
    let (_, ticket) = db
        .edit_work_item(
            "tasks.create",
            &json!({"title":"Implement flags","owner":id}),
        )
        .unwrap();
    let current = db.archive_teammate(&id, "Patch", Some(session)).unwrap();
    assert_eq!(current.bots[0].id, lead);
    assert_eq!(db.ticket(&ticket).unwrap().owner, lead);
    assert!(db
        .ticket(&ticket)
        .unwrap()
        .log
        .last()
        .unwrap()
        .text
        .contains("archived"));
    assert!(db.bot_documents().unwrap().is_empty());
    assert!(db.session(session).unwrap().is_some());
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    db.update_filesystem(Vec::new(), Some("/repo".to_owned()))
        .unwrap();
    drop(db);
    let db = Store::open_vorkspace(&path).unwrap();
    let team = db.team().unwrap();
    assert_eq!(team.archived.len(), 1);
    let saved = &team.archived[0];
    assert_eq!(saved.id, id);
    assert!(db
        .restore_teammate(&id, saved.at + 1, team_size(&db))
        .is_err());
    let returned = db.restore_teammate(&id, saved.at, team_size(&db)).unwrap();
    assert_eq!(returned.get(&id).unwrap().session_id, Some(session));
    assert_eq!(
        db.ticket(&ticket).unwrap().owner,
        lead,
        "restoration must not reclaim work"
    );
    assert_eq!(
        crate::bot::files::read(&crate::store::bot_root(&db), &id, "MEMORY.md")
            .unwrap()
            .text
            .as_deref(),
        Some(memory)
    );
    assert!(returned.get(&id).unwrap().projects.is_empty());
    assert_eq!(db.bot_documents().unwrap()[&id][0].id, "doc");
    assert_eq!(db.bot_document(&id, "doc").unwrap().1, "Kept");
    assert!(db.restore_teammate(&id, saved.at, team_size(&db)).is_err());
    assert!(db.team().unwrap().archived.is_empty());
}

#[test]
fn stale_confirmations_and_unfinished_work_block_archival() {
    use crate::bot::{BotTask, TaskOutcome, TaskResult};
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (_, lead) = setup(&db);
    let mut roster = Roster::load(&db).unwrap();
    let mut worker = roster.draft();
    worker.name = "Keeper".into();
    let id = worker.id.clone();
    let chat = db.create("codex", "/repo").unwrap().id;
    let session = db.create("codex", "/repo").unwrap().id;
    worker.session_id = Some(chat);
    roster.create(worker).unwrap();
    roster.save(&db).unwrap();
    assert!(db.archive_teammate(&id, "old name", Some(chat)).is_err());
    assert!(db.archive_teammate(&id, "Keeper", Some(session)).is_err());
    let archive = || db.archive_teammate(&id, "Keeper", Some(chat));
    submit(&db, chat, "busy", false, true);
    assert!(archive().is_err());
    db.settle_local_submission("busy", "completed", None)
        .unwrap();
    roster
        .get_mut(&id)
        .unwrap()
        .owe_answer("peer".into(), &lead, 0);
    roster.save(&db).unwrap();
    assert!(archive().is_err());
    roster
        .get_mut(&id)
        .unwrap()
        .answer_ask("peer", None, "Done");
    roster.save(&db).unwrap();
    assert!(archive().is_err());
    roster
        .get_mut(&id)
        .unwrap()
        .answer_received("peer", crate::bot::AskState::Finished);
    roster.get_mut(&id).unwrap().tasks.push(BotTask {
        ticket: None,
        queued_prompt: Some("Waiting for a session".into()),
        session,
        request_origin: None,
        title: "Test".into(),
        started_at: 1,
        message_id: None,
        peer_request: None,
        peer_hop: 0,
        result: None,
    });
    roster.save(&db).unwrap();
    assert!(archive().is_err());
    roster.get_mut(&id).unwrap().tasks[0].queued_prompt = None;
    roster.save(&db).unwrap();
    assert!(archive().is_err());
    roster.get_mut(&id).unwrap().tasks[0].result = Some(TaskResult {
        outcome: TaskOutcome::Done,
        finished_at: 2,
        summary: "Done".into(),
        end_row: None,
        history_revision: None,
        batch: None,
        delivered: false,
    });
    roster.save(&db).unwrap();
    assert!(archive().is_err());
    roster.get_mut(&id).unwrap().tasks[0]
        .result
        .as_mut()
        .unwrap()
        .delivered = true;
    roster.save(&db).unwrap();
    submit(&db, session, "resumed", false, true);
    assert!(archive().is_err());
    db.settle_local_submission("resumed", "completed", None)
        .unwrap();
    assert!(db.team().unwrap().archived.is_empty());
    assert!(archive().unwrap().get(&id).is_none());
}

#[test]
fn failed_command_completion_rolls_back_the_roster_and_question() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    db.conn
        .execute_batch(
            "CREATE TRIGGER reject_receipt BEFORE UPDATE ON app_command_receipts
        BEGIN SELECT RAISE(ABORT,'write failure'); END;",
        )
        .unwrap();
    let call = create(&db, session, "create");
    assert!(db.publish_main_action(&owner, &call).is_err());
    assert!(db.team().unwrap().proposals.is_empty());
    let ask = command(
        &db,
        session,
        "choice",
        "user.ask",
        json!({"question":"Should we ship?"}),
    );
    assert!(db.publish_main_action(&owner, &ask).is_err());
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 1);
    assert!(db.bot_question(session).unwrap().is_none());
}

#[test]
fn a_question_survives_reopen_and_only_an_accepted_reply_in_the_same_chat_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (session, owner) = setup(&db);
    let ask = command(
        &db,
        session,
        "ask",
        "user.ask",
        json!({"question":"Table or JSON?"}),
    );
    db.publish_main_action(&owner, &ask).unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    drop(db);
    let db = Store::open_vorkspace(&path).unwrap();
    let another = command(
        &db,
        session,
        "repeat",
        "user.ask",
        json!({"question":"Different?"}),
    );
    assert!(db.publish_main_action(&owner, &another).is_err());
    assert!(db
        .publish_main_action(&owner, &create(&db, session, "while-waiting"))
        .is_err());
    let other = db.create("codex", "/repo").unwrap().id;
    submit(&db, other, "other", false, true);
    submit(&db, session, "automatic", true, true);
    db.settle_local_submission("automatic", "completed", None)
        .unwrap();
    assert_eq!(
        db.bot_question(session).unwrap().as_deref(),
        Some("Table or JSON?")
    );
    submit(&db, session, "human", false, false);
    assert!(db.bot_question(session).unwrap().is_some());
    let tx = db.write_transaction().unwrap();
    db.accept_dispatch(&tx, session, "human").unwrap();
    tx.rollback().unwrap();
    assert!(db.bot_question(session).unwrap().is_some());
    let tx = db.write_transaction().unwrap();
    db.accept_dispatch(&tx, session, "human").unwrap();
    tx.commit().unwrap();
    assert!(db.bot_question(session).unwrap().is_none());
}

#[test]
fn queued_commands_cannot_apply_a_stale_question_after_confirmed_live_input() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    let old = command(
        &db,
        session,
        "stale",
        "user.ask",
        json!({"question":"Old choice?"}),
    );
    let next = db
        .begin_live_input(
            &db.test_source(session).unwrap(),
            "original",
            SubmissionInput {
                attempt_id: "update".into(),
                user_turn_id: "changed".into(),
                payload_json: json!({"text":"Do this instead"}).to_string(),
                user_turn: Some(json!({"id":"changed","role":"user","text":"Do this instead"})),
            },
        )
        .unwrap();
    let tx = db.write_transaction().unwrap();
    db.settle_live_input(&tx, &next, "completed", None).unwrap();
    tx.commit().unwrap();
    assert!(db.publish_main_action(&owner, &old).is_err());
    assert!(db.bot_question(session).unwrap().is_none());
    let mut new = create(&db, session, "apply");
    new.request_origin.as_mut().unwrap().message_id = "changed".into();
    db.publish_main_action(&owner, &new).unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    submit(&db, session, "automatic", true, true);
    db.check_main_request(old.request_origin.as_ref().unwrap())
        .unwrap();
}

#[test]
fn chief_can_only_append_an_item_and_get_a_receipt_once() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    db.edit_action_item(crate::store::ActionEdit::Add {
        title: "Personal".into(),
        due: None,
    })
    .unwrap();
    let before = db.action_items().unwrap();
    let action = "home.add_item";
    let input = json!({"title":"Check release branch","date":"2028-02-29","time":"2:30 pm"});
    assert!(!crate::bot::api::is_read_only(action));
    let call = command(&db, session, "add", action, input.clone());
    let (_, receipt) = db.publish_main_action(&owner, &call).unwrap();
    assert_eq!(receipt, json!({"added":true}));
    assert_eq!(
        db.admit_app_command(session, "add", action, &input)
            .unwrap(),
        AppCommandAdmission::Completed(Ok(receipt))
    );
    // Even a second execution with a spent admission must roll back.
    assert!(db.publish_main_action(&owner, &call).is_err());
    let saved = db.action_items().unwrap();
    assert_eq!(&saved[1..], before);
    assert_eq!(saved[0].title, "Check release branch");
    assert_eq!(saved[0].due.as_deref(), Some("2028-02-29 14:30"));
    assert!(!saved[0].done);
    for extra in ["id", "done", "send", "owner", "ticket"] {
        let mut bad = input.clone();
        bad[extra] = json!("other");
        let call = command(&db, session, extra, action, bad);
        assert!(db.publish_main_action(&owner, &call).is_err());
    }
    for (n, invalid) in [
        json!({}),
        json!({"title":"bad\nitem"}),
        json!({"title":"a".repeat(241)}),
        json!({"title":"a","date":"2028-02-30"}),
        json!({"title":"a","date":"2028-02-29 14:00"}),
        json!({"title":"a","time":null}),
        json!({"title":"a","time":""}),
        json!({"title":"a","time":"24:01"}),
    ]
    .into_iter()
    .enumerate()
    {
        let call = command(&db, session, &format!("bad-{n}"), action, invalid);
        assert!(db.publish_main_action(&owner, &call).is_err());
    }
    for name in ["list", "read", "update", "delete", "toggle", "send"] {
        let other = format!("home.{name}");
        assert!(crate::bot::api::validate(&other, &json!({})).is_err());
    }
    assert_eq!(db.action_items().unwrap(), saved);
}

#[test]
fn sending_an_item_checks_the_current_chat_question_and_exact_item() {
    use crate::store::ActionEdit;
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    db.edit_action_item(ActionEdit::Add {
        title: "Check release notes".into(),
        due: None,
    })
    .unwrap();
    let item = db.action_items().unwrap().remove(0);
    let reader = Store::read_vorkspace(db.database_path()).unwrap();
    reader.check_action_send(&item, &owner, session).unwrap();
    assert!(reader.check_action_send(&item, "other", session).is_err());
    db.edit_action_item(ActionEdit::Update {
        before: item.clone(),
        title: item.title.clone(),
        due: Some("2027-03-01".into()),
    })
    .unwrap();
    assert!(reader.check_action_send(&item, &owner, session).is_err());
    let updated = db.action_items().unwrap().remove(0);
    db.save_setting(&question_key(session), "Which branch?")
        .unwrap();
    assert!(reader
        .check_action_send(&updated, &owner, session)
        .unwrap_err()
        .contains("question"));
    assert_eq!(db.action_items().unwrap(), [updated]);
}

#[test]
fn personal_items_require_a_current_direct_writable_request_to_chief() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    let mut call = command(
        &db,
        session,
        "check",
        "home.add_item",
        json!({"title":"Review"}),
    );
    assert!(db.publish_main_action("other", &call).is_err());
    call.peer_request = Some("peer".into());
    assert!(db.publish_main_action(&owner, &call).is_err());
    call.peer_request = None;
    for settings in [
        Settings {
            plan: true,
            ..Default::default()
        },
        Settings {
            access: AccessMode::ReadOnly,
            ..Default::default()
        },
    ] {
        db.save_agent_preferences(session, &settings).unwrap();
        assert!(db.publish_main_action(&owner, &call).is_err());
    }
    db.save_agent_preferences(session, &Settings::default())
        .unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    submit(&db, session, "report", true, true);
    db.check_main_request(call.request_origin.as_ref().unwrap())
        .unwrap();
    assert!(db.publish_main_action(&owner, &call).is_err());
    assert!(db.action_items().unwrap().is_empty());
    db.settle_local_submission("report", "completed", None)
        .unwrap();
    submit(&db, session, "user", false, true);
    call.request_origin.as_mut().unwrap().message_id = "user".into();
    db.publish_main_action(&owner, &call).unwrap();
    assert_eq!(db.action_items().unwrap()[0].due, None);
}

#[test]
fn only_a_follow_up_delivered_to_the_current_turn_can_add_a_personal_item() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    // A separate completed request in the same chat is not a live input.
    submit(&db, session, "separate", false, true);
    db.settle_local_submission("separate", "completed", None)
        .unwrap();
    let mut call = command(
        &db,
        session,
        "add",
        "home.add_item",
        json!({"title":"Check the build"}),
    );
    call.request_origin.as_mut().unwrap().message_id = "separate".into();
    assert!(db.publish_main_action(&owner, &call).is_err());
    let steer = db
        .begin_live_input(
            &db.test_source(session).unwrap(),
            "original",
            SubmissionInput {
                attempt_id: "current-input".into(),
                user_turn_id: "current".into(),
                payload_json: "{}".into(),
                user_turn: Some(
                    json!({"id":"current","role":"user","text":"Add Check the build to my list"}),
                ),
            },
        )
        .unwrap();
    call.request_origin.as_mut().unwrap().message_id = "current".into();
    assert!(db.publish_main_action(&owner, &call).is_err());
    let tx = db.write_transaction().unwrap();
    db.settle_live_input(&tx, &steer, "completed", None)
        .unwrap();
    tx.commit().unwrap();
    db.publish_main_action(&owner, &call).unwrap();
    assert_eq!(db.action_items().unwrap().len(), 1);
}

#[test]
fn published_actions_recheck_the_current_role_request_and_access() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, owner) = setup(&db);
    let mut call = create(&db, session, "add");
    assert!(db.publish_main_action("other", &call).is_err());
    call.peer_request = Some("peer".into());
    assert!(db.publish_main_action(&owner, &call).is_err());
    call.peer_request = None;
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    submit(&db, session, "report", true, true);
    call.request_origin.as_mut().unwrap().message_id = "report".into();
    assert!(db.publish_main_action(&owner, &call).is_err());
    call.request_origin.as_mut().unwrap().message_id = "original".into();
    for settings in [
        Settings {
            plan: true,
            ..Default::default()
        },
        Settings {
            access: AccessMode::ReadOnly,
            ..Default::default()
        },
    ] {
        db.save_agent_preferences(session, &settings).unwrap();
        assert!(db.publish_main_action(&owner, &call).is_err());
    }
    db.save_agent_preferences(session, &Settings::default())
        .unwrap();
    db.save_ui_state(r#"{"main_bot":"someone-else"}"#).unwrap();
    assert!(db.publish_main_action(&owner, &call).is_err());
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 1);
}

#[test]
fn linked_questions_resume_once_on_human_acceptance_and_respect_dependencies() {
    use crate::work::Status;
    for dependency in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let db = Store::open_vorkspace(&root.path().join("question.db")).unwrap();
        let (session, owner) = setup(&db);
        let (_, first) = db
            .edit_work_item("tasks.create", &json!({"title":"Repair queues"}))
            .unwrap();
        let mut deps = Vec::new();
        if dependency {
            deps.push(first);
        }
        let (_, id) = db
            .edit_work_item(
                "tasks.create",
                &json!({"title":"Migrate jobs","dependencies":deps}),
            )
            .unwrap();
        let ask = command(
            &db,
            session,
            "ask",
            "user.ask",
            json!({"ticket":id,"question":"Should retries keep the original order?"}),
        );
        db.publish_main_action(&owner, &ask).unwrap();
        assert!(db.bot_question(session).unwrap().unwrap().starts_with(&id));
        let waiting = db.ticket(&id).unwrap();
        assert_eq!(waiting.status, Status::NeedsInput);
        db.settle_local_submission("original", "completed", None)
            .unwrap();
        submit(&db, session, "automatic", true, true);
        db.settle_local_submission("automatic", "completed", None)
            .unwrap();
        submit(&db, session, "answer", false, false);
        assert_eq!(db.ticket(&id).unwrap(), waiting);
        let tx = db.write_transaction().unwrap();
        db.accept_dispatch(&tx, session, "answer").unwrap();
        tx.commit().unwrap();
        let t = db.ticket(&id).unwrap();
        assert_eq!(
            t.status,
            if dependency {
                Status::Blocked
            } else {
                Status::InProgress
            }
        );
        assert_eq!(t.revision, waiting.revision + 1);
        assert_eq!(t.log.last().unwrap().actor, "user");
        assert!(!t.log.iter().any(|entry| entry.text.contains("a request")));
        assert!(db
            .setting(&format!("ticket-question/{session}"))
            .unwrap()
            .is_none());
        assert!(db.bot_question(session).unwrap().is_none());
    }
}

#[test]
fn a_second_conversation_cannot_open_the_same_ticket_question() {
    let root = tempfile::tempdir().unwrap();
    let db = Store::open_vorkspace(&root.path().join("question.db")).unwrap();
    let (session, owner) = setup(&db);
    let (_, id) = db
        .edit_work_item("tasks.create", &json!({"title":"Review patch"}))
        .unwrap();
    db.save_setting("ticket-question/100", &id).unwrap();
    let ask = command(
        &db,
        session,
        "ask",
        "user.ask",
        json!({"ticket":id,"question":"Keep the old API?"}),
    );
    assert!(db
        .publish_main_action(&owner, &ask)
        .unwrap_err()
        .contains("already waiting"));
    assert_eq!(db.ticket(&id).unwrap().revision, 1);
}

#[test]
fn a_reply_needs_the_questions_boundary_in_the_same_chat() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, _) = setup(&db);
    let other = db.create("codex", "/elsewhere").unwrap().id;
    submit(&db, other, "other-chat", false, true);
    db.save_setting(&question_key(session), "Review?").unwrap();
    submit(&db, session, "human", false, true);
    assert!(db.bot_question(session).unwrap().is_some());
    db.save_setting(&question_boundary(session), "other-chat")
        .unwrap();
    db.clear_answered_question(session, "human").unwrap();
    assert!(db.bot_question(session).unwrap().is_some());
    db.save_setting(&question_boundary(session), "original")
        .unwrap();
    db.clear_answered_question(session, "human").unwrap();
    assert!(db.bot_question(session).unwrap().is_none());
}

#[test]
fn a_late_receipt_cannot_answer_a_question_posted_after_the_message_was_sent() {
    use crate::work::Status;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("live-reply.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (session, chief) = setup(&db);
    let (_, first) = db
        .edit_work_item("tasks.create", &json!({"title":"Migrate the API"}))
        .unwrap();
    let (_, second) = db
        .edit_work_item("tasks.create", &json!({"title":"Update the client"}))
        .unwrap();
    let send = |db: &Store, id: &str| {
        db.begin_live_input(
            &db.test_source(session).unwrap(),
            "original",
            SubmissionInput {
                attempt_id: id.into(),
                user_turn_id: id.into(),
                payload_json: json!({"text":id}).to_string(),
                user_turn: Some(json!({"id":id,"role":"user","text":id})),
            },
        )
        .unwrap()
    };
    let confirm = |db: &Store, receipt: &crate::store::SubmissionReceipt| {
        let tx = db.write_transaction().unwrap();
        db.settle_live_input(&tx, receipt, "completed", None)
            .unwrap();
        tx.commit().unwrap();
    };
    let before = send(&db, "unrelated");
    let ask = command(
        &db,
        session,
        "api",
        "user.ask",
        json!({"ticket":first,"question":"Keep version one?"}),
    );
    db.publish_main_action(&chief, &ask).unwrap();
    let waiting = db.ticket(&first).unwrap();
    drop(db);
    let db = Store::open_vorkspace(&path).unwrap();
    confirm(&db, &before);
    assert_eq!(db.ticket(&first).unwrap(), waiting);
    assert!(db
        .bot_question(session)
        .unwrap()
        .unwrap()
        .starts_with(&first));

    let answer = send(&db, "keep");
    confirm(&db, &answer);
    let answered = db.ticket(&first).unwrap();
    assert_eq!(answered.status, Status::InProgress);
    assert!(db.bot_question(session).unwrap().is_none());

    let mut ask = command(
        &db,
        session,
        "client",
        "user.ask",
        json!({"ticket":second,"question":"Ship a compatibility shim?"}),
    );
    ask.request_origin.as_mut().unwrap().message_id = "keep".into();
    db.publish_main_action(&chief, &ask).unwrap();
    let waiting = db.ticket(&second).unwrap();
    // A repeated settlement is idempotent for the receipt. It cannot be
    // counted as another decision on the next task.
    confirm(&db, &answer);
    assert_eq!(db.ticket(&second).unwrap(), waiting);
    assert!(db
        .bot_question(session)
        .unwrap()
        .unwrap()
        .starts_with(&second));
    confirm(&db, &send(&db, "ship"));
    assert_eq!(db.ticket(&second).unwrap().status, Status::InProgress);
    assert_eq!(db.ticket(&first).unwrap(), answered);
    assert!(db.bot_question(session).unwrap().is_none());
}

#[test]
fn deleting_a_chat_expires_its_hire_before_the_roster_binding_is_refreshed() {
    let mut db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (chat, chief) = setup(&db);
    let (_, hire) = db
        .publish_main_action(&chief, &create(&db, chat, "hire"))
        .unwrap();
    let (_, ticket) = db
        .edit_work_item("tasks.create", &json!({"title":"Package the release"}))
        .unwrap();
    let ask = command(
        &db,
        chat,
        "ask",
        "user.ask",
        json!({"ticket":ticket,"question":"Keep the old installer?"}),
    );
    db.publish_main_action(&chief, &ask).unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    db.conn
        .execute_batch(
            "CREATE TRIGGER keep_chat BEFORE DELETE ON sessions
         BEGIN SELECT RAISE(ABORT, 'delete failed'); END;",
        )
        .unwrap();
    assert!(db.delete(chat).is_err());
    assert!(db.has_open_ticket_question(&ticket).unwrap());
    assert!(db.setting(&question_boundary(chat)).unwrap().is_some());
    assert_eq!(db.team().unwrap().proposals.len(), 1);
    assert!(db.team().unwrap().history.is_empty());
    db.conn.execute_batch("DROP TRIGGER keep_chat").unwrap();
    db.delete(chat).unwrap();

    assert!(!db.has_open_ticket_question(&ticket).unwrap());
    assert!(db.setting(&question_boundary(chat)).unwrap().is_none());
    assert_eq!(
        db.ticket(&ticket).unwrap().status,
        crate::work::Status::Blocked
    );
    let stale = hire["proposalId"].as_str().unwrap();
    assert!(db
        .review_hire(stale, HireDecision::Hire(team_size(&db)))
        .is_err());
    assert!(db.team().unwrap().proposals.is_empty());
    assert_eq!(db.team().unwrap().history[0].action, "expired");
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 1);
}

#[test]
fn two_saved_questions_and_a_declined_hire_resolve_independently() {
    use crate::work::Status;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("decisions.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let (first_chat, first_lead) = setup(&db);
    let second_chat = db.create("codex", "/repo").unwrap().id;
    db.save_agent_preferences(second_chat, &Settings::default())
        .unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let mut bot = roster.draft();
    bot.name = "River".into();
    bot.session_id = Some(second_chat);
    let second_lead = roster.create(bot).unwrap().id.clone();
    roster.save(&db).unwrap();
    let (_, first) = db
        .edit_work_item("tasks.create", &json!({"title":"Build the migration"}))
        .unwrap();
    let (_, second) = db
        .edit_work_item(
            "tasks.create",
            &json!({"title":"Ship the client","owner":second_lead}),
        )
        .unwrap();
    let ask = command(
        &db,
        first_chat,
        "migrate",
        "user.ask",
        json!({"ticket":first,"question":"Keep both versions?"}),
    );
    db.publish_main_action(&first_lead, &ask).unwrap();
    db.settle_local_submission("original", "completed", None)
        .unwrap();
    db.save_ui_state(&json!({"main_bot":second_lead}).to_string())
        .unwrap();
    submit(&db, second_chat, "client", false, true);
    let for_client = |mut call: Call| {
        call.request_origin.as_mut().unwrap().message_id = "client".into();
        call
    };
    let proposal = for_client(create(&db, second_chat, "hire"));
    let (_, hire) = db.publish_main_action(&second_lead, &proposal).unwrap();
    let ask = for_client(command(
        &db,
        second_chat,
        "release",
        "user.ask",
        json!({"ticket":second,"question":"Keep both versions?"}),
    ));
    db.publish_main_action(&second_lead, &ask).unwrap();
    db.settle_local_submission("client", "completed", None)
        .unwrap();
    drop(db);

    let db = Store::open_vorkspace(&path).unwrap();
    let before = db.ticket(&first).unwrap();
    let other = db.ticket(&second).unwrap();
    assert_eq!(before.status, Status::NeedsInput);
    assert_eq!(other.status, Status::NeedsInput);
    let id = hire["proposalId"].as_str().unwrap();
    db.review_hire(id, HireDecision::Decline).unwrap();
    assert!(db
        .review_hire(id, HireDecision::Hire(team_size(&db)))
        .is_err());
    assert_eq!(db.ticket(&first).unwrap(), before);
    assert_eq!(db.ticket(&second).unwrap(), other);
    assert!(db
        .bot_question(first_chat)
        .unwrap()
        .unwrap()
        .starts_with(&first));
    assert!(db
        .bot_question(second_chat)
        .unwrap()
        .unwrap()
        .starts_with(&second));

    submit(&db, second_chat, "reply-second", false, true);
    let resolved = db.ticket(&second).unwrap();
    assert_eq!(resolved.status, Status::InProgress);
    assert_eq!(db.ticket(&first).unwrap(), before);
    assert!(db.has_open_ticket_question(&first).unwrap());
    assert!(!db.has_open_ticket_question(&second).unwrap());

    submit(&db, first_chat, "reply-first", false, true);
    assert_eq!(db.ticket(&second).unwrap(), resolved);
    assert_eq!(db.ticket(&first).unwrap().status, Status::InProgress);
    assert!(!db.has_open_ticket_question(&first).unwrap());
    assert_eq!(db.team().unwrap().history[0].action, "declined");
    assert_eq!(Roster::load(&db).unwrap().bots.len(), 2);
}
