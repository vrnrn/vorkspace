use super::*;
use crate::{
    agent::{Settings, TurnInfo},
    store::{Prompt, SubmissionInput},
    transcript::Row,
};

struct Fixture {
    _directory: tempfile::TempDir,
    store: Store,
    project: String,
    lead: String,
    workers: Vec<String>,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let project = std::fs::canonicalize(project)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let store = Store::test(&directory.path().join("data.db")).unwrap();
    let mut roster = Roster::default();
    for name in ["Lead", "First worker", "Second worker"] {
        let session = store.create("codex", &project).unwrap().id;
        roster.bots.push(Bot {
            name: name.into(),
            session_id: Some(session),
            projects: vec![project.clone()],
            ..Bot::default()
        });
    }
    roster.save(&store).unwrap();
    Fixture {
        _directory: directory,
        store,
        project,
        lead: roster.bots[0].id.clone(),
        workers: roster.bots[1..].iter().map(|bot| bot.id.clone()).collect(),
    }
}

fn draft(f: &Fixture) -> BotGoalDraft {
    BotGoalDraft {
        project: f.project.clone(),
        lead_bot_id: f.lead.clone(),
        worker_bot_ids: f.workers.clone(),
        collect_questions: false,
        goal: "Review the release".into(),
        done_when: "Each concern has evidence".into(),
    }
}

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

fn complete(store: &Store, dispatch: &BotGoalDispatch, answer: &str, outcome: &str) {
    let attempt = format!("attempt-{}", dispatch.message_id);
    store.reserve_local_submission(dispatch.session,SubmissionInput {attempt_id:attempt.clone(),user_turn_id:dispatch.message_id.clone(),payload_json:serde_json::json!({"prompt":dispatch.prompt}).to_string(),user_turn:Some(serde_json::json!({"id":dispatch.message_id,"role":"user","text":dispatch.prompt}))}).unwrap();
    store.dispatch_local_submission(&attempt).unwrap();
    if outcome != "uncertain" && outcome != "failed" {
        let source = store.test_source(dispatch.session).unwrap();
        let mut writer = store.start_turn_history(dispatch.session).unwrap();
        store
            .write_turn_rows(
                dispatch.session,
                0,
                &[row("user", &dispatch.prompt), row("assistant", answer)],
                Some(Prompt::Initial {
                    source: &source,
                    attempt: &attempt,
                    title: None,
                    settings: &Settings::default(),
                    receipt: &TurnInfo::default(),
                }),
                &mut writer,
            )
            .unwrap();
    }
    store
        .settle_local_submission(&attempt, outcome, None)
        .unwrap();
}

#[test]
fn one_real_project_and_distinct_prepared_named_participants_are_required() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    assert_eq!(goal.workers.len(), 2);
    assert!(f.store.bot_goal(&goal.id).unwrap().unwrap().available);
    assert_eq!(
        f.store
            .conn
            .query_row("SELECT count(*) FROM local_submissions", [], |row| row
                .get::<_, usize>(0))
            .unwrap(),
        0
    );
    let mut invalid = draft(&f);
    invalid.worker_bot_ids[0] = f.lead.clone();
    assert!(f.store.create_bot_goal(invalid).is_err());
    let mut invalid = draft(&f);
    invalid.project.push_str("/missing");
    assert!(f.store.create_bot_goal(invalid).is_err());
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().session_id = None;
    roster.save(&f.store).unwrap();
    assert!(f
        .store
        .create_bot_goal(draft(&f))
        .unwrap_err()
        .contains("Prepare"));
    assert!(!f.store.bot_goal(&goal.id).unwrap().unwrap().available);
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .is_err());
}

#[test]
fn grouping_decisions_is_an_explicit_instruction_and_preserves_selection_boundaries() {
    let f = fixture();
    let legacy = f.store.create_bot_goal(draft(&f)).unwrap();
    let raw = serde_json::to_value(&legacy).unwrap();
    assert!(raw.get("collectQuestions").is_none());
    assert!(
        !serde_json::from_value::<BotGoal>(raw)
            .unwrap()
            .collect_questions
    );
    let mut proposal = draft(&f);
    proposal.collect_questions = true;
    let team = f.store.create_bot_goal(proposal).unwrap();
    assert!(
        f.store
            .bot_goal(&team.id)
            .unwrap()
            .unwrap()
            .goal
            .collect_questions
    );
    for (worker, answer) in f
        .workers
        .iter()
        .zip(["First open choice", "Unshared option"])
    {
        let assignment = f.store.bot_goal_worker_prompt(&team.id, worker).unwrap();
        assert!(assignment.prompt.contains("The lead collects decisions"));
        assert!(!assignment.prompt.contains("the decision you received"));
        complete(&f.store, &assignment, answer, "completed");
    }
    let sharing = [(f.workers[0].clone(), 600)];
    let lead = f.store.bot_goal_lead_prompt(&team.id, &sharing).unwrap();
    assert!(lead.prompt.contains("one structured question form"));
    assert!(lead.prompt.contains("First open choice"));
    assert!(!lead.prompt.contains("Unshared option"));
    assert!(f
        .store
        .bot_goal(&team.id)
        .unwrap()
        .unwrap()
        .goal
        .approved
        .is_empty());
    let mut changed = lead.clone();
    changed.prompt.push_str("Include all answers");
    assert!(f
        .store
        .commit_bot_goal_lead_prompt(&team.id, &sharing, &changed)
        .is_err());
    assert_eq!(
        f.store
            .commit_bot_goal_lead_prompt(&team.id, &sharing, &lead)
            .unwrap(),
        lead
    );
    complete(&f.store, &lead, "Combined findings", "completed");
    assert_eq!(
        f.store
            .bot_goal(&team.id)
            .unwrap()
            .unwrap()
            .goal
            .approved
            .len(),
        1
    );
}

#[test]
fn worker_prompts_are_stable_and_any_prior_attempt_blocks_a_second_send() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let first = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    assert_eq!(
        first,
        f.store
            .bot_goal_worker_prompt(&goal.id, &f.workers[0])
            .unwrap()
    );
    let second = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
    assert_eq!(first.prompt, second.prompt);
    assert_ne!(first.session, second.session);
    assert_ne!(first.message_id, second.message_id);
    assert!(first.prompt.contains("Distinguish an actual reply"));
    complete(&f.store, &first, "", "uncertain");
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap_err()
        .contains("already attempted"));
    let view = f.store.bot_goal(&goal.id).unwrap().unwrap();
    let status = view
        .members
        .iter()
        .find(|member| member.bot_id == f.workers[0])
        .unwrap();
    assert_eq!(status.delivery, BotWorkDelivery::Unconfirmed);
    assert!(!status.has_result);
    assert!(f
        .store
        .bot_goal_result(&goal.id, &f.workers[0], 100)
        .unwrap()
        .is_none());
    assert!(f
        .store
        .bot_goal_lead_prompt(&goal.id, &[(f.workers[0].clone(), 100)])
        .is_err());
}

#[test]
fn preview_is_read_only_and_one_lead_prompt_contains_only_approved_exact_excerpts() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let first = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let second = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
    complete(&f.store, &first, "first-evidence-private-tail", "completed");
    complete(&f.store, &second, "second-unapproved-evidence", "completed");
    let saved = f.store.setting(&goal_key(&goal.id).unwrap()).unwrap();
    let selected = [(f.workers[0].clone(), 14)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    assert_eq!(
        f.store.setting(&goal_key(&goal.id).unwrap()).unwrap(),
        saved
    );
    assert!(preview.prompt.contains("first-evidence"));
    assert!(!preview.prompt.contains("private-tail"));
    assert!(!preview.prompt.contains("second-unapproved"));
    let committed = f
        .store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &preview)
        .unwrap();
    assert_eq!(preview, committed);
    let raw = f
        .store
        .setting(&goal_key(&goal.id).unwrap())
        .unwrap()
        .unwrap();
    assert!(!raw.contains("first-evidence"));
    assert!(!raw.contains("second-unapproved"));
    complete(
        &f.store,
        &committed,
        "Lead synthesis with a remaining decision",
        "completed",
    );
    assert_eq!(
        f.store
            .bot_goal_result(&goal.id, &f.lead, 1000)
            .unwrap()
            .unwrap()
            .text,
        "Lead synthesis with a remaining decision"
    );
    assert!(f
        .store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &preview)
        .unwrap_err()
        .contains("already attempted"));
}

#[test]
fn edited_evidence_or_removed_project_access_cannot_be_shared_and_continuations_keep_the_source() {
    let mut f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    complete(&f.store, &dispatch, "original-result", "completed");
    let end = f
        .store
        .bot_goal_result(&goal.id, &f.workers[0], 100)
        .unwrap()
        .unwrap()
        .end_row;
    f.store
        .deliver_message(
            dispatch.session,
            end,
            &[row("user", "test")],
            "later-message",
        )
        .unwrap();
    f.store
        .write_rows(
            dispatch.session,
            end + 1,
            &[row("assistant", "Later answer")],
        )
        .unwrap();
    assert_eq!(
        f.store
            .bot_goal_result(&goal.id, &f.workers[0], 100)
            .unwrap()
            .unwrap()
            .text,
        "original-result"
    );
    let selected = [(f.workers[0].clone(), 100)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    f.store
        .write_rows(
            dispatch.session,
            end - 1,
            &[row("assistant", "edited-result")],
        )
        .unwrap();
    assert!(f
        .store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &preview)
        .is_err());
    assert!(f
        .store
        .load_bot_goal(&goal.id)
        .unwrap()
        .unwrap()
        .approved
        .is_empty());
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[1]).unwrap().projects.clear();
    roster.save(&f.store).unwrap();
    assert!(!f.store.bot_goal(&goal.id).unwrap().unwrap().available);
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .is_err());
}

#[test]
fn cancelled_goals_survive_reopen_and_late_results_do_not_restart_the_round() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    assert!(!f
        .store
        .cancelled_bot_goal_member(dispatch.session, &f.workers[0], &dispatch.message_id)
        .unwrap());
    f.store.cancel_bot_goal(&goal.id).unwrap();
    complete(&f.store, &dispatch, "late-result", "completed");
    let path = f._directory.path().join("data.db");
    drop(f.store);
    let store = Store::test(&path).unwrap();
    assert!(store
        .cancelled_bot_goal_member(dispatch.session, &f.workers[0], &dispatch.message_id)
        .unwrap());
    assert!(!store
        .cancelled_bot_goal_member(dispatch.session, &f.workers[1], &dispatch.message_id)
        .unwrap());
    assert!(!store
        .cancelled_bot_goal_member(dispatch.session + 1, &f.workers[0], &dispatch.message_id)
        .unwrap());
    assert!(!store
        .cancelled_bot_goal_member(dispatch.session, &f.workers[0], &goal.lead.message_id)
        .unwrap());
    assert_eq!(
        store.bot_goal(&goal.id).unwrap().unwrap().goal.state,
        BotGoalState::Cancelled
    );
    assert_eq!(
        store
            .bot_goal_result(&goal.id, &f.workers[0], 100)
            .unwrap()
            .unwrap()
            .text,
        "late-result"
    );
    assert!(store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .is_err());
    assert!(store
        .bot_goal_lead_prompt(&goal.id, &[(f.workers[0].clone(), 100)])
        .is_err());
}

#[test]
fn deleting_a_participant_or_its_saved_session_prunes_the_local_goal() {
    let mut f = fixture();
    let first = f.store.create_bot_goal(draft(&f)).unwrap();
    let mut roster = Roster::load(&f.store).unwrap();
    roster.bots.retain(|bot| bot.id != f.workers[0]);
    roster.save(&f.store).unwrap();
    assert!(f.store.bot_goal(&first.id).unwrap().is_none());
    f.workers.remove(0);
    let second = f.store.create_bot_goal(draft(&f)).unwrap();
    f.store.delete(second.workers[0].session).unwrap();
    assert!(f.store.bot_goal(&second.id).unwrap().is_none());
}

#[test]
fn incomplete_and_live_input_receipts_never_create_success_evidence() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    complete(&f.store, &dispatch, "Partial output", "interrupted");
    assert!(f
        .store
        .bot_goal_result(&goal.id, &f.workers[0], 100)
        .unwrap()
        .is_none());
    let live = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
    let input = f
        .store
        .begin_live_input(
            &f.store.test_source(live.session).unwrap(),
            SubmissionInput {
                attempt_id: "live-goal-attempt".into(),
                user_turn_id: live.message_id.clone(),
                payload_json: "{}".into(),
                user_turn: Some(
                    serde_json::json!({"id":live.message_id,"role":"user","text":live.prompt}),
                ),
            },
        )
        .unwrap();
    f.store
        .write_history_rows(
            f.store.write_transaction().unwrap(),
            live.session,
            0,
            &[
                row("user", &live.prompt),
                row("assistant", "Not a settled turn"),
            ],
            Some(Prompt::LiveInput {
                input: &input,
                receipt: None,
            }),
            None,
        )
        .unwrap();
    f.store
        .settle_local_submission(&input.attempt_id, "completed", None)
        .unwrap();
    assert!(f
        .store
        .bot_goal_result(&goal.id, &f.workers[1], 100)
        .unwrap()
        .is_none());
}

#[test]
fn a_changed_lead_preview_is_rejected_before_any_approval_is_written() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "Verified worker result")
        .unwrap();
    let selected = [(f.workers[0].clone(), 100)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().name = "Renamed worker".into();
    roster.save(&f.store).unwrap();
    assert!(f
        .store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &preview)
        .unwrap_err()
        .contains("preview changed"));
    assert!(f
        .store
        .load_bot_goal(&goal.id)
        .unwrap()
        .unwrap()
        .approved
        .is_empty());
    let fresh = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    f.store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &fresh)
        .unwrap();
}

#[test]
fn goal_archive_pages_seek_past_twenty_and_remain_stable_when_new_work_arrives() {
    let mut f = fixture();
    let mut originals = HashSet::new();
    for _ in 0..42 {
        let goal = f.store.create_bot_goal(draft(&f)).unwrap();
        f.store.cancel_bot_goal(&goal.id).unwrap();
        originals.insert(goal.id);
    }
    let open = f.store.create_bot_goal(draft(&f)).unwrap();
    originals.insert(open.id.clone());
    let plan = f
        .store
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {GOALS_QUERY}"))
        .unwrap()
        .query_map(params![ORDER, ORDER_END, 4], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|row| row.contains("SEARCH o USING PRIMARY KEY")),
        "{plan:?}"
    );
    assert!(
        !plan.iter().any(|row| row.contains("TEMP B-TREE")),
        "{plan:?}"
    );

    let mut seen = HashSet::new();
    let mut before = None;
    loop {
        let page = f
            .store
            .goal_read_snapshot(Some(3), before.as_deref(), None)
            .unwrap()
            .page;
        assert!(!page.rows.is_empty() && page.rows.len() <= 3);
        if before.is_none() {
            assert_eq!(page.open_count, 1);
            assert_eq!(page.rows[0].goal.id, open.id);
            f.store.create_bot_goal(draft(&f)).unwrap();
        } else {
            assert_eq!(page.open_count, 2);
        }
        for row in page.rows {
            assert!(seen.insert(row.goal.id), "a goal appeared twice");
        }
        before = page.before;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(seen, originals);
    f.store.delete(open.lead.session).unwrap();
    assert!(f.store.bot_goals(20).unwrap().is_empty());
    let pointers: usize = f
        .store
        .conn
        .query_row(
            "SELECT count(*) FROM settings WHERE key>=?1 AND key<?2",
            params![ORDER, ORDER_END],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pointers, 0, "deletion also prunes archive keys");
}

#[test]
fn ordering_and_state_move_together_when_a_goal_update_fails() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    f.store
        .conn
        .execute_batch(
            "CREATE TEMP TRIGGER reject_order BEFORE INSERT ON settings
         WHEN NEW.key LIKE 'bot-goal-order/0/%'
         BEGIN SELECT RAISE(ABORT,'order unavailable'); END;",
        )
        .unwrap();
    assert!(f.store.cancel_bot_goal(&goal.id).is_err());
    let page = f
        .store
        .goal_read_snapshot(Some(3), None, None)
        .unwrap()
        .page;
    assert_eq!(page.open_count, 1);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].goal.state, BotGoalState::Open);
}

#[test]
fn open_goals_are_prioritized_and_the_open_set_fits_the_bounded_list() {
    let f = fixture();
    let first = f.store.create_bot_goal(draft(&f)).unwrap();
    let closed = f.store.create_bot_goal(draft(&f)).unwrap();
    f.store.close_bot_goal(&closed.id).unwrap();
    assert_eq!(f.store.bot_goals(1).unwrap()[0].goal.id, first.id);
    for _ in 1..20 {
        f.store.create_bot_goal(draft(&f)).unwrap();
    }
    assert!(f
        .store
        .create_bot_goal(draft(&f))
        .unwrap_err()
        .contains("twenty open goals"));
    let listed = f.store.bot_goals(20).unwrap();
    assert_eq!(listed.len(), 20);
    assert!(listed
        .iter()
        .all(|view| view.goal.state == BotGoalState::Open));
    f.store.cancel_bot_goal(&first.id).unwrap();
    f.store.create_bot_goal(draft(&f)).unwrap();
}

#[test]
fn goal_message_parser_is_exact_and_unrelated_settlement_never_loads_the_roster() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = &goal.workers[0];
    assert!(is_bot_goal_message(&worker.message_id, &worker.bot_id));
    assert!(!is_bot_goal_message(&worker.message_id, &f.lead));
    for text in [
        "goal-user-message",
        "goal--worker-",
        "goal-123-lead-",
        "not-a-goal",
    ] {
        assert!(!is_bot_goal_message(text, &worker.bot_id));
    }
    f.store
        .save_setting("bot-roster", "damaged unrelated roster")
        .unwrap();
    let dispatch = BotGoalDispatch {
        session: goal.lead.session,
        message_id: "goal-user-message".into(),
        prompt: "Ordinary request".into(),
    };
    complete(&f.store, &dispatch, "Ordinary complete answer", "completed");
    let missing = BotGoalDispatch {
        session: goal.workers[0].session,
        message_id: format!("goal-{}-worker-{}", crate::session::new_id(), worker.bot_id),
        prompt: "Another ordinary request".into(),
    };
    complete(&f.store, &missing, "Still complete", "completed");
}

fn reserve_goal(
    store: &Store,
    dispatch: &BotGoalDispatch,
    attempt: &str,
) -> crate::store::ProviderSource {
    let source = store.test_source(dispatch.session).unwrap();
    store.reserve_local_submission(dispatch.session,SubmissionInput {attempt_id:attempt.into(),user_turn_id:dispatch.message_id.clone(),payload_json:serde_json::json!({"prompt":dispatch.prompt}).to_string(),user_turn:Some(serde_json::json!({"id":dispatch.message_id,"role":"user","text":dispatch.prompt}))}).unwrap();
    source
}

#[test]
fn cancellation_between_reservation_and_dispatch_rolls_back_the_claim() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let source = reserve_goal(&f.store, &dispatch, "reserved-before-cancel");
    f.store.cancel_bot_goal(&goal.id).unwrap();
    assert!(f
        .store
        .dispatch_submission(&source, "reserved-before-cancel")
        .err()
        .unwrap()
        .contains("no longer open"));
    let (receipt, _) = f
        .store
        .local_submission_by_message(dispatch.session, &dispatch.message_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        receipt.phase, "reserved",
        "the rejected claim never became dispatchable"
    );
}

#[test]
fn the_existing_dispatch_claim_rejects_duplicate_and_replacement_goal_attempts() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let source = reserve_goal(&f.store, &dispatch, "one-attempt");
    assert!(
        f.store
            .dispatch_submission(&source, "one-attempt")
            .unwrap()
            .claimed
    );
    assert!(
        !f.store
            .dispatch_submission(&source, "one-attempt")
            .unwrap()
            .claimed
    );
    f.store
        .settle_local_submission("one-attempt", "failed", None)
        .unwrap();
    let source = reserve_goal(&f.store, &dispatch, "replacement-attempt");
    assert!(f
        .store
        .dispatch_submission(&source, "replacement-attempt")
        .err()
        .unwrap()
        .contains("already attempted"));
}

#[test]
fn preparing_the_lead_blocks_a_reserved_worker_and_changed_lead_material_fails_at_dispatch() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "Approved worker report")
        .unwrap();
    let other = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
    let other_source = reserve_goal(&f.store, &other, "worker-before-review");
    let selected = [(f.workers[0].clone(), 100)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    let lead = f
        .store
        .commit_bot_goal_lead_prompt(&goal.id, &selected, &preview)
        .unwrap();
    assert!(f
        .store
        .dispatch_submission(&other_source, "worker-before-review")
        .err()
        .unwrap()
        .contains("lead review"));
    let lead_source = reserve_goal(&f.store, &lead, "lead-before-rename");
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().name = "Changed attribution".into();
    roster.save(&f.store).unwrap();
    assert!(f
        .store
        .dispatch_submission(&lead_source, "lead-before-rename")
        .err()
        .unwrap()
        .contains("changed before dispatch"));
}

#[test]
fn the_dispatch_owner_rechecks_current_project_access() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let source = reserve_goal(&f.store, &worker, "worker-before-access-change");
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().projects.clear();
    roster.save(&f.store).unwrap();
    assert!(f
        .store
        .dispatch_submission(&source, "worker-before-access-change")
        .err()
        .unwrap()
        .contains("access"));
}

fn lead_input(dispatch: &BotGoalDispatch, attempt: &str) -> SubmissionInput {
    SubmissionInput {
        attempt_id: attempt.into(),
        user_turn_id: dispatch.message_id.clone(),
        payload_json: serde_json::json!({"prompt":dispatch.prompt}).to_string(),
        user_turn: Some(
            serde_json::json!({"id":dispatch.message_id,"role":"user","text":dispatch.prompt}),
        ),
    }
}

#[test]
fn failed_lead_reservation_rolls_back_approval_and_keeps_unsent_workers_available() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "Evidence for the lead")
        .unwrap();
    let selected = [(f.workers[0].clone(), 100)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    let source = f.store.test_source(preview.session).unwrap();
    f.store.conn.execute_batch(&format!("CREATE TRIGGER reject_validated_goal BEFORE INSERT ON local_submissions WHEN NEW.attempt_id='rejected-lead' AND (SELECT json_array_length(json_extract(value,'$.approved')) FROM settings WHERE key='bot-goal/{}')=1 BEGIN SELECT RAISE(ABORT,'validated reservation failed'); END;",goal.id)).unwrap();
    let error = f
        .store
        .reserve_goal_lead_submission(&source, lead_input(&preview, "rejected-lead"), &selected)
        .err()
        .unwrap();
    assert!(error.contains("validated reservation failed"), "{error}");
    assert!(f
        .store
        .load_bot_goal(&goal.id)
        .unwrap()
        .unwrap()
        .approved
        .is_empty());
    assert!(f
        .store
        .local_submission_by_message(preview.session, &preview.message_id)
        .unwrap()
        .is_none());
    f.store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
    let reservation = f
        .store
        .reserve_goal_lead_submission(&source, lead_input(&preview, "accepted-lead"), &selected)
        .unwrap();
    assert!(reservation.created);
    assert_eq!(reservation.receipt.phase, "reserved");
    assert_eq!(
        f.store
            .load_bot_goal(&goal.id)
            .unwrap()
            .unwrap()
            .approved
            .len(),
        1
    );
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap_err()
        .contains("lead review"));
    assert!(
        f.store
            .dispatch_submission(&source, "accepted-lead")
            .unwrap()
            .claimed
    );
    assert!(
        !f.store
            .dispatch_submission(&source, "accepted-lead")
            .unwrap()
            .claimed
    );
}

#[test]
fn lead_reservation_rechecks_the_exact_preview_session_and_member_before_approval() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "Evidence for the lead")
        .unwrap();
    let selected = [(f.workers[0].clone(), 100)];
    let preview = f.store.bot_goal_lead_prompt(&goal.id, &selected).unwrap();
    let wrong_source = f.store.test_source(goal.workers[1].session).unwrap();
    assert!(f
        .store
        .reserve_goal_lead_submission(
            &wrong_source,
            lead_input(&preview, "wrong-member"),
            &selected
        )
        .is_err());
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().name = "Changed worker attribution".into();
    roster.save(&f.store).unwrap();
    let source = f.store.test_source(preview.session).unwrap();
    assert!(f
        .store
        .reserve_goal_lead_submission(&source, lead_input(&preview, "stale-preview"), &selected)
        .err()
        .unwrap()
        .contains("preview changed"));
    assert!(f
        .store
        .load_bot_goal(&goal.id)
        .unwrap()
        .unwrap()
        .approved
        .is_empty());
    f.store
        .bot_goal_worker_prompt(&goal.id, &f.workers[1])
        .unwrap();
}

#[test]
fn a_completed_report_survives_a_temporarily_unavailable_project_without_resend() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let attempt = "worker-finishes-offline";
    let source = reserve_goal(&f.store, &dispatch, attempt);
    assert!(
        f.store
            .dispatch_submission(&source, attempt)
            .unwrap()
            .claimed
    );
    let mut writer = f.store.start_turn_history(dispatch.session).unwrap();
    let mut rows = vec![row("user", &dispatch.prompt)];
    f.store
        .write_turn_rows(
            dispatch.session,
            0,
            &rows,
            Some(Prompt::Initial {
                source: &source,
                attempt,
                title: None,
                settings: &Settings::default(),
                receipt: &TurnInfo::default(),
            }),
            &mut writer,
        )
        .unwrap();
    let moved = f._directory.path().join("project-temporarily-moved");
    std::fs::rename(&f.project, &moved).unwrap();
    rows.push(row(
        "assistant",
        "The one exact report produced while the project was offline",
    ));
    f.store
        .write_turn_rows(dispatch.session, 1, &rows, None, &mut writer)
        .unwrap();
    f.store
        .settle_local_submission(attempt, "completed", None)
        .unwrap();
    let offline = f.store.bot_goal(&goal.id).unwrap().unwrap();
    assert!(!offline.available);
    assert!(offline.goal.workers[0].result.is_some());
    let raw = f
        .store
        .setting(&goal_key(&goal.id).unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !raw.contains("one exact report"),
        "the goal retains only a source pointer"
    );
    assert!(f
        .store
        .bot_goal_result(&goal.id, &f.workers[0], 1000)
        .is_err());
    assert!(f
        .store
        .bot_goal_lead_prompt(&goal.id, &[(f.workers[0].clone(), 1000)])
        .is_err());
    std::fs::rename(&moved, &f.project).unwrap();
    assert!(f.store.bot_goal(&goal.id).unwrap().unwrap().available);
    let result = f
        .store
        .bot_goal_result(&goal.id, &f.workers[0], 1000)
        .unwrap()
        .unwrap();
    assert_eq!(
        result.text,
        "The one exact report produced while the project was offline"
    );
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap_err()
        .contains("already attempted"));
    let receipts: usize = f
        .store
        .conn
        .query_row(
            "SELECT count(*) FROM local_submissions WHERE session_id=?1 AND user_turn_id=?2",
            params![dispatch.session, dispatch.message_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipts, 1);
}

#[test]
fn goal_page_filesystem_checks_release_store_and_reuse_each_assigned_root() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "A selected saved report")
        .unwrap();
    for _ in 0..3 {
        f.store.create_bot_goal(draft(&f)).unwrap();
    }
    let mut roster = Roster::load(&f.store).unwrap();
    for bot in &mut roster.bots {
        bot.projects
            .insert(0, "/unavailable-unrelated-assignment".into());
    }
    f.store
        .save_setting("bot-roster", &serde_json::to_string(&roster).unwrap())
        .unwrap();
    let database: Database = std::sync::Arc::new(std::sync::Mutex::new(f.store));
    let mut checked = Vec::new();
    let page = Store::read_goals_with(
        &database,
        Some(20),
        None,
        Some(&goal.id),
        None,
        (1000, 1000),
        |path| {
            assert!(
                database.try_lock().is_ok(),
                "filesystem validation must run outside the shared Store"
            );
            checked.push(path.to_string());
            canonical_project(path)
        },
    )
    .unwrap();
    assert_eq!(page.rows.len(), 4);
    assert!(page.rows.iter().all(|view| view.available));
    assert_eq!(
        checked,
        vec![f.project],
        "matching assigned roots share one refresh-local observation"
    );
    assert_eq!(page.evidence[0].1.text, "A selected saved report");
}

#[test]
fn evidence_read_rechecks_goal_and_memberships_after_filesystem_validation() {
    for change in ["access", "session", "goal"] {
        let f = fixture();
        let goal = f.store.create_bot_goal(draft(&f)).unwrap();
        let worker = f
            .store
            .bot_goal_worker_prompt(&goal.id, &f.workers[0])
            .unwrap();
        f.store
            .complete_bot_goal_for_test(&worker, "Do not expose after ownership changes")
            .unwrap();
        let database: Database = std::sync::Arc::new(std::sync::Mutex::new(f.store));
        let mut changed = false;
        let page = Store::read_goals_with(
            &database,
            Some(20),
            None,
            Some(&goal.id),
            None,
            (1000, 1000),
            |path| {
                assert!(database.try_lock().is_ok());
                if !changed {
                    changed = true;
                    let store = locked(&database).unwrap();
                    if change == "goal" {
                        store.close_bot_goal(&goal.id).unwrap();
                    } else {
                        let mut roster = Roster::load(&store).unwrap();
                        let member = roster.get_mut(&goal.workers[0].bot_id).unwrap();
                        if change == "access" {
                            member.projects.clear();
                        } else {
                            member.session_id =
                                Some(store.create("codex", &goal.project).unwrap().id);
                        }
                        store
                            .save_setting("bot-roster", &serde_json::to_string(&roster).unwrap())
                            .unwrap();
                    }
                }
                canonical_project(path)
            },
        )
        .unwrap();
        assert!(
            page.evidence.is_empty(),
            "{change} drift must fail closed before source text"
        );
        assert!(!page.rows[0].available);
        assert!(page.rows[0].problem.as_deref().unwrap().contains("changed"));
    }
}

#[test]
fn database_aware_goal_reads_preserve_alias_and_unavailable_project_checks() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let worker = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    f.store
        .complete_bot_goal_for_test(&worker, "The original exact report")
        .unwrap();
    let alias = f._directory.path().join("assigned-project-alias");
    symlink(&f.project, &alias).unwrap();
    let mut roster = Roster::load(&f.store).unwrap();
    roster.get_mut(&f.workers[0]).unwrap().projects = vec![alias.to_string_lossy().into_owned()];
    f.store
        .save_setting("bot-roster", &serde_json::to_string(&roster).unwrap())
        .unwrap();
    let database: Database = std::sync::Arc::new(std::sync::Mutex::new(f.store));
    assert_eq!(
        Store::read_bot_goal_result(&database, &goal.id, &f.workers[0], 1000)
            .unwrap()
            .unwrap()
            .text,
        "The original exact report"
    );
    let outside = tempfile::tempdir().unwrap();
    std::fs::remove_file(&alias).unwrap();
    symlink(outside.path(), &alias).unwrap();
    assert!(Store::read_bot_goal_result(&database, &goal.id, &f.workers[0], 1000).is_err());
    std::fs::remove_file(&alias).unwrap();
    symlink(&f.project, &alias).unwrap();
    let moved = f._directory.path().join("temporarily-moved-project");
    std::fs::rename(&f.project, &moved).unwrap();
    let offline = Store::read_bot_goals(&database, 20, None, Some(&goal.id), 1000, 1000).unwrap();
    assert!(!offline.rows[0].available && offline.evidence.is_empty());
    std::fs::rename(moved, &f.project).unwrap();
    assert!(
        Store::read_bot_goal_result(&database, &goal.id, &f.workers[0], 1000)
            .unwrap()
            .is_some()
    );
}

#[test]
fn an_empty_goal_page_never_loads_roster_or_checks_filesystem() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    store
        .save_setting("bot-roster", "an unrelated damaged roster")
        .unwrap();
    let database: Database = std::sync::Arc::new(std::sync::Mutex::new(store));
    let page = Store::read_goals_with(&database, Some(20), None, None, None, (1000, 1000), |_| {
        panic!("an empty goal list has no filesystem observations")
    })
    .unwrap();
    assert!(page.rows.is_empty() && page.evidence.is_empty());
}

#[test]
fn goal_dispatch_carries_the_exact_human_assignment_and_preserves_selected_machine_evidence() {
    use crate::bot::tasks::{assignment_presentation, AssignmentKind};
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let body = format!("{}\n\nDone when\n{}", goal.goal, goal.done_when);
    for (index, worker) in f.workers.iter().enumerate() {
        let dispatch = f.store.bot_goal_worker_prompt(&goal.id, worker).unwrap();
        let (presentation, instructions) = assignment_presentation(&dispatch.prompt).unwrap();
        assert_eq!(presentation.kind, AssignmentKind::ReviewWorker);
        assert_eq!(presentation.body, body);
        assert!(!presentation.body.contains(&f.project));
        assert!(instructions.starts_with("Review this as a worker. Work only in "));
        assert!(instructions.contains(&f.project));
        complete(
            &f.store,
            &dispatch,
            &format!("Evidence from worker {index}"),
            "completed",
        );
    }
    let lead = f
        .store
        .bot_goal_lead_prompt(&goal.id, &[(f.workers[0].clone(), 600)])
        .unwrap();
    let (presentation, instructions) = assignment_presentation(&lead.prompt).unwrap();
    assert_eq!(presentation.kind, AssignmentKind::ReviewLead);
    assert_eq!(presentation.body, body);
    assert!(instructions.starts_with("Lead this review. Work only in "));
    assert!(instructions.contains("Evidence from worker 0"));
    assert!(!instructions.contains("Evidence from worker 1"));
    assert!(!presentation.body.contains("Evidence from worker"));
    assert_eq!(
        lead,
        f.store
            .bot_goal_lead_prompt(&goal.id, &[(f.workers[0].clone(), 600)])
            .unwrap()
    );
}

#[test]
fn app_authored_goal_acceptance_still_captures_exact_results_and_forbids_retry() {
    let f = fixture();
    let goal = f.store.create_bot_goal(draft(&f)).unwrap();
    let dispatch = f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .unwrap();
    let source = f.store.test_source(dispatch.session).unwrap();
    let attempt = "internal-goal-attempt";
    f.store.reserve_submission(&source, SubmissionInput {
        attempt_id: attempt.into(),
        user_turn_id: dispatch.message_id.clone(),
        payload_json: serde_json::json!({"prompt":dispatch.prompt}).to_string(),
        user_turn: Some(serde_json::json!({"id":dispatch.message_id,"role":"user","text":dispatch.prompt,"internal":true})),
    }).unwrap();
    assert!(
        f.store
            .dispatch_submission(&source, attempt)
            .unwrap()
            .claimed
    );
    let mut writer = f.store.start_turn_history(dispatch.session).unwrap();
    f.store
        .write_turn_rows(
            dispatch.session,
            0,
            &[
                row("bot-system", &dispatch.prompt),
                row("assistant", "The exact internal-turn report"),
            ],
            Some(Prompt::Initial {
                source: &source,
                attempt,
                title: None,
                settings: &Settings {
                    internal_message: true,
                    ..Default::default()
                },
                receipt: &TurnInfo::default(),
            }),
            &mut writer,
        )
        .unwrap();
    f.store
        .settle_local_submission(attempt, "completed", None)
        .unwrap();
    let rows = f.store.load(dispatch.session).unwrap().rows;
    assert_eq!(rows[0].role, "bot-system");
    let saved_prompt: String = rows
        .iter()
        .take_while(|row| row.role == "bot-system")
        .map(|row| row.text.as_str())
        .collect();
    assert_eq!(saved_prompt, dispatch.prompt);
    let (presentation, instructions) =
        crate::bot::tasks::assignment_presentation(&saved_prompt).unwrap();
    assert_eq!(
        presentation.body,
        "Review the release\n\nDone when\nEach concern has evidence"
    );
    assert!(instructions.ends_with("or start another review."));
    assert_eq!(
        f.store
            .bot_goal_result(&goal.id, &f.workers[0], 1000)
            .unwrap()
            .unwrap()
            .text,
        "The exact internal-turn report"
    );
    assert!(f
        .store
        .bot_goal_worker_prompt(&goal.id, &f.workers[0])
        .is_err());
}
