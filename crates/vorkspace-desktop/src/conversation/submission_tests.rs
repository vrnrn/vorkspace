use super::{receive_tests::loaded_conversation, *};
use std::path::PathBuf;
use vorkui::TestAppContext;

#[test]
fn delegated_task_live_inputs_keep_app_authorship_and_leave_human_lookalikes_exact() {
    use vorkspace_core::bot::tasks::assignment_presentation;
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.summary.title = "Check the closing order".into();
            let (controls, received) = std::sync::mpsc::channel();
            view.begin_turn(cx);
            view.turn.connect_for_test(controls);
            view.turn.set_ready(true);
            let machine = "Work only in /private/project. Check the final handover.";
            assert!(
                view.send_task_prompt(machine, "task-follow-up", None, cx)
                    .unwrap()
            );
            let Decision::Send(task) = received.try_recv().unwrap().decision else {
                panic!("expected delegated task input")
            };
            assert!(task.internal);
            assert_eq!(task.id, "task-follow-up");
            let (presentation, exact) = assignment_presentation(&task.text).unwrap();
            assert_eq!(presentation.body, "Check the closing order");
            assert_eq!(exact, machine);
            let literal = task.text;
            view.input
                .update(cx, |input, cx| input.set_text(literal.clone(), cx));
            view.send(cx);
            let Decision::Send(human) = received.try_recv().unwrap().decision else {
                panic!("expected human input")
            };
            assert!(!human.internal);
            assert_eq!(human.text, literal);
            assert_ne!(human.id, "task-follow-up");
        })
        .unwrap();
}

#[test]
fn dictation_focuses_the_composer_and_preserves_the_selection_without_sending() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    let draft = "Review this patch";
    window
        .update(cx, |view, w, cx| {
            w.set_ui_scale(0.8, cx);
            view.input.update(cx, |field, cx| {
                field.set_text(draft.into(), cx);
                field.select_range(7..11, cx);
            });
            w.blur(cx);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(490.), px(520.)));
    visual.run_until_parked();
    let mic = visual.debug_bounds("composer-dictation").unwrap();
    let send = visual.debug_bounds("composer-send").unwrap();
    assert!(mic.right() <= send.left());
    let center = visual.update(|w, _| w.logical_to_platform_bounds(mic).center());
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, w, cx| {
            assert!(view.input.focus_handle(cx).is_focused(w));
            let field = view.input.read(cx);
            assert_eq!(field.content, draft);
            assert_eq!(field.selection_range(), 7..11);
            assert!(!view.turn_in_flight());
        })
        .unwrap();
}

#[test]
fn changing_a_waiting_review_to_a_follow_up_restores_the_send_button() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    let rx = window
        .update(cx, |view, w, cx| {
            w.set_ui_scale(0.8, cx);
            let (controls, rx) = std::sync::mpsc::channel();
            view.begin_turn(cx);
            view.turn.connect_for_test(controls);
            view.turn.set_ready(true);
            view.input.update(cx, |field, cx| {
                field.set_text("/review the parser".into(), cx)
            });
            rx
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(880.), px(640.)));
    visual.run_until_parked();
    window.update(visual, |view, _, cx| view.send(cx)).unwrap();
    visual.run_until_parked();
    assert!(rx.try_recv().is_err());
    assert!(visual.debug_bounds("send-notice").is_some());
    window
        .update(visual, |view, _, cx| {
            view.input.update(cx, |field, cx| {
                field.set_text("Just check the parser".into(), cx)
            });
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("send-notice").is_none());
    let button = visual.debug_bounds("composer-send").unwrap();
    let center = visual.update(|w, _| w.logical_to_platform_bounds(button).center());
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
    let Decision::Send(message) = rx.try_recv().unwrap().decision else {
        panic!("Expected the edited follow-up")
    };
    assert_eq!(message.text, "Just check the parser");
    assert!(rx.try_recv().is_err());
}

#[test]
fn active_send_obeys_the_same_gate_as_the_button_and_keeps_a_rejected_draft() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            let (controls, rx) = std::sync::mpsc::channel();
            view.begin_turn(cx);
            view.turn.connect_for_test(controls);
            view.turn.set_ready(true);
            view.input
                .update(cx, |field, cx| field.set_text(" /PLAN review".into(), cx));
            view.send(cx);
            assert!(rx.try_recv().is_err());
            view.input
                .update(cx, |field, cx| field.set_text("More context".into(), cx));
            view.send(cx);
            view.send(cx);
            let Decision::Send(message) = rx.try_recv().unwrap().decision else {
                panic!("Expected a message")
            };
            assert_eq!(message.text, "More context");
            assert!(rx.try_recv().is_err());
            view.apply_receipts(Some((message.id, Err("Turn is closing".into()))), cx);
            view.status = "Streaming…".into();
            assert_eq!(view.composer_draft.refusal, Some("Draft kept"));
            assert_eq!(view.failure_reason(), Some("Turn is closing"));
            view.turn.details_scroll = Some(Default::default());
            assert_eq!(view.input.read(cx).content, "More context");
            assert!(!view.composer_draft.submitting());
            assert!(rx.try_recv().is_err());
            view.input
                .update(cx, |field, cx| field.set_text("Revised".into(), cx));
            view.persist_composer(cx);
            assert!(view.composer_draft.refusal.is_none());
            assert!(view.failure_reason().is_none());
            assert!(view.turn.details_scroll.is_none());
        })
        .unwrap();
}

#[test]
fn unknown_provider_keeps_the_draft_and_refuses_to_start() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    let provider = "invalid";
    window
        .update(cx, |view, _, cx| {
            view.summary.provider = provider.into();
            view.input
                .update(cx, |input, cx| input.set_text("My unsent draft".into(), cx));
            view.attachments = vec!["/missing/retained.png".into()];
            let generation = view.submission_generation;
            view.send(cx);
            assert!(!view.responding());
            assert!(view.status.contains("Unknown provider"));
            assert_eq!(view.input.read(cx).content.as_str(), "My unsent draft");
            assert_eq!(
                view.attachments,
                vec![std::path::PathBuf::from("/missing/retained.png")]
            );
            assert_eq!(view.submission_generation, generation);
            assert!(view.transcript.read(cx).source_rows().is_empty());
            assert!(
                locked(&view.store)
                    .unwrap()
                    .local_submissions(view.summary.id)
                    .unwrap()
                    .is_empty()
            );
            view.input
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            view.attachments.clear();
            view.launch_prompt("Direct retry".into(), cx);
            assert!(!view.responding());
            assert!(view.transcript.read(cx).source_rows().is_empty());
        })
        .unwrap();
}

#[test]
fn dropped_sender_releases_the_current_ui_without_replay() {
    let cx = &mut TestAppContext::new();
    for stop_before_close in [false, true] {
        let window = loaded_conversation(cx);
        let (tx, rx) = async_channel::bounded(1);
        let (generation, owner, attempt, rows) = window
            .update(cx, |view, _, cx| {
                let attempt = format!("dropped-sender-{stop_before_close}");
                let owner = {
                    let store = locked(&view.store).unwrap();
                    store
                        .reserve_local_submission(
                            view.summary.id,
                            vorkspace_core::store::SubmissionInput {
                                attempt_id: attempt.clone(),
                                user_turn_id: "sent-turn".into(),
                                payload_json: "{\"text\":\"Sent message\"}".into(),
                                user_turn: Some(
                                    serde_json::json!({"id":"sent-turn","role":"user","text":"Sent message","attachments":[]}),
                                ),
                            },
                        )
                        .unwrap();
                    assert!(store.dispatch_local_submission(&attempt).unwrap().claimed);
                    store.local_submission_owner()
                };
                view.begin_turn(cx);
                let rows = vec![
                    vorkspace_core::transcript::Row {
                        role: "user".into(),
                        text: "Sent message".into(),
                        first: true,
                        sent_at: Some(1),
                    },
                    vorkspace_core::transcript::Row {
                        role: "assistant".into(),
                        text: "Partial response".into(),
                        first: true,
                        sent_at: Some(2),
                    },
                ];
                view.transcript
                    .update(cx, |view, cx| view.patch(0, rows.clone(), cx));
                view.input
                    .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
                let (controls, _) = std::sync::mpsc::channel();
                view.turn.connect_for_test(controls);
                view.approvals.push_back(Approval {
                    id: "approval".into(),
                    title: "Approve".into(),
                    detail: String::new(),
                    can_remember: false,
                });
                let question = cx.new_entity(|cx| {
                    crate::composer::questions::QuestionCard::new(
                        vorkspace_core::agent::Question {
                            id: "question".into(),
                            title: "Question".into(),
                            items: vec![],
                            auto_resolve_at: None,
                        },
                        cx,
                    )
                });
                view.questions.push_back((question, vec![]));
                let generation = view.submission_generation;
                view.receive_turn_updates(
                    rx,
                    turn_projection::TurnProjection::new(generation, view.summary.provider.clone(), view.summary.provider_id.clone(), None),
                    cx,
                );
                if stop_before_close {
                    view.stop(cx);
                }
                (generation, owner, attempt, rows)
            })
            .unwrap();
        cx.run_until_parked();
        // Match the worker RAII ordering: release acceptance ownership before
        // the last sender disappears. Recovery must never infer non-delivery.
        owner.release(&attempt);
        drop(tx);
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert!(!view.turn_in_flight());
                assert!(
                    !view.turn.connected()
                        && view.approvals.is_empty()
                        && view.questions.is_empty()
                );
                assert_eq!(view.status, UNCONFIRMED_TURN);
                assert_eq!(
                    view.submission_generation, generation,
                    "no automatic replay starts a new turn"
                );
                assert_eq!(view.input.read(cx).content.as_str(), "Unsent draft");
                assert_eq!(view.transcript.read(cx).source_rows(), rows);
                assert!(
                    view.transcript.read(cx).turns[&1].completed_at.is_some(),
                    "streaming was ended"
                );
                let receipt = view
                    .unconfirmed_submission
                    .as_ref()
                    .expect("ordinary recovery refresh ran");
                assert_eq!(receipt.attempt_id, attempt);
                assert_eq!(receipt.phase, "uncertain");
                assert!(receipt.outcome.is_none());
            })
            .unwrap();
    }
}

#[test]
fn losing_the_final_update_reconciles_the_offered_draft_without_erasing_new_text() {
    // An observer from a new window has no in-memory record of the follow-up.
    for (rejoined, outcome, replacement, expected) in [
        (false, "completed", "", ""),
        (false, "completed", "Next question", "Next question"),
        (true, "failed", "", "Follow up"),
        (true, "failed", "New typing", "New typing"),
        (true, "uncertain", "", ""),
    ] {
        let cx = &mut TestAppContext::new();
        let window = loaded_conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.begin_turn(cx);
                let live = if rejoined {
                    let id = "previous-window";
                    locked(&view.store).unwrap().save_composer_draft(view.summary.id, id, &serde_json::json!({
                        "text":"Follow up", "cwd":view.summary.cwd, "selectionStart":9, "selectionEnd":9, "attachments":[]
                    })).unwrap();
                    id.to_string()
                } else {
                    view.input.update(cx, |i, cx| i.set_text("Follow up".into(), cx));
                    view.prepare_composer_submission(cx).unwrap()
                };
                if !replacement.is_empty() {
                    view.input
                        .update(cx, |i, cx| i.set_text(replacement.into(), cx));
                }
                {
                    let db = locked(&view.store).unwrap();
                    for id in ["opening", live.as_str()] {
                        db.reserve_local_submission(
                            view.summary.id,
                            vorkspace_core::store::SubmissionInput {
                                attempt_id: id.into(),
                                user_turn_id: id.into(),
                                payload_json: serde_json::json!({"text":id}).to_string(),
                                user_turn: None,
                            },
                        )
                        .unwrap();
                        db.dispatch_local_submission(id).unwrap();
                        let result = if id == "opening" { "completed" } else { outcome };
                        db.settle_local_submission(id, result, None).unwrap();
                    }
                }
                view.turn_updates_closed(view.submission_generation, Some("opening"), cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert_eq!(view.turn.state, TurnState::Settled(TurnOutcome::Completed));
                assert_eq!(view.input.read(cx).content.as_str(), expected);
            })
            .unwrap();
    }
}

#[test]
fn a_lost_final_update_clears_the_missing_thread_before_another_send() {
    use vorkspace_core::store::{ProviderSource, SubmissionInput};
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.begin_turn(cx);
            let id = view.summary.id;
            {
                let store = locked(&view.store).unwrap();
                store.save_agent_preferences(id, &view.settings).unwrap();
                let mut source = ProviderSource::new(&view.summary, &view.settings);
                assert!(
                    store
                        .record_provider_session(&source, "gone", false)
                        .unwrap()
                );
                source.provider_id = Some("gone".into());
                view.summary.provider_id = source.provider_id.clone();
                store
                    .reserve_local_submission(
                        id,
                        SubmissionInput {
                            attempt_id: "lost".into(),
                            user_turn_id: "lost".into(),
                            payload_json: "{}".into(),
                            user_turn: None,
                        },
                    )
                    .unwrap();
                store.dispatch_local_submission("lost").unwrap();
                let mut writer = store.start_turn_history(id).unwrap();
                assert!(
                    store
                        .end_missing_session(&source, &mut Vec::new(), &mut writer)
                        .unwrap()
                );
                store
                    .settle_local_submission("lost", "failed", Some("Session missing".to_owned()))
                    .unwrap();
            }
            let generation = view.submission_generation;
            view.turn_updates_closed(generation, Some("lost"), cx);
            view.input.update(cx, |i, cx| i.set_text("Next".into(), cx));
            assert!(view.turn_in_flight());
            view.send(cx);
            assert_eq!(view.submission_generation, generation);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.turn.state, TurnState::Settled(TurnOutcome::Failed));
            assert!(view.summary.provider_id.is_none());
            assert!(view.history_ready());
            assert_eq!(view.input.read(cx).content.as_str(), "Next");
            assert_eq!(
                view.transcript.read(cx).source_rows()[0].role,
                "session-boundary"
            );
        })
        .unwrap();
}

#[test]
fn an_old_dropped_sender_cannot_release_a_successor_turn() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    let (tx, rx) = async_channel::bounded(1);
    let (generation, epoch, cancel) = window
        .update(cx, |view, _, cx| {
            view.begin_turn(cx);
            view.receive_turn_updates(
                rx,
                turn_projection::TurnProjection::new(
                    view.submission_generation,
                    view.summary.provider.clone(),
                    view.summary.provider_id.clone(),
                    None,
                ),
                cx,
            );
            view.begin_turn(cx);
            view.status = "Successor turn is working".into();
            let (controls, _) = std::sync::mpsc::channel();
            let cancel = view.turn.connect_for_test(controls);
            view.turn.set_ready(true);
            (
                view.submission_generation,
                view.submission_recovery_epoch,
                cancel,
            )
        })
        .unwrap();
    cx.run_until_parked();
    drop(tx);
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.submission_generation, generation);
            assert!(view.responding());
            assert!(view.turn.connected() && view.turn.ready());
            assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
            assert_eq!(view.submission_recovery_epoch, epoch);
            assert_eq!(view.status, "Successor turn is working");
        })
        .unwrap();
}

#[test]
fn failed_launch_keeps_the_draft_and_attachments_out_of_sent_history() {
    let cx = &mut TestAppContext::new();
    for text in [
        "First message".to_owned(),
        "🙂 café\n".repeat(400),
        String::new(),
    ] {
        let window = loaded_conversation(cx);
        let attachment = PathBuf::from("/missing/optimistic-attachment.png");
        window
            .update(cx, |view, _, cx| {
                view.attachments.push(attachment.clone());
                view.input
                    .update(cx, |input, cx| input.set_text(text.clone(), cx));
                view.send(cx);
                assert!(view.responding());
                // The message shows as sent while the CLI starts.
                assert!(view.input.read(cx).content.is_empty());
                assert!(view.attachments.is_empty());
                let rows = view.transcript.read(cx).source_rows();
                assert!(rows[0].first && rows[0].role == "user");
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.role == "user")
                        .map(|row| row.text.as_str())
                        .collect::<String>(),
                    text
                );
                assert_eq!(
                    vorkspace_core::transcript::attachments::paths(rows.last().unwrap()).unwrap(),
                    std::slice::from_ref(&attachment)
                );
                // Sending does not synchronously save or wait for a draft.
                assert!(view.composer_draft.submitting());
            })
            .unwrap();
        super::receive_tests::settle_turn(window, cx);
        window
            .update(cx, |view, _, cx| {
                assert!(!view.responding());
                assert_ne!(view.status, UNCONFIRMED_TURN);
                assert_eq!(view.input.read(cx).content.as_str(), text.as_str());
                assert_eq!(view.attachments, std::slice::from_ref(&attachment));
                assert!(view.transcript.read(cx).source_rows().is_empty());
                assert!(view.summary.has_default_title());
                assert!(!view.summary.has_messages);
                assert_eq!(view.turn_state(), TurnState::Settled(TurnOutcome::Failed));
                // The notice stays short. Asking says what to fix.
                assert_eq!(view.composer_draft.refusal, Some("Draft kept"));
                assert_eq!(view.failure_reason().unwrap(), view.status);
                assert!(view.turn.details_scroll.is_none());
                view.composer_draft.flush().unwrap();
                let db = locked(&view.store).unwrap();
                let draft = db.composer_draft(view.summary.id).unwrap().unwrap();
                assert_eq!(draft.payload["text"], text);
                assert_eq!(
                    draft.payload["attachments"][0]["path"],
                    attachment.to_str().unwrap()
                );
                assert!(db.load(view.summary.id).unwrap().rows.is_empty());
                let receipts = db.local_submissions(view.summary.id).unwrap();
                assert_eq!(receipts.len(), 1);
                assert_eq!(receipts[0].outcome.as_deref(), Some("failed"));
            })
            .unwrap();
    }
}

#[test]
fn edits_during_setup_do_not_auto_send_when_the_first_prompt_fails() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.settings.plan = true;
            view.input.update(cx, |input, cx| {
                input.set_text("Start the review".into(), cx)
            });
            view.send(cx);
            assert!(view.responding());
            assert_eq!(view.status, "Connecting…");
            assert!(
                view.settings.plan,
                "the offered message keeps its intent until accepted"
            );
            assert_eq!(view.transcript.read(cx).source_rows().len(), 1);
            view.send(cx);
            view.input
                .update(cx, |input, cx| input.set_text("Follow up".into(), cx));
            view.send(cx);
            assert_eq!(view.input.read(cx).content, "Follow up");
            assert!(view.composer_draft.tried_send);
            view.input
                .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
        })
        .unwrap();
    super::receive_tests::settle_turn(window, cx);
    window
        .update(cx, |view, _, cx| {
            assert!(!view.responding());
            // Neither message is lost, and the refused one comes first.
            let both = "Start the review\n\nUnsent draft";
            assert_eq!(view.input.read(cx).content, both);
            assert_eq!(view.composer_draft.refusal, Some("Draft kept"));
            assert!(view.settings.plan);
            // The provider can fail before the autosave debounce fires.
            view.composer_draft.flush().unwrap();
            let current = locked(&view.store)
                .unwrap()
                .composer_draft(view.summary.id)
                .unwrap()
                .unwrap();
            assert_eq!(current.payload["text"], both);
            assert!(view.transcript.read(cx).source_rows().is_empty());
            let db = locked(&view.store).unwrap();
            let receipts = db.local_submissions(view.summary.id).unwrap();
            assert_eq!(receipts.len(), 1);
            assert_eq!(
                receipts[0].user_turn.as_ref().unwrap()["text"],
                "Start the review"
            );
            assert!(db.load(view.summary.id).unwrap().rows.is_empty());
        })
        .unwrap();
}

#[test]
fn stop_before_dispatch_preserves_the_draft_without_admitting_a_turn() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.input.update(cx, |input, cx| {
                input.set_text("Keep this message".into(), cx)
            });
            view.send(cx);
            assert!(view.responding());
            view.stop(cx);
            assert!(!view.responding());
            assert_eq!(view.input.read(cx).content, "Keep this message");
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert!(!view.is_stopping());
            assert_eq!(view.input.read(cx).content, "Keep this message");
            view.composer_draft.flush().unwrap();
            assert!(view.transcript.read(cx).source_rows().is_empty());
            let store = locked(&view.store).unwrap();
            assert!(store.load(view.summary.id).unwrap().rows.is_empty());
            assert!(store.local_submissions(view.summary.id).unwrap().is_empty());
            let saved = store.composer_draft(view.summary.id).unwrap().unwrap();
            assert_eq!(saved.payload["text"], "Keep this message");
        })
        .unwrap();
}

/// The CLI's own copy takes the place of the one shown on Enter.
#[test]
fn an_accepted_message_replaces_the_one_already_shown_without_moving_it() {
    use vorkspace_core::transcript::Row;
    use vorkspace_runtime::runtime::{TranscriptPatch, TurnTransition, Update};
    for typed in ["", "Next idea"] {
        let cx = &mut TestAppContext::new();
        let window = loaded_conversation(cx);
        let row = |role: &str, text: &str| Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        };
        let (id, mut projection) = window
            .update(cx, |view, _, cx| {
                view.transcript.update(cx, |transcript, cx| {
                    transcript.patch(
                        0,
                        vec![row("user", "Before"), row("assistant", "Reply")],
                        cx,
                    )
                });
                view.input
                    .update(cx, |input, cx| input.set_text("Ten films".into(), cx));
                view.persist_composer(cx);
                view.composer_draft.flush().unwrap();
                let id = view.prepare_composer_submission(cx).unwrap();
                view.begin_turn(cx);
                let (controls, _rx) = std::sync::mpsc::channel();
                view.turn.connect_for_test(controls);
                view.offer_composer_submission("Ten films", cx);
                let projection = turn_projection::TurnProjection::new(
                    view.submission_generation,
                    view.summary.provider.clone(),
                    view.summary.provider_id.clone(),
                    None,
                );
                (id, projection)
            })
            .unwrap();
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(vorkui::size(px(880.), px(640.)));
        visual.run_until_parked();
        window
            .update(visual, |view, _, cx| {
                assert!(view.input.read(cx).content.is_empty());
                let saved = locked(&view.store)
                    .unwrap()
                    .composer_draft(view.summary.id)
                    .unwrap();
                assert_eq!(saved.unwrap().payload["text"], "Ten films");
                view.input
                    .update(cx, |input, cx| input.set_text(typed.into(), cx));
            })
            .unwrap();
        visual.run_until_parked();
        let bubbles = |cx: &mut vorkui::VisualTestContext| {
            window
                .update(cx, |_, w, _| {
                    w.painted_quads()
                        .into_iter()
                        .filter(|q| {
                            q.bounds.size.width > q.bounds.size.height
                                && q.corner_radii.top_left.0 * 2. == q.bounds.size.height.0
                        })
                        .map(|q| q.bounds)
                        .collect::<Vec<_>>()
                })
                .unwrap()
        };
        let before = bubbles(visual);
        assert!(!before.is_empty());
        window
            .update(visual, |view, _, cx| {
                projection.apply(
                    view,
                    Update {
                        transition: TurnTransition::MessageAccepted(id.clone()),
                        transcript: TranscriptPatch::Tail {
                            start: 2,
                            rows: vec![row("user", "Ten films")],
                        },
                        status: "Connecting…".into(),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.transcript.read(cx).source_rows().len(), 3);
                assert!(!view.composer_draft.submitting() && !view.composer_draft.offered());
                assert_eq!(view.input.read(cx).content, typed);
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(bubbles(visual), before);
        window
            .update(visual, |view, _, _| {
                view.composer_draft.flush().unwrap();
                let saved = locked(&view.store)
                    .unwrap()
                    .composer_draft(view.summary.id)
                    .unwrap();
                let saved = saved.map(|draft| draft.payload["text"].as_str().unwrap().to_owned());
                assert_eq!(saved.unwrap_or_default(), typed);
            })
            .unwrap();
    }
}
