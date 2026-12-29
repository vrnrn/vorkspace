//! Start must reach the ticket's actual owner, even when the chat is cold.
use super::*;
use vorkspace_core::work::Status;

#[test]
fn starting_a_board_task_preserves_the_owners_draft_and_returns_work_for_review() {
    const TEST: &str =
        "start_tests::starting_a_board_task_preserves_the_owners_draft_and_returns_work_for_review";
    const DRAFT: &str = "A private, unfinished thought about the next release";
    run(TEST, |root| {
        let (mut app, [river, chief]) = fixture(root, TEST, ["River", "Chief"]);
        app.select_chief(&chief);
        app.home_click("rail-home");
        let attachment = root.join("project/unsent.md");
        fs::write(&attachment, DRAFT).unwrap();
        let (owner_chat, chief_chat) = app.manager.read_with(&app.cx, |m, cx| {
            let owner = m.chats[&river].read(cx);
            let db = locked(&m.store).unwrap();
            // A cold owner with unread history reads a second page before
            // accepting a new message. The first page alone isn't enough.
            let history = (0..50).map(|i| {
                let role = if i % 2 == 0 { "user" } else { "assistant" };
                json!({"id":format!("past-{i}"), "role":role, "text":format!("Previous message {i}")})
            }).collect::<Vec<_>>();
            db.seed_blocks(owner.summary.id, &history).unwrap();
            db.save_composer_draft(
                owner.summary.id,
                "unsent",
                &json!({"cwd":owner.summary.cwd, "text":DRAFT, "attachments":[{"path":attachment}],
                        "selectionStart":0, "selectionEnd":1}),
            )
            .unwrap();
            (owner.summary.id, m.chats[&chief].read(cx).summary.id)
        });
        drop(app);

        let (mut app, []) = fixture(root, TEST, []);
        app.select_chief(&chief);
        app.home_click("rail-board");
        app.home_click("work-create");
        for (field, text) in [
            ("title", "Recover offline edits"),
            ("criteria", "Replay once"),
        ] {
            app.home_click(&format!("work-field-{field}"));
            let visual =
                &mut vorkui::VisualTestContext::from_window(app.window.into(), &mut app.cx);
            visual.simulate_input(text);
            visual.run_until_parked();
        }
        app.home_click(&format!("work-edit-Owner-{river}"));
        app.home_click("work-save");
        let store = app.manager.read_with(&app.cx, |m, _| {
            assert!(!m.chats.contains_key(&river));
            let ticket = locked(&m.store).unwrap().ticket("T-1").unwrap();
            assert_eq!(ticket.owner, river);
            assert_eq!(ticket.status, Status::Todo);
            assert_eq!(ticket.criteria, ["Replay once"]);
            assert!(ticket.sessions.is_empty());
            m.store.clone()
        });
        app.home_click("work-start");
        app.wait("the owner to dispatch the existing ticket", |m, cx| {
            m.chats.get(&river).is_some_and(|chat| {
                let chat = chat.read(cx);
                chat.bot_settled() && prose(chat.bot_rows(cx)).contains("RECOVERY-STARTED")
            })
        });
        let worker = app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(m.active.as_ref(), Some(&river));
            let owner = m.chats[&river].read(cx);
            assert_eq!(owner.summary.id, owner_chat);
            assert_eq!(owner.input.read(cx).content, DRAFT);
            let db = locked(&store).unwrap();
            let turns = db.local_submissions(owner_chat).unwrap();
            assert_eq!(turns.len(), 1);
            let message = turns[0].user_turn.as_ref().unwrap();
            let text = message["text"].as_str().unwrap();
            assert!(text.contains("Please start T-1.") && !text.contains(DRAFT));
            assert_eq!(message["role"], "user");
            assert_ne!(message["internal"], true);
            assert_eq!(message["attachments"], json!([]));
            let roster = Roster::load(&db).unwrap();
            let tasks = &roster.get(&river).unwrap().tasks;
            assert_eq!(tasks.len(), 1);
            let origin = tasks[0].request_origin.as_ref().unwrap();
            assert_eq!(origin.session, owner_chat);
            assert_eq!(origin.message_id, turns[0].user_turn_id);
            assert_ne!(tasks[0].session, owner_chat);
            tasks[0].session
        });
        app.wait("the worker to accept the assignment", |_, _| {
            let db = locked(&store).unwrap();
            db.local_submissions(worker)
                .unwrap()
                .iter()
                .any(|r| r.phase == "accepted")
        });
        let ticket = locked(&store).unwrap().ticket("T-1").unwrap();
        assert_eq!(ticket.status, Status::InProgress);
        assert_eq!(ticket.sessions[0].state, "Running");
        app.home_click("rail-board");
        app.home_click("work-ticket-T-1");
        app.assert_visible(&format!("work-session-{worker}"), true);
        app.assert_visible("work-start", false);
        app.home_click("work-done");
        app.assert_visible("work-error", false);
        assert_eq!(locked(&store).unwrap().ticket("T-1").unwrap(), ticket);
        app.release("restore");
        app.wait_for(&river, "OWNER-VERIFIED-T-1");
        {
            let db = locked(&store).unwrap();
            assert_eq!(db.work_board().unwrap().tickets.len(), 1);
            let ticket = db.ticket("T-1").unwrap();
            assert_eq!(ticket.status, Status::InReview);
            assert_eq!(ticket.sessions.len(), 1);
            let session = &ticket.sessions[0];
            assert_eq!(session.bot, river);
            assert_eq!(session.id, worker);
            assert_eq!(session.state, "Completed");
            assert!(
                ticket
                    .log
                    .iter()
                    .any(|e| e.actor == river && e.text.contains("Verified the restore path"))
            );
            assert_eq!(db.local_submissions(worker).unwrap().len(), 1);
            assert!(db.local_submissions(chief_chat).unwrap().is_empty());
            let turns = db.local_submissions(owner_chat).unwrap();
            assert_eq!(turns.len(), 2);
            let report = turns[1].user_turn.as_ref().unwrap();
            assert_eq!(report["internal"], true);
            assert!(
                report["text"]
                    .as_str()
                    .unwrap()
                    .contains("verified-restore")
            );
            let saved = db.composer_draft(owner_chat).unwrap().unwrap();
            assert_eq!(saved.id, "unsent");
            assert_eq!(saved.payload["text"], DRAFT);
            assert_eq!(saved.payload["attachments"], json!([{"path":attachment}]));
        }
        // Reopen the completed working session. Its assignment links back
        // to the same ticket even after the owner's active run has ended.
        app.home_click(&format!("work-session-{worker}"));
        app.assert_visible("app-assignment", true);
        let prompt = locked(&store)
            .unwrap()
            .local_submissions(worker)
            .unwrap()
            .remove(0)
            .user_turn
            .unwrap();
        let (_, expected) =
            vorkspace_core::bot::tasks::assignment_presentation(prompt["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(
            vorkspace_core::bot::tasks::working_brief(expected),
            Some(("fixture-job-restore", Some("T-1")))
        );
        for _ in 0..2 {
            app.home_click("copy-app-instructions");
            let copied = app
                .cx
                .update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
            assert_eq!(copied.as_deref(), Some(expected));
            app.home_click("assignment-instructions");
        }
        app.home_click("open-assignment-ticket");
        app.assert_visible(&format!("work-session-{worker}"), true);
        app.assert_visible("work-start", false);
        app.home_click("work-done");
        app.assert_visible("work-done", false);
        let ticket = locked(&store).unwrap().ticket("T-1").unwrap();
        assert_eq!(ticket.status, Status::Done);
        assert_eq!(ticket.log.last().unwrap().actor, "user");
    });
}

#[test]
fn starting_an_unrelated_ticket_never_answers_the_owners_open_question() {
    const TEST: &str =
        "start_tests::starting_an_unrelated_ticket_never_answers_the_owners_open_question";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(&chief, "check-signing-channel");
        app.wait_for(&chief, "SIGNING-DECISION-REQUESTED");
        let (session, question, original, unrelated) = app.manager.read_with(&app.cx, |m, cx| {
            let session = m.chats[&chief].read(cx).summary.id;
            let db = locked(&m.store).unwrap();
            let question = db.bot_question(session).unwrap().unwrap();
            let original = db.ticket("T-1").unwrap();
            assert_eq!(original.status, Status::NeedsInput);
            db.edit_work(
                "tasks.create",
                &json!({"title":"Check the release notes", "owner":chief}),
            )
            .unwrap();
            (session, question, original, db.ticket("T-2").unwrap())
        });
        app.home_click("rail-board");
        app.home_click("work-ticket-T-2");
        app.assert_visible("work-error", false);
        app.home_click("work-start");
        app.assert_visible("work-error", true);
        app.assert_visible("work-back", true);
        app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(m.shared_roster.read(cx).questions()[&session], question);
            assert!(m.chats[&chief].read(cx).bot_settled());
            let db = locked(&m.store).unwrap();
            assert_eq!(db.local_submissions(session).unwrap().len(), 1);
            assert_eq!(db.bot_question(session).unwrap(), Some(question));
            assert_eq!(db.ticket("T-1").unwrap(), original);
            assert_eq!(db.ticket("T-2").unwrap(), unrelated);
        });
    });
}

#[test]
fn chief_adds_one_item_to_an_open_home_without_starting_a_ticket() {
    const TEST: &str = "start_tests::chief_adds_one_item_to_an_open_home_without_starting_a_ticket";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        app.send(
            &chief,
            "Add the recovery review to my action items for April 1, 2028 at 13:30.",
        );
        app.home_click("rail-home");
        app.wait_for(&chief, "ADDED-ITEM");
        app.assert_visible("send-item-0", true);
        app.manager.read_with(&app.cx, |m, _| {
            let db = locked(&m.store).unwrap();
            let items = db.action_items().unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].title, "Recovery review");
            assert_eq!(items[0].due.as_deref(), Some("2028-04-01 13:30"));
            assert!(!items[0].done);
            assert!(db.ticket("T-1").is_err());
        });
    });
}

#[test]
fn a_personal_item_sends_only_its_own_deadline_and_preserves_the_chat_draft() {
    use vorkspace_core::store::ActionEdit;
    const TEST: &str =
        "start_tests::a_personal_item_sends_only_its_own_deadline_and_preserves_the_chat_draft";
    run(TEST, |root| {
        let (mut app, [chief]) = fixture(root, TEST, ["Chief"]);
        app.select_chief(&chief);
        let (store, session) = app.manager.read_with(&app.cx, |m, cx| {
            let chat = m.chats[&chief].read(cx);
            (m.store.clone(), chat.summary.id)
        });
        let draft = app
            .manager
            .read_with(&app.cx, |m, cx| m.chats[&chief].read(cx).input.clone());
        draft.update(&mut app.cx, |field, cx| {
            field.set_text("private draft".into(), cx)
        });
        {
            let db = locked(&store).unwrap();
            db.edit_action_item(ActionEdit::Add {
                title: "Don't send this".into(),
                due: None,
            })
            .unwrap();
            db.edit_action_item(ActionEdit::Add {
                title: "Review the release checklist".into(),
                due: Some("2028-04-01 13:30".into()),
            })
            .unwrap();
        }
        let before = locked(&store).unwrap().action_items().unwrap();
        app.home_click("rail-home");
        app.home_click("send-item-0");
        app.home_click(&format!("send-to-{chief}"));
        app.wait_for(&chief, "RELEASE-REVIEWED");
        app.manager.read_with(&app.cx, |m, cx| {
            assert_eq!(m.active.as_ref(), Some(&chief));
            assert_eq!(
                m.chats[&chief].read(cx).input.read(cx).content,
                "private draft"
            );
        });
        {
            let db = locked(&store).unwrap();
            let sent = db.local_submissions(session).unwrap();
            assert_eq!(sent.len(), 1);
            let message = sent[0].user_turn.as_ref().unwrap();
            assert_ne!(message["internal"], true);
            assert_eq!(
                message["text"],
                "Review the release checklist\n\nDue 2028-04-01 13:30"
            );
            assert_eq!(db.action_items().unwrap(), before);
        }
        app.home_click("rail-home");
        app.assert_visible("send-item-0", true);
    });
}
