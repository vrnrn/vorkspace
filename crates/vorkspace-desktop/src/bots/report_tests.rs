//! The CLI refuses Chief's own thread before any report input. The
//! worker is already done, so only its frozen message may be retried.
use super::*;

impl Fixture<'_> {
    fn wait_for_retry(
        &mut self,
        chief: &str,
        previous: Option<&ReportRetry>,
        pending: usize,
    ) -> ReportRetry {
        self.wait("the rejected report to be available for retry", |m, cx| {
            let shared = m.shared_roster.read(cx);
            matches!(shared.report_retries(), [r] if r.bot == chief && Some(r) != previous)
                && m.chats[chief].read(cx).bot_settled()
        });
        let retry = self.manager.read_with(&self.cx, |m, cx| {
            m.shared_roster.read(cx).report_retries()[0].clone()
        });
        assert_eq!(
            retry.reason,
            "Codex has this chat open elsewhere. Close it there and retry."
        );
        self.assert_pending_badge(pending);
        retry
    }

    fn check_attempts(&self, retry: &ReportRetry, failed: usize, accepted: bool) {
        self.manager.read_with(&self.cx, |m, _| {
            let db = locked(&m.store).unwrap();
            let receipts = db.local_submissions(retry.session).unwrap();
            let reports: Vec<_> = receipts
                .iter()
                .filter(|r| r.user_turn_id == retry.id)
                .collect();
            assert_eq!(
                reports.len(),
                failed + usize::from(accepted),
                "{receipts:?}"
            );
            assert!(
                reports
                    .iter()
                    .all(|r| r.user_turn.as_ref().unwrap()["internal"] == true)
            );
            assert_eq!(
                reports
                    .iter()
                    .filter(|r| r.outcome.as_deref() == Some("failed"))
                    .count(),
                failed
            );
            assert_eq!(
                reports
                    .iter()
                    .filter(|r| r.outcome.as_deref() == Some("completed"))
                    .count(),
                usize::from(accepted)
            );
            assert!(
                reports.iter().any(
                    |r| r.attempt_id == retry.attempt && r.outcome.as_deref() == Some("failed")
                )
            );
        });
    }
}

#[test]
fn a_refused_report_survives_reopening_and_retries_once_from_its_chat() {
    const TEST: &str =
        "report_tests::a_refused_report_survives_reopening_and_retries_once_from_its_chat";
    const DRAFT: &str = "Please also check the migration logs.";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "hold-report-thread");
        app.wait_for(&chief, "REPORT-REQUESTED");
        app.release("launch");
        let retry = app.wait_for_retry(&chief, None, 1);
        assert_eq!(retry.title, "T-1 · Test startup");
        app.check_attempts(&retry, 1, false);
        app.manager.read_with(&app.cx, |m, cx| {
            let owner = m
                .shared_roster
                .read(cx)
                .committed()
                .unwrap()
                .get(&chief)
                .unwrap();
            let result = owner.tasks[0].result.as_ref().unwrap();
            assert_eq!(result.batch.as_ref(), Some(&retry.id));
            assert!(!result.delivered);
            let ticket = locked(&m.store).unwrap().ticket("T-1").unwrap();
            assert_eq!(ticket.sessions.len(), 1);
            assert_eq!(ticket.sessions[0].state, "Completed");
        });
        assert!(
            !app.stored(&chief)
                .iter()
                .any(|r| r.role == "bot-system" && bot::tasks::is_result(&r.text))
        );
        app.home_click("rail-home");
        app.release("report");
        drop(app);

        let (mut app, []) = fixture(root, TEST, []);
        app.assert_pending_badge(1);
        app.open_attention(retry.session);
        app.assert_visible("bot-report-request", true);
        app.assert_visible("bot-report-retry", true);
        let input = app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(
                m.shared_roster.read(cx).report_retries(),
                std::slice::from_ref(&retry)
            );
            m.chats[&chief].read(cx).input.clone()
        });
        input.update(&mut app.cx, |field, cx| field.set_text(DRAFT.into(), cx));
        app.cx.run_until_parked();
        app.check_attempts(&retry, 1, false);
        app.home_click("bot-report-retry");
        app.wait_for(&chief, "OWNER-VERIFIED-T-1");
        app.check_attempts(&retry, 1, true);
        app.assert_pending_badge(0);
        app.assert_visible("bot-report-request", false);
        assert_eq!(
            app.stored(&chief)
                .iter()
                .filter(|r| r.role == "bot-system" && bot::tasks::is_result(&r.text))
                .count(),
            1
        );
        app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(input.read(cx).content, DRAFT);
            let owner = m
                .shared_roster
                .read(cx)
                .committed()
                .unwrap()
                .get(&chief)
                .unwrap();
            let result = owner.tasks[0].result.as_ref().unwrap();
            assert_eq!(result.batch.as_ref(), Some(&retry.id));
            assert!(result.delivered);
            let ticket = locked(&m.store).unwrap().ticket("T-1").unwrap();
            assert_eq!(ticket.sessions.len(), 1);
            assert_eq!(ticket.status, vorkspace_core::work::Status::Done);
            assert_eq!(
                ticket
                    .log
                    .iter()
                    .filter(|entry| entry.actor == chief
                        && entry.text.ends_with("Verified the restore path"))
                    .count(),
                1
            );
        });
    });
}

#[test]
fn a_lost_acknowledgement_waits_for_the_user_and_is_never_resent_by_itself() {
    const TEST: &str =
        "report_tests::a_lost_acknowledgement_waits_for_the_user_and_is_never_resent_by_itself";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "hold-report-thread");
        app.wait_for(&chief, "REPORT-REQUESTED");
        app.release("launch");
        let retry = app.wait_for_retry(&chief, None, 1);
        app.release("lose-ack");
        app.release("report");
        app.home_click("bot-report-retry");
        app.wait("a retry with unknown effect", |m, cx| {
            m.chats[&chief].read(cx).bot_settled()
                && matches!(m.shared_roster.read(cx).report_retries(), [r] if r.unconfirmed)
                && locked(&m.store)
                    .unwrap()
                    .local_submission_by_message(retry.session, &retry.id)
                    .unwrap()
                    .is_some_and(|(receipt, _)| receipt.phase == "uncertain")
        });
        app.assert_pending_badge(1);
        drop(app);
        let (mut app, []) = fixture(root, TEST, []);
        app.manager.update(&mut app.cx, |m, cx| {
            m.ensure_chat(&chief, cx);
            m.retry_report(&retry, cx);
        });
        app.cx.run_until_parked();
        let attempts = |app: &Fixture| {
            app.manager.read_with(&app.cx, |m, _| {
                locked(&m.store)
                    .unwrap()
                    .local_submissions(retry.session)
                    .unwrap()
                    .iter()
                    .filter(|r| r.user_turn_id == retry.id)
                    .count()
            })
        };
        assert_eq!(attempts(&app), 2, "reopening never sends it again");
        app.open_attention(retry.session);
        app.assert_visible("bot-report-retry", true);
        app.home_click("bot-report-received");
        app.wait("the report to count as delivered", |m, cx| {
            let shared = m.shared_roster.read(cx);
            shared.report_retries().is_empty()
                && shared.committed().unwrap().get(&chief).unwrap().tasks[0]
                    .result
                    .as_ref()
                    .is_some_and(|result| result.delivered)
        });
        assert_eq!(attempts(&app), 2);
        app.assert_pending_badge(0);
    });
}

#[test]
fn a_retry_card_cannot_repeat_a_newer_send_from_another_window() {
    const TEST: &str = "report_tests::a_retry_card_cannot_repeat_a_newer_send_from_another_window";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "hold-report-thread");
        app.wait_for(&chief, "REPORT-REQUESTED");
        app.release("launch");
        let retry = app.wait_for_retry(&chief, None, 1);
        let db = Store::open_vorkspace(&root.join("data/vorkspace.db")).unwrap();
        let (first, _) = db
            .local_submission_by_message(retry.session, &retry.id)
            .unwrap()
            .unwrap();
        db.reserve_local_submission(
            retry.session,
            vorkspace_core::store::SubmissionInput {
                attempt_id: "other-window".into(),
                user_turn_id: retry.id.clone(),
                payload_json: "{}".into(),
                user_turn: first.user_turn,
            },
        )
        .unwrap();
        db.dispatch_local_submission("other-window").unwrap();
        db.settle_local_submission(
            "other-window",
            "uncertain",
            Some("No acknowledgement".into()),
        )
        .unwrap();
        app.release("report");
        app.manager.update(&mut app.cx, |m, cx| {
            assert!(m.shared_roster.read(cx).report_retries().contains(&retry));
            m.retry_report(&retry, cx);
        });
        app.wait(
            "the obsolete retry action to disappear",
            |m, cx| matches!(m.shared_roster.read(cx).report_retries(), [r] if r.unconfirmed),
        );
        app.assert_pending_badge(1);
        app.assert_visible("bot-report-received", true);
        assert_eq!(
            db.local_submissions(retry.session)
                .unwrap()
                .iter()
                .filter(|r| r.user_turn_id == retry.id)
                .count(),
            2
        );
    });
}

#[test]
fn a_peer_retry_is_bound_to_the_latest_rejection() {
    const TEST: &str = "report_tests::a_peer_retry_is_bound_to_the_latest_rejection";
    run(TEST, |root| {
        let (mut app, [_worker, chief]) = fixture(root, TEST, ["Beta", "Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "hold-report-thread peer-report");
        let first = app.wait_for_retry(&chief, None, 1);
        assert_eq!(first.title, "Report from Beta");
        app.home_click("bot-report-retry");
        let second = app.wait_for_retry(&chief, Some(&first), 1);
        assert_eq!(first.id, second.id);
        assert_ne!(first.attempt, second.attempt);
        app.release("report");
        app.manager.update(&mut app.cx, |m, cx| {
            m.retry_report(&first, cx);
            assert!(m.delivering_results.is_empty());
        });
        app.check_attempts(&second, 2, false);
        app.home_click("bot-report-retry");
        app.wait_for_answers();
        app.check_attempts(&second, 2, true);
        assert_eq!(
            prose(&app.stored(&chief))
                .matches("HEARD IMMEDIATE-PEER-REPORT")
                .count(),
            1
        );
        app.assert_pending_badge(0);
    });
}

#[test]
fn a_second_refusal_keeps_the_report_selected_beside_a_hiring_request() {
    const TEST: &str =
        "report_tests::a_second_refusal_keeps_the_report_selected_beside_a_hiring_request";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "hold-report-thread with-hire");
        app.wait_for(&chief, "REPORT-REQUESTED");
        app.release("launch");
        let first = app.wait_for_retry(&chief, None, 2);
        app.open_attention(first.session);
        app.assert_visible("bot-hire-request", true);
        app.home_click("bot-request-next");
        app.home_click("bot-report-retry");
        let second = app.wait_for_retry(&chief, Some(&first), 2);
        assert_eq!(second.id, first.id);
        assert_ne!(second.attempt, first.attempt);
        app.assert_visible("bot-report-retry", true);
        app.assert_visible("bot-hire-request", false);
        app.check_attempts(&second, 2, false);
        app.release("report");
        app.home_click("bot-report-retry");
        app.wait("only the hiring proposal remains", |m, cx| {
            let shared = m.shared_roster.read(cx);
            shared.report_retries().is_empty() && m.chats[&chief].read(cx).bot_settled()
        });
        app.assert_visible("bot-hire-request", true);
        app.assert_pending_badge(1);
        app.check_attempts(&second, 2, true);
    });
}
