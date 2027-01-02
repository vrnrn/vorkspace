use super::*;
use std::{rc::Rc, sync::Mutex};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle, size};

fn chat(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        input::bind(cx);
        let store = Store::test(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/private/tmp/bot-chat-ui").unwrap();
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                view.loaded = true;
                view.configure_bot(
                    &Bot {
                        name: "Sam".into(),
                        ..Default::default()
                    },
                    "/private/tmp".into(),
                    cx,
                );
                view.bot_post_reports(&[("assistant", "Checking the change.")], cx)
                    .unwrap();
                view.input
                    .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
                view
            })
        })
        .unwrap()
    })
}

#[test]
fn failed_bot_chat_restores_only_the_failed_human_prompt_and_its_files() {
    use vorkspace_core::transcript::attachments;

    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(1000.), px(800.)));
    let files = [PathBuf::from("/private/tmp/failure-report.txt")];
    window
        .update(visual, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            view.summary.provider_id = Some("thread".into());
            view.bot_post_reports(
                &[
                    ("user", "Previous request"),
                    ("bot-system", "Background report"),
                ],
                cx,
            )
            .unwrap();
            view.fail_turn_for_test();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("continue-failed-turn").is_some());
    assert!(visual.debug_bounds("edit-failed-prompt").is_none());
    window
        .update(visual, |view, _, cx| {
            view.bot_post_reports(
                &[
                    ("user", "Check the report"),
                    (
                        attachments::ROLE,
                        &attachments::from_paths(&files).to_string(),
                    ),
                ],
                cx,
            )
            .unwrap();
            view.fail_turn_for_test();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let edit = visual.debug_bounds("edit-failed-prompt").unwrap();
    visual.simulate_click(edit.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("failed-turn-notice").is_none());
    window
        .update(visual, |view, _, cx| {
            assert_eq!(view.input.read(cx).content, "Check the report");
            assert_eq!(view.attachments, files);
            assert!(view.turn_failed(), "editing must never send the prompt");
        })
        .unwrap();
}

#[test]
fn long_failure_details_scroll_by_keyboard_and_reopen_at_the_top() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(1000.), px(800.)));
    window
        .update(visual, |view, window, cx| {
            view.input
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            view.summary.provider_id = Some("thread".into());
            view.bot_post_reports(&[("user", "Check the installer")], cx)
                .unwrap();
            view.fail_turn_for_test();
            view.set_status_for_test(&"Missing package file\n".repeat(21));
            window.focus(&view.input.focus_handle(cx), cx);
            cx.notify();
        })
        .unwrap();
    let details = |cx: &mut VisualTestContext| {
        window
            .read_with(cx, |view, _| view.turn.details_scroll.clone())
            .unwrap()
    };
    visual.run_until_parked();
    let key = crate::controls::press_key;
    key(visual, "shift-tab");
    assert!(visual.update(|w, _| w.debug_focused("failed-turn-details")));
    key(visual, "enter");
    let scroll = details(visual).expect("the disclosure opens from the keyboard");
    assert!(scroll.max_offset().y > scroll.bounds().size.height);
    key(visual, "down");
    let line = scroll.offset().y;
    assert!(line < px(0.));
    key(visual, "tab");
    assert!(visual.update(|w, _| w.debug_focused("failure-details")));
    key(visual, "pagedown");
    assert!(scroll.offset().y < line);
    key(visual, "pageup");
    key(visual, "up");
    assert_eq!(scroll.offset().y, px(0.));
    key(visual, "end");
    key(visual, "down");
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
    key(visual, "home");
    assert_eq!(scroll.offset().y, px(0.));
    key(visual, "end");
    key(visual, "shift-tab");
    key(visual, "enter");
    assert!(details(visual).is_none());
    key(visual, "enter");
    assert_eq!(details(visual).unwrap().offset().y, px(0.));
}

#[test]
fn island_status_distinguishes_finished_work_from_attention_and_active_turns() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, _| {
            view.history_read = history::ReadState::Idle;
            view.status = "Ready".into();
            view.summary.has_messages = true;
            assert_eq!(view.bot_status_label(), "Done");
            view.set_running_for_test(true);
            view.status = "Thinking…".into();
            assert_eq!(view.bot_status_label(), "Thinking");
            view.status = "Running a tool".into();
            assert_eq!(view.bot_status_label(), "Working");
            view.settings.usage_limit = Some(Default::default());
            assert_eq!(view.bot_status_label(), "Usage limit reached");
            view.settings.usage_limit = None;
            view.set_running_for_test(false);
            view.status = "Provider disconnected".into();
            assert_eq!(
                view.bot_status_label(),
                "Needs attention",
                "an error must never look done"
            );
        })
        .unwrap();
}

#[test]
fn operator_is_limited_to_the_current_bot_turn_and_its_access() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, _| {
            assert!(!view.operator_allows("models.list"));
            view.settings.access = AccessMode::ReadOnly;
            view.set_running_for_test(true);
            assert!(view.operator_allows("models.list"));
            assert!(view.operator_allows("memory.read"));
            assert!(!view.operator_allows("memory.add"));
            assert!(!view.operator_allows("habits.run"));
            assert!(!view.operator_allows("bots.send"));
            view.settings.access = AccessMode::FullAccess;
            assert!(!view.operator_allows("bots.send"));
            assert!(!view.operator_allows("memory.add"));
            view.set_running_for_test(false);
            assert!(!view.operator_allows("models.list"));
            view.set_running_for_test(true);
            assert!(view.operator_allows("bots.send"));
            assert!(view.operator_allows("memory.add"));
            view.loaded = false;
            assert!(!view.operator_allows("bots.send"));
            view.loaded = true;
            view.turn.state = TurnState::Stopping;
            assert!(!view.operator_allows("models.list"));
        })
        .unwrap();
}

#[test]
fn a_live_peer_request_cannot_be_reused_by_another_human_origin() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, _| {
            let first = vorkspace_core::bot::RequestOrigin {
                session: 7,
                message_id: "first".into(),
            };
            let second = vorkspace_core::bot::RequestOrigin {
                session: 7,
                message_id: "second".into(),
            };
            view.set_running_for_test(true);
            view.turn.peer = Some(vorkspace_core::bot::peers::Origin {
                id: "sender".into(),
                name: "Sender".into(),
                hop: 1,
                answer: false,
                request: Some("request".into()),
                reply_to: None,
                request_origin: Some(first.clone()),
            });
            assert_eq!(
                view.peer_request_id("sender", Some(&first)).unwrap(),
                "request"
            );
            assert!(view.peer_request_id("sender", Some(&second)).is_err());
            assert!(view.peer_request_id("sender", None).is_err());
            assert!(view.peer_request_id("other-sender", Some(&first)).is_err());
            view.turn.peer.as_mut().unwrap().request_origin = None;
            assert_eq!(view.peer_request_id("sender", None).unwrap(), "request");
            view.set_running_for_test(false);
        })
        .unwrap();
}

#[test]
fn main_followups_require_the_live_peer_and_reject_drafts_approvals_and_human_intervention() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, cx| {
            let root = vorkspace_core::bot::RequestOrigin {
                session: 7,
                message_id: "human".into(),
            };
            let sender = Bot {
                id: "sender".into(),
                name: "Sender".into(),
                ..Bot::default()
            };
            let prompt = vorkspace_core::bot::peers::request_for_main(
                &sender,
                "Work",
                None,
                0,
                "assignment".into(),
                Some(root.clone()),
            )
            .unwrap()
            .0;
            view.input
                .clone()
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            view.bot_post_reports(&[("bot-system", &prompt)], cx)
                .unwrap();
            view.set_running_for_test(true);
            let (tx, _rx) = std::sync::mpsc::channel();
            view.turn.connect_for_test(tx);
            view.turn.peer = vorkspace_core::bot::peers::origin(&prompt);
            assert!(view.owns_work_request(Some(&root), cx));
            let generation = view.submission_generation;
            assert!(view.peer_delivery_status(Some(generation)).is_none());
            assert!(
                view.peer_delivery_status(Some(generation + 1))
                    .unwrap()
                    .is_err()
            );
            view.turn.set_ready(true);
            assert_eq!(view.peer_delivery_status(Some(generation)), Some(Ok(())));
            assert_eq!(
                view.main_peer_followup_request("sender", Some(&root), cx),
                Some("assignment")
            );
            let other = vorkspace_core::bot::RequestOrigin {
                session: 7,
                message_id: "other-human".into(),
            };
            assert!(
                view.main_peer_followup_request("sender", Some(&other), cx)
                    .is_none()
            );
            assert!(
                view.main_peer_followup_request("another", Some(&root), cx)
                    .is_none()
            );
            assert!(
                view.main_peer_followup_request("sender", None, cx)
                    .is_none()
            );
            view.input
                .clone()
                .update(cx, |input, cx| input.set_text("Private draft".into(), cx));
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
            assert_eq!(&*view.input.read(cx).content, "Private draft");
            view.input
                .clone()
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            view.request_approval_for_test("approval", "Permission");
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
            view.approvals.clear();
            let question = cx.new_entity(|cx| {
                crate::composer::questions::QuestionCard::new(
                    vorkspace_core::agent::Question {
                        id: "optional".into(),
                        title: "A decision".into(),
                        auto_resolve_at: Some(vorkspace_core::time::now_ms() + 120_000),
                        items: vec![vorkspace_core::agent::QuestionItem {
                            id: "choice".into(),
                            prompt: "Which one?".into(),
                            multiple: false,
                            allow_custom: true,
                            options: Vec::new(),
                        }],
                    },
                    cx,
                )
            });
            view.questions.push_back((question, Vec::new()));
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
            view.questions.clear();
            view.turn.state = TurnState::Reconnecting;
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
            view.turn.state = TurnState::Stopping;
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
            view.turn.state = TurnState::Running;
            view.transcript.update(cx, |transcript, cx| {
                let start = transcript.source_rows().len();
                transcript.patch(
                    start,
                    vec![vorkspace_core::transcript::Row {
                        role: "user".into(),
                        text: "I am taking over this work".into(),
                        first: true,
                        sent_at: None,
                    }],
                    cx,
                );
            });
            assert!(
                view.turn.peer.is_some(),
                "cached peer metadata alone is not authority"
            );
            assert!(!view.owns_work_request(Some(&root), cx));
            assert!(
                view.main_peer_followup_request("sender", Some(&root), cx)
                    .is_none()
            );
        })
        .unwrap();
}

#[test]
fn typing_keeps_the_unchanged_bot_transcript_rendered() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(900.), px(680.)));
    window
        .update(visual, |view, window, cx| {
            window.focus(&view.input.focus_handle(cx), cx);
        })
        .unwrap();
    visual.run_until_parked();
    // Establish the nonempty composer and its final geometry before measuring.
    visual.simulate_input("a");
    visual.run_until_parked();
    let (transcript, draft, source, renders) = window
        .read_with(visual, |view, cx| {
            let transcript = view.transcript.read(cx);
            (
                view.transcript.clone(),
                view.input.read(cx).content.to_string(),
                transcript.source_rows().to_vec(),
                transcript.render_passes,
            )
        })
        .unwrap();
    for _ in 0..60 {
        visual.simulate_input("a");
        visual.run_until_parked();
    }
    transcript.read_with(visual, |view, _| {
        assert_eq!(view.render_passes, renders);
        assert_eq!(view.source_rows(), source);
    });
    window
        .update(visual, |view, window, cx| {
            assert_eq!(
                view.input.read(cx).content.as_str(),
                draft + &"a".repeat(60)
            );
            assert!(view.input.focus_handle(cx).is_focused(window));
        })
        .unwrap();

    window
        .update(visual, |view, _, cx| {
            view.bot_post_reports(&[("assistant", "A newly published reply.")], cx)
                .unwrap();
        })
        .unwrap();
    visual.run_until_parked();
    transcript.read_with(visual, |view, _| {
        assert!(view.render_passes > renders);
        assert_eq!(
            view.source_rows().last().unwrap().text,
            "A newly published reply."
        );
    });
}

#[test]
fn unchanged_header_does_not_notify_the_chat_or_rebuild_its_transcript() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::cell::Cell;
    let window = chat(cx);
    window
        .update(cx, |view, _, cx| view.show_bot_header(None, cx))
        .unwrap();
    cx.run_until_parked();
    let transcript = window
        .read_with(cx, |view, _| view.transcript.clone())
        .unwrap();
    let chat = window.root(cx).unwrap();
    let notifications = Rc::new(Cell::new(0));
    let observed = notifications.clone();
    let _subscription =
        cx.update(|cx| cx.observe(&chat, move |_, _| observed.set(observed.get() + 1)));
    let renders = transcript.read_with(cx, |view, _| view.render_passes);
    window
        .update(cx, |view, _, cx| view.show_bot_header(None, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 0);
    assert_eq!(
        transcript.read_with(cx, |view, _| view.render_passes),
        renders
    );
}

impl Conversation {
    pub(crate) fn test_live_controls(&mut self) -> std::sync::mpsc::Receiver<Control> {
        let (controls, receive) = std::sync::mpsc::channel();
        self.set_running_for_test(true);
        self.turn.connect_for_test(controls);
        self.turn.set_ready(true);
        receive
    }

    pub(crate) fn test_peer_result(&mut self, id: String, result: Result<(), String>) {
        self.apply_peer_receipt(false, Some(&(id, result)));
    }
}

#[test]
fn direct_peer_cannot_expand_the_senders_access_or_wait_for_an_idle_slot() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            view.settings.access = AccessMode::FullAccess;
            let controls = view.test_live_controls();
            let (reply, _) = async_channel::bounded(1);
            let denied =
                view.send_peer_prompt("Provide context".into(), 1, AccessMode::Auto, reply, cx);
            assert!(denied.unwrap_err().contains("broader access"));
            assert!(controls.try_recv().is_err());

            view.turn.set_ready(false);
            let (reply, _) = async_channel::bounded(1);
            let refused = view.send_peer_prompt(
                "Provide context".into(),
                1,
                AccessMode::FullAccess,
                reply,
                cx,
            );
            assert!(refused.unwrap_err().contains("Waiting for the agent"));
            view.turn.set_ready(true);
            assert!(
                controls.try_recv().is_err(),
                "an earlier refusal cannot run later"
            );

            let (reply, receipt) = async_channel::bounded(1);
            view.send_peer_prompt(
                "A fresh message".into(),
                3,
                AccessMode::FullAccess,
                reply,
                cx,
            )
            .unwrap();
            let sent = controls.try_recv().unwrap();
            assert!(view.live_input_available(Kind::Codex, cx).is_err());
            receipt.close();
            assert!(view.live_input_available(Kind::Codex, cx).is_ok());
            view.test_peer_result(sent.id, Ok(()));
            assert!(
                controls.try_recv().is_err(),
                "a late acknowledgement cannot resend the message"
            );
            let (reply, _receipt) = async_channel::bounded(1);
            view.send_peer_prompt("A nearer Bot".into(), 1, AccessMode::FullAccess, reply, cx)
                .unwrap();
            let Decision::Send(message) = controls.try_recv().unwrap().decision else {
                panic!("Expected a live Bot message")
            };
            assert_eq!(message.peer_hop, 1);
        })
        .unwrap();
}

#[test]
fn a_selected_codex_skill_waits_in_the_bot_draft_until_the_next_turn() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    let rx = window
        .update(cx, |view, w, cx| {
            crate::composer::composer_completion::bind(cx);
            crate::popover::bind(cx);
            view.sample_commands(Kind::Codex, cx);
            let (controls, rx) = std::sync::mpsc::channel();
            view.begin_turn(cx);
            view.turn.connect_for_test(controls);
            view.turn.set_ready(true);
            w.focus(&view.input.focus_handle(cx), cx);
            view.input
                .update(cx, |input, cx| input.set_text("Use $code".into(), cx));
            rx
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert!(rx.try_recv().is_err());
    window
        .update(cx, |view, _, cx| {
            assert_eq!(
                view.live_input_available(Kind::Codex, cx),
                Err("Send this skill when Codex finishes replying.")
            );
            assert!(view.composer_draft.tried_send);
            assert!(!view.composer_draft.submitting());
            view.turn = Default::default();
            let draft = &view.input.read(cx).content;
            assert_eq!(draft, "Use $code-review ");
            assert_eq!(
                view.completion.read(cx).codex_skills(draft),
                [("code-review".into(), "skill://project/code-review".into())]
            );
        })
        .unwrap();
}

#[test]
fn held_back_reports_can_go_out_once_the_usage_limit_resets() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    let view = window.root(cx).unwrap();
    let ended = Rc::new(std::cell::Cell::new(0));
    let _events = cx.update(|cx| {
        let ended = ended.clone();
        cx.subscribe(&view, move |_, event: &SessionChanged, _| {
            if matches!(event, SessionChanged::Available) {
                ended.set(ended.get() + 1);
            }
        })
    });
    let now = chrono::Utc::now().timestamp_millis();
    for (resets_at, limited) in [
        (Some(now + 60 * 60 * 1000), true),
        (None, true),
        (Some(now - 1), false),
    ] {
        view.update(cx, |view, cx| {
            view.settings.usage_limit = Some(vorkspace_core::limit::Limit { resets_at });
            view.arm_limit_reset(cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.settings.usage_limit.is_some(), limited);
            assert_eq!(view.limit_reset.is_some(), limited && resets_at.is_some());
        });
    }
    assert_eq!(ended.get(), 1);

    // A new deadline supersedes the old one, even if the old timer was armed.
    for hours in [1, 2] {
        view.update(cx, |view, cx| {
            view.settings.usage_limit = Some(vorkspace_core::limit::Limit {
                resets_at: Some(now + hours * 60 * 60 * 1000),
            });
            view.arm_limit_reset(cx);
        });
        cx.run_until_parked();
    }
    for (seconds, count) in [(3700, 1), (3600, 2)] {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(seconds));
        cx.run_until_parked();
        assert_eq!(ended.get(), count);
    }
    view.read_with(cx, |view, _| {
        assert!(view.settings.usage_limit.is_none() && view.limit_reset.is_none());
    });
}
