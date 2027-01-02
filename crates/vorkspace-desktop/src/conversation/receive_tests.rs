use super::*;
use vorkspace_core::{store::Store, transcript::Row};
use vorkui::{TestAppContext, WindowHandle};

use vorkspace_runtime::runtime::{
    ProviderBinding, TranscriptPatch, TurnOutcome, TurnSettlement, TurnTransition, Update,
};

fn synthetic_row(index: usize) -> Row {
    Row {
        role: "assistant".into(),
        text: format!("Synthetic update {index}"),
        first: true,
        sent_at: None,
    }
}

fn update(index: usize, finished: bool) -> Update {
    Update {
        transcript: TranscriptPatch::Tail {
            start: index,
            rows: vec![synthetic_row(index)],
        },
        status: format!("Synthetic status {index}"),
        transition: if finished {
            TurnTransition::settled(TurnOutcome::Completed)
        } else {
            TurnTransition::Progress
        },
        ..Default::default()
    }
}

pub(super) fn loaded_conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    loaded_for_provider(cx, "codex")
}

fn loaded_for_provider(cx: &mut TestAppContext, provider: &str) -> WindowHandle<Conversation> {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store
        .create(provider, "/missing/conversation-fixture")
        .unwrap();
    let window = cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut view =
                    Conversation::new(summary, Arc::new(std::sync::Mutex::new(store)), cx);
                view.loaded = true;
                view
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
}

#[test]
fn only_the_current_completed_claude_reply_can_offer_an_empty_composer_a_draft() {
    use TurnOutcome::{Cancelled, Completed};
    let cx = &mut TestAppContext::new();
    for (provider, outcome, thread, draft, expected) in [
        ("claude", Completed, "current", "", "Run lint"),
        ("claude", Completed, "current", "My draft", "My draft"),
        ("claude", Completed, "other", "", ""),
        ("claude", Cancelled, "current", "", ""),
        ("codex", Completed, "current", "", ""),
    ] {
        let window = loaded_for_provider(cx, provider);
        window
            .update(cx, |view, w, cx| {
                w.focus(&view.input.focus_handle(cx), cx);
                view.begin_turn(cx);
                view.summary.provider_id = Some(thread.into());
                view.input
                    .update(cx, |input, cx| input.set_text(draft.into(), cx));
                let mut projection = turn_projection::TurnProjection::new(
                    view.submission_generation,
                    provider.into(),
                    Some("current".into()),
                    None,
                );
                projection.apply(
                    view,
                    Update {
                        transition: TurnTransition::Settled(TurnSettlement {
                            outcome,
                            refresh_history: false,
                            usage_limit: None,
                            prompt_suggestion: Some("Run lint".into()),
                        }),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.input.read(cx).content, draft);
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "right");
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert_eq!(
                    view.input.read(cx).content,
                    expected,
                    "{provider} {outcome:?} {thread}"
                );
                assert!(!view.turn_in_flight());
            })
            .unwrap();
    }
}

#[test]
fn a_turn_binding_tracks_its_own_updates_and_preserves_an_independent_replacement() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.summary.provider_id = Some("admitted-thread".into());
            let mut projection = turn_projection::TurnProjection::new(
                view.submission_generation,
                view.summary.provider.clone(),
                view.summary.provider_id.clone(),
                None,
            );
            for id in ["first-observed-thread", "second-observed-thread"] {
                projection.apply(
                    view,
                    Update {
                        binding: ProviderBinding::Set(Some(id.into())),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.summary.provider_id.as_deref(), Some(id));
            }
            view.summary.provider_id = Some("independent-thread".into());
            let current_context = vorkspace_core::context::Usage {
                used: 990,
                window: Some(1000),
            };
            view.context = Some(current_context);
            projection.apply(
                view,
                Update {
                    binding: ProviderBinding::Set(Some("second-observed-thread".into())),
                    context: Some(Default::default()),
                    transition: TurnTransition::settled(TurnOutcome::Completed),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(
                view.summary.provider_id.as_deref(),
                Some("independent-thread")
            );
            assert_eq!(view.context, Some(current_context));
        })
        .unwrap();
}

#[test]
fn saved_provider_feedback_updates_the_projection_without_resaving_or_overriding_a_choice() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    let (store, id) = window
        .update(cx, |view, _, cx| {
            use vorkspace_core::agent::ConfigurationPatch;
            use vorkspace_runtime::runtime::ProviderConfiguration;

            view.settings.revision = 7;
            view.summary.provider_id = Some("source-thread".into());
            let id = view.summary.id;
            let patch = ConfigurationPatch {
                model: Some("observed-model".into()),
                effort: None,
                fast: Some(true),
            };
            {
                let saved = locked(&view.store).unwrap();
                saved.provider_id(id, "source-thread").unwrap();
                saved.save_agent_preferences(id, &view.settings).unwrap();
                assert!(
                    saved
                        .record_provider_configuration(
                            &vorkspace_core::store::ProviderSource {
                                provider_id: Some("source-thread".into()),
                                revision: 7,
                                ..vorkspace_core::store::ProviderSource::new(
                                    &view.summary,
                                    &view.settings
                                )
                            },
                            &patch
                        )
                        .unwrap()
                );
            }
            let configuration = ProviderConfiguration {
                revision: 7,
                provider_id: Some("source-thread".into()),
                patch,
            };
            let mut projection = turn_projection::TurnProjection::new(
                view.submission_generation,
                view.summary.provider.clone(),
                view.summary.provider_id.clone(),
                None,
            );
            projection.apply(
                view,
                Update {
                    configuration: Some(configuration.clone()),
                    status: "Ready".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.settings.revision, 7);
            assert_eq!(view.selected_model(), Some("observed-model"));
            assert!(view.settings.fast);

            view.settings.revision = 8;
            view.settings.model = Some("deliberate-model".into());
            view.settings.fast = false;
            locked(&view.store)
                .unwrap()
                .configure_agent(id, &view.summary.provider, &view.settings)
                .unwrap();
            projection.apply(
                view,
                Update {
                    configuration: Some(configuration),
                    status: "Ready".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.selected_model(), Some("deliberate-model"));
            assert!(!view.settings.fast);
            (view.store.clone(), id)
        })
        .unwrap();
    cx.run_until_parked();
    let saved = locked(&store)
        .unwrap()
        .agent_preferences(id)
        .unwrap()
        .unwrap();
    assert_eq!(saved.revision, 8);
    assert_eq!(saved.model.as_deref(), Some("deliberate-model"));
    assert!(!saved.fast);
}

#[test]
fn matching_provider_feedback_retires_the_provisional_model_without_a_model_field() {
    use vorkspace_core::{agent::ConfigurationPatch, store::ProviderSource};
    use vorkspace_runtime::runtime::ProviderConfiguration;

    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.loaded = false;
            view.initial_model = Some("initial-model".into());
            view.seed_new_settings(Settings::default(), cx);
            assert!(view.settings.model.is_none());
            assert_eq!(view.selected_model(), Some("initial-model"));
            assert_eq!(
                view.settings_with_model().model.as_deref(),
                Some("initial-model")
            );

            let patch = ConfigurationPatch {
                fast: Some(true),
                ..Default::default()
            };
            let source = ProviderSource::new(&view.summary, &view.settings);
            assert!(
                locked(&view.store)
                    .unwrap()
                    .record_provider_configuration(&source, &patch)
                    .unwrap()
            );
            let mut projection = turn_projection::TurnProjection::new(
                view.submission_generation,
                source.provider,
                source.provider_id.clone(),
                None,
            );
            projection.apply(
                view,
                Update {
                    configuration: Some(ProviderConfiguration {
                        revision: source.revision,
                        provider_id: source.provider_id,
                        patch,
                    }),
                    ..Default::default()
                },
                cx,
            );
            assert!(view.settings.fast);
            assert!(view.selected_model().is_none());
            assert!(view.settings_with_model().model.is_none());
        })
        .unwrap();
}

#[test]
fn a_stale_resource_stop_cannot_cancel_the_next_turn() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.begin_turn(cx);
            let (sender, _) = std::sync::mpsc::channel();
            let old = vorkspace_core::process::TurnToken::from(&view.turn.connect_for_test(sender));
            view.begin_turn(cx);
            let (sender, _) = std::sync::mpsc::channel();
            let cancel = view.turn.connect_for_test(sender);
            let current = vorkspace_core::process::TurnToken::from(&cancel);
            assert!(!view.stop_running_turn(&old, cx));
            assert!(view.responding());
            assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
            assert!(view.stop_running_turn(&current, cx));
            assert!(view.is_stopping());
            assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        })
        .unwrap();
}

#[test]
fn provider_diagnostics_stay_out_of_notifications_tasks_and_the_composer() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            for (raw, hint) in [
                (
                    "Traceback (most recent call last):\n/private/command",
                    "Reply interrupted",
                ),
                (
                    r#"["Please sign in before sending"]"#,
                    "Sign in to continue.",
                ),
                (
                    "Weekly limit reached",
                    "Choose another model or wait for your limit to reset.",
                ),
            ] {
                view.begin_turn(cx);
                turn_projection::TurnProjection::new(
                    view.submission_generation,
                    "codex".into(),
                    None,
                    None,
                )
                .apply(
                    view,
                    Update {
                        transition: TurnTransition::settled(TurnOutcome::Failed),
                        status: raw.into(),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.status, raw);
                assert_eq!(view.failure_text(), hint);
                assert_eq!(view.completion_notice(cx).unwrap().1, hint);
                assert_eq!(view.external_outcome(cx).1.trim(), hint);
                assert!(view.provider_status(cx).is_none());
                assert!(view.failure_notice(cx).is_none());
            }
        })
        .unwrap();
}

#[test]
fn successful_sign_in_clears_only_the_matching_provider_and_does_not_send() {
    let cx = &mut TestAppContext::new();
    cx.update(crate::accounts::install);
    let window = loaded_conversation(cx);
    let accounts = cx.update(|cx| crate::accounts::get(cx).unwrap());
    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("Keep this".into(), cx));
            view.status = "Please log in".into();
            view.detect_sign_in(cx);
            assert_eq!(view.sign_in, Some(Kind::Codex));
        })
        .unwrap();
    for kind in [Kind::Claude, Kind::Codex] {
        accounts.update(cx, |_, cx| cx.emit(crate::accounts::SignedIn(kind)));
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert_eq!(view.sign_in, (kind == Kind::Claude).then_some(Kind::Codex));
                assert_eq!(view.input.read(cx).content, "Keep this");
                assert!(!view.turn_in_flight());
            })
            .unwrap();
    }
}

#[test]
fn an_outgoing_agent_cannot_ask_for_sign_in_to_its_replacement() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, cx| {
            for (provider, expected) in [("claude", None), ("codex", Some(Kind::Codex))] {
                view.begin_turn(cx);
                let mut projection = turn_projection::TurnProjection::new(
                    view.submission_generation,
                    provider.into(),
                    None,
                    None,
                );
                projection.apply(
                    view,
                    Update {
                        transition: TurnTransition::settled(TurnOutcome::Failed),
                        status: "Not signed in".into(),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.sign_in, expected);
            }
        })
        .unwrap();
}

fn start_receiver(
    window: WindowHandle<Conversation>,
    rx: async_channel::Receiver<vorkspace_runtime::runtime::Update>,
    cx: &mut TestAppContext,
) {
    window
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
        })
        .unwrap();
}

#[test]
fn resolving_one_request_publishes_attention_while_another_remains() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    let entity = window.root(cx).unwrap();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|cx| {
        let seen = seen.clone();
        cx.subscribe(&entity, move |view, event: &SessionChanged, cx| {
            if matches!(event, SessionChanged::Attention) {
                seen.borrow_mut().push(
                    view.read(cx)
                        .pending_notification_inputs(cx)
                        .into_iter()
                        .map(|input| input.request_id)
                        .collect::<Vec<_>>(),
                );
            }
        })
        .detach();
    });
    window
        .update(cx, |view, _, cx| {
            view.begin_turn(cx);
            view.request_approval_for_test("first", "First");
            view.request_approval_for_test("second", "Second");
            let mut projection = turn_projection::TurnProjection::new(
                view.submission_generation,
                view.summary.provider.clone(),
                view.summary.provider_id.clone(),
                None,
            );
            projection.apply(
                view,
                Update {
                    approvals_resolved: vec!["first".into()],
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(&*seen.borrow(), &[vec!["second".to_owned()]]);
}

/// Tick runnable tasks without advancing timers. Once the receiver starts,
/// inspect what a single foreground poll did before any continuation can run.
fn first_poll(window: WindowHandle<Conversation>, cx: &mut TestAppContext) {
    for _ in 0..1000 {
        if window
            .read_with(cx, |view, _| view.status.starts_with("Synthetic status"))
            .unwrap()
        {
            return;
        }
        assert!(cx.executor().tick(), "receiver must be runnable");
    }
    panic!("receiver was never polled");
}

pub(super) fn settle_turn(window: WindowHandle<Conversation>, cx: &mut TestAppContext) {
    let entity = window.root(cx).unwrap();
    // run_until_parked drains runnable work, but does not advance this
    // scheduler's clock. Await the semantic transition, driving its timers.
    let executor = cx.foreground_executor().clone();
    executor.block_test(cx.condition(&entity, |view, _| !view.turn_in_flight()));
    cx.run_until_parked();
}

#[test]
fn transcript_progress_only_notifies_the_visible_transcript_when_controls_stay_the_same() {
    let cx = &mut TestAppContext::new();
    let window = loaded_conversation(cx);
    let mut projection = window
        .update(cx, |view, _, cx| {
            view.begin_turn(cx);
            let (sender, _) = std::sync::mpsc::channel();
            view.turn.connect_for_test(sender);
            view.status = "Streaming…".into();
            cx.notify();
            turn_projection::TurnProjection::new(
                view.submission_generation,
                view.summary.provider.clone(),
                view.summary.provider_id.clone(),
                None,
            )
        })
        .unwrap();
    cx.run_until_parked();

    let conversation = window.root(cx).unwrap();
    let transcript = conversation.read_with(cx, |view, _| view.transcript.clone());
    let conversation_changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let transcript_changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let _observers = cx.update(|cx| {
        let conversation_changes = conversation_changes.clone();
        let transcript_changes = transcript_changes.clone();
        (
            cx.observe(&conversation, move |_, _| {
                conversation_changes.set(conversation_changes.get() + 1);
            }),
            cx.observe(&transcript, move |_, _| {
                transcript_changes.set(transcript_changes.get() + 1);
            }),
        )
    });
    let mut apply = |cx: &mut TestAppContext, index, status: &str| {
        window
            .update(cx, |view, _, cx| {
                let mut progress = update(index, false);
                progress.status = status.into();
                progress.turn_ready = true;
                projection.apply(view, progress, cx);
            })
            .unwrap();
        cx.run_until_parked();
    };

    apply(cx, 0, "Streaming…");
    assert_eq!(
        conversation_changes.get(),
        1,
        "first readiness changes controls"
    );
    assert!(conversation.read_with(cx, |view, _| view.turn.ready()));

    let visible_notices = transcript_changes.get();
    apply(cx, 1, "Streaming…");
    assert_eq!(conversation_changes.get(), 1);
    assert!(transcript_changes.get() > visible_notices);

    transcript.update(cx, |view, cx| view.visible(false, cx));
    cx.run_until_parked();
    let hidden_notices = transcript_changes.get();
    apply(cx, 2, "Streaming…");
    assert_eq!(conversation_changes.get(), 1);
    assert_eq!(transcript_changes.get(), hidden_notices);
    transcript.read_with(cx, |view, _| {
        assert_eq!(
            view.source_rows(),
            [synthetic_row(0), synthetic_row(1), synthetic_row(2)]
        );
    });

    apply(cx, 3, "Waiting for the provider");
    assert_eq!(
        conversation_changes.get(),
        2,
        "status changes still refresh controls"
    );
    assert_eq!(
        conversation.read_with(cx, |view, _| view.status.clone()),
        "Waiting for the provider"
    );
}

#[test]
fn ready_turn_updates_return_to_the_executor_before_draining_the_queue() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    // Match the production channel capacity. recv().await is immediately ready
    // for every entry here; a bounded channel alone is not a scheduling bound.
    let (tx, rx) = async_channel::bounded(8);
    for index in 0..8 {
        tx.try_send(update(index, index == 7)).unwrap();
    }
    start_receiver(window, rx, cx);
    first_poll(window, cx);
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.status, "Synthetic status 0");
            assert_eq!(view.transcript.read(cx).source_rows(), [synthetic_row(0)]);
            assert!(view.responding());
            // Control/user input gets an opportunity between atomic patches.
            view.input
                .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
        })
        .unwrap();
    drop(tx);
    settle_turn(window, cx);
    window
        .update(cx, |view, _, cx| {
            let expected: Vec<_> = (0..8).map(synthetic_row).collect();
            assert_eq!(view.transcript.read(cx).source_rows(), expected);
            assert_eq!(view.status, "Synthetic status 7");
            assert!(!view.turn_in_flight());
            assert_eq!(view.input.read(cx).content.as_str(), "Unsent draft");
        })
        .unwrap();
}

#[test]
fn superseding_a_yielded_receiver_protects_the_successor() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    let (tx, rx) = async_channel::bounded(8);
    let pending = rx.clone();
    for index in 0..8 {
        tx.try_send(update(index, index == 7)).unwrap();
    }
    start_receiver(window, rx, cx);
    first_poll(window, cx);
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.status, "Synthetic status 0");
            view.begin_turn(cx);
            view.status = "Successor".into();
        })
        .unwrap();
    drop(tx);
    // The successor deliberately remains busy, so drain the known old burst
    // by advancing each continuation rather than waiting for idle state.
    for _ in 0..8 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(1));
        cx.run_until_parked();
    }
    assert!(pending.is_empty());
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.status, "Successor");
            assert!(view.responding());
            assert_eq!(view.transcript.read(cx).source_rows(), [synthetic_row(0)]);
        })
        .unwrap();
}

#[test]
fn stop_between_updates_skips_streaming_but_accepts_the_final_replay() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = loaded_conversation(cx);
    window
        .update(cx, |view, _, _| {
            view.summary.provider_id = Some("old-provider-session".into());
            view.context = Some(vorkspace_core::context::Usage {
                used: 95_000,
                window: Some(100_000),
            });
        })
        .unwrap();
    let (tx, rx) = async_channel::bounded(8);
    tx.try_send(update(0, false)).unwrap();
    let mut skipped = update(1, false);
    skipped.binding = ProviderBinding::Set(None);
    skipped.context = Some(Default::default());
    skipped.approvals.push(Approval {
        id: "late-approval".into(),
        title: "Synthetic approval".into(),
        detail: String::new(),
        can_remember: false,
    });
    tx.try_send(skipped).unwrap();
    // The worker replays the whole accepted turn on cancellation, rather than
    // depending on intermediate patches which the stopping UI must ignore.
    let mut final_update = update(0, true);
    let TranscriptPatch::Tail { rows, .. } = &mut final_update.transcript else {
        unreachable!();
    };
    rows.push(synthetic_row(1));
    final_update.status = "Ready".into();
    final_update.binding = ProviderBinding::Set(None);
    final_update.context = Some(Default::default());
    tx.try_send(final_update).unwrap();
    start_receiver(window, rx, cx);
    first_poll(window, cx);
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.status, "Synthetic status 0");
            view.stop(cx);
            assert!(view.is_stopping() && !view.responding());
        })
        .unwrap();
    drop(tx);
    settle_turn(window, cx);
    window
        .update(cx, |view, _, cx| {
            let expected: Vec<_> = (0..2).map(synthetic_row).collect();
            assert_eq!(view.transcript.read(cx).source_rows(), expected);
            assert_eq!(view.status, "Ready");
            assert!(!view.turn_in_flight());
            assert!(view.approvals.is_empty());
            assert_eq!(view.summary.provider_id, None);
            assert_eq!(view.context, Some(Default::default()));
        })
        .unwrap();
}

// Drive the real guarded receiver from the sidebar integration tests.
impl Conversation {
    pub(crate) fn sidebar_test_receiver(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Sender<vorkspace_runtime::runtime::Update> {
        self.begin_turn(cx);
        let (tx, rx) = async_channel::bounded(8);
        self.receive_turn_updates(
            rx,
            turn_projection::TurnProjection::new(
                self.submission_generation,
                self.summary.provider.clone(),
                self.summary.provider_id.clone(),
                None,
            ),
            cx,
        );
        cx.emit(SessionChanged::Loaded);
        tx
    }
}

pub(crate) fn sidebar_tool_update() -> vorkspace_runtime::runtime::Update {
    let mut update = update(0, false);
    update.transcript = TranscriptPatch::Unchanged;
    update
}
