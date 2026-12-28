//! A saved question and a hiring proposal can share a conversation. The
//! inbox is a link. Only the original chat can act on either request.
use super::*;
use vorkspace_core::work::Status;

#[test]
fn a_reopened_hire_and_ticket_question_resolve_independently_in_the_original_chat() {
    const TEST: &str = "decision_tests::a_reopened_hire_and_ticket_question_resolve_independently_in_the_original_chat";
    const DRAFT: &str = "Use stable for signed builds.";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "check-signing-channel");
        app.wait_for(&chief, "SIGNING-DECISION-REQUESTED");
        let (session, candidate, waiting) = app.manager.read_with(&app.cx, |m, cx| {
            let shared = m.shared_roster.read(cx);
            let session = m.chats[&chief].read(cx).summary.id;
            let proposal = &shared.team().proposals[0];
            assert_eq!(proposal.source.session, session);
            assert!(proposal.evidence.is_some());
            assert!(shared.questions()[&session].starts_with("T-1"));
            assert_eq!(shared.pending_decisions(), 2);
            let db = locked(&m.store).unwrap();
            let ticket = db.ticket("T-1").unwrap();
            assert_eq!(ticket.status, Status::NeedsInput);
            assert!(
                Roster::load(&db)
                    .unwrap()
                    .get(&proposal.candidate.id)
                    .is_none()
            );
            (session, proposal.candidate.id.clone(), ticket)
        });
        app.assert_pending_badge(2);
        app.home_click("rail-home");
        app.assert_visible(&format!("home-attention-{session}"), true);
        drop(app);

        // Load the existing workspace into a fresh shell and a new runner.
        let (mut app, []) = fixture(root, TEST, []);
        app.assert_pending_badge(2);
        app.open_attention(session);
        app.assert_visible("bot-hire-request", true);
        app.assert_visible("bot-question-request", false);
        let input = app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(m.active.as_deref(), Some(chief.as_str()));
            m.chats[&chief].read(cx).input.clone()
        });
        input.update(&mut app.cx, |field, cx| field.set_text(DRAFT.into(), cx));
        app.cx.run_until_parked();
        app.home_click("bot-request-next");
        app.assert_visible("bot-hire-request", false);
        app.assert_visible("bot-question-request", true);
        app.home_click("bot-request-next");
        app.assert_visible("bot-hire-request", true);
        app.assert_visible("hire-evidence", false);
        app.home_click("hire-toggle-evidence");
        app.assert_visible("hire-evidence", true);
        app.assert_pending_badge(2);
        app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(m.shared_roster.read(cx).pending_decisions(), 2);
            let db = locked(&m.store).unwrap();
            assert_eq!(db.local_submissions(session).unwrap().len(), 1);
            assert!(Roster::load(&db).unwrap().get(&candidate).is_none());
        });
        app.home_click("hire-decline");
        app.wait("only the ticket question remains", |m, cx| {
            let shared = m.shared_roster.read(cx);
            shared.pending_decisions() == 1
                && shared.team().proposals.is_empty()
                && shared.questions().contains_key(&session)
        });
        app.assert_visible("bot-hire-request", false);
        app.assert_visible("bot-question-request", true);
        app.assert_visible("bot-request-next", false);
        app.assert_pending_badge(1);
        app.open_attention(session);
        app.window
            .update(&mut app.cx, |_, window, cx| {
                window.blur(cx);
                assert!(!input.focus_handle(cx).is_focused(window));
            })
            .unwrap();
        app.home_click("bot-question-reply");
        app.window
            .update(&mut app.cx, |shell, window, cx| {
                assert!(input.focus_handle(cx).is_focused(window));
                assert_eq!(input.read(cx).content, DRAFT);
                let manager = shell.bot_manager();
                let db = locked(&manager.read(cx).store).unwrap();
                assert_eq!(db.local_submissions(session).unwrap().len(), 1);
                assert_eq!(db.ticket("T-1").unwrap(), waiting);
                assert!(db.bot_question(session).unwrap().is_some());
                assert_eq!(db.team().unwrap().history[0].action, "declined");
            })
            .unwrap();
        app.home_click("composer-send");
        app.wait_for(&chief, "STABLE-CONFIRMED");
        app.wait("no outstanding requests", |m, cx| {
            m.shared_roster.read(cx).pending_decisions() == 0
        });
        app.assert_visible("bot-question-request", false);
        app.assert_pending_badge(0);
        app.home_click("rail-home");
        app.assert_visible(&format!("home-attention-{session}"), false);
        app.manager.read_with(&app.cx, |m, _| {
            let db = locked(&m.store).unwrap();
            assert!(db.bot_question(session).unwrap().is_none());
            assert!(Roster::load(&db).unwrap().get(&candidate).is_none());
            let receipts = db.local_submissions(session).unwrap();
            assert_eq!(receipts.len(), 2);
            assert_eq!(receipts[1].user_turn.as_ref().unwrap()["text"], DRAFT);
            let updated = db.ticket("T-1").unwrap();
            assert_eq!(updated.status, Status::InProgress);
            assert_eq!(updated.revision, waiting.revision + 1);
            assert_eq!(updated.log.last().unwrap().actor, "user");
        });
    });
}
