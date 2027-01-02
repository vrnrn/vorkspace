use super::*;
use std::sync::Mutex;
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, WindowHandle, point};

#[test]
fn the_assignment_footer_uses_the_session_model_and_only_explicit_effort() {
    let cx = &mut TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, _, _| {
            view.summary.provider = "codex".into();
            view.settings.model = None;
            view.resolved_model = None;
            view.settings.effort = Some("max".into());
            assert_eq!(view.assignment_model_label(), "Codex · Max");
            view.resolved_model = Some("gpt-6.1-sol".into());
            assert_eq!(view.assignment_model_label(), "GPT-6.1-Sol · Max");
            view.settings.effort = None;
            view.settings.model = Some("gpt-6.1".into());
            assert_eq!(view.assignment_model_label(), "GPT-6.1");
        })
        .unwrap();
}

#[test]
fn a_running_assignment_keeps_the_toolbar_where_an_ordinary_chat_has_it() {
    let cx = &mut TestAppContext::new();
    let window = conversation(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(900.), px(640.)));
    window
        .update(visual, |view, _, cx| {
            view.loaded = true;
            view.summary.has_messages = true;
            view.context = Some(vorkspace_core::context::Usage {
                used: 20,
                window: Some(100),
            });
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let add = visual.debug_bounds("composer-add").unwrap();
    window
        .update(visual, |view, _, cx| {
            view.assignment = Some(Assignment {
                owner: "Chief".into(),
                ticket: None,
                state: crate::conversation::AssignmentState::Running,
            });
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("composer-add").unwrap(), add);
    let bar = visual.debug_bounds("composer-toolbar").unwrap();
    let model = visual.debug_bounds("assignment-model").unwrap();
    assert_eq!(model.right(), bar.right() - px(6.));
    assert!(model.left() > bar.center().x);
    window
        .update(visual, |view, window, cx| {
            let (_, items, ..) = view.menu_items(ComposerMenu::Add, &mut Vec::new(), window, cx);
            let actions: Vec<_> = items
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Action(action) => Some(action.id.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(actions, ["upload"]);
        })
        .unwrap();
}

#[test]
fn the_model_picker_includes_effort() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.summary.provider = "codex".into();
            view.settings.model = Some("gpt-6.1-sol".into());
            view.settings.effort = Some("xhigh".into());
            view.catalog = vec![Model {
                alias_target: None,
                id: "gpt-6.1-sol".into(),
                name: "GPT-6.1 Sol".into(),
                efforts: vec!["high".into(), "xhigh".into()],
                default_effort: Some("high".into()),
                fast: false,
                thinking: false,
                default: true,
                tiers: Vec::new(),
                long_context: false,
            }]
            .into();
            cx.set_global(vorkspace_ui::preferences::Preferences::default());
            cx.notify();
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    let effort = visual
        .debug_bounds("composer-model-effort")
        .expect("combined model picker includes effort");
    let model = window
        .update(visual, |view, _, _| view.model_anchor.get().unwrap())
        .unwrap();
    assert!(effort.left() > model.left() && effort.right() < model.right());
}

#[test]
fn composer_labels_use_the_saved_model_effort_and_the_catalog_default() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, _, _| {
            view.summary.provider = "codex".into();
            view.settings.model = Some("gpt-6.1-sol".into());
            view.settings.effort = Some("xhigh".into());
            view.catalog = Default::default();
            assert_eq!(view.model_label(), "GPT-6.1-Sol");
            assert_eq!(view.trigger_effort_label().as_deref(), Some("Extra high"));
            view.catalog = vec![Model {
                alias_target: None,
                id: "gpt-6.1-sol".into(),
                name: "GPT-6.1 Sol".into(),
                efforts: vec!["high".into(), "xhigh".into()],
                default_effort: Some("high".into()),
                fast: false,
                thinking: false,
                default: true,
                tiers: Vec::new(),
                long_context: false,
            }]
            .into();
            assert_eq!(view.model_label(), "GPT-6.1 Sol");
            assert_eq!(view.trigger_effort_label().as_deref(), Some("Extra high"));
            view.settings.model = None;
            view.initial_model = None;
            view.settings.effort = None;
            assert_eq!(view.model_label(), "GPT-6.1 Sol");
            assert_eq!(view.trigger_effort_label().as_deref(), Some("High"));
            view.settings.model = Some("gpt-custom-model".into());
            assert_eq!(view.model_label(), "GPT-custom-model");
            assert!(
                view.model_info().is_none(),
                "unknown saved models must not inherit a different model's controls"
            );
            assert!(view.trigger_effort_label().is_none());
        })
        .unwrap();
}

#[test]
fn response_target_picker_preserves_model_and_effort() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    let picked = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = picked.clone();
    let _subscription = window
        .update(cx, |view, window, cx| {
            let subscription = cx.subscribe(&cx.entity(), move |_, _, event: &Transfer, _| {
                *result.borrow_mut() = Some(event.clone())
            });
            view.summary.provider = "codex".into();
            view.summary.has_messages = true;
            view.transcript.update(cx, |transcript, cx| {
                transcript.patch(
                    0,
                    vec![
                        vorkspace_core::transcript::Row {
                            role: "user".into(),
                            text: "Review the footer".into(),
                            first: true,
                            sent_at: None,
                        },
                        vorkspace_core::transcript::Row {
                            role: "assistant".into(),
                            text: "The footer is ready.".into(),
                            first: true,
                            sent_at: None,
                        },
                    ],
                    cx,
                )
            });
            let model = Model {
                alias_target: None,
                id: "claude-review".into(),
                name: "Review model".into(),
                efforts: vec!["low".into(), "high".into()],
                default_effort: Some("low".into()),
                fast: false,
                thinking: false,
                default: true,
                tiers: Vec::new(),
                long_context: true,
            };
            view.make_response_menu(
                1,
                AnchorSlot::default(),
                Some(vec![(Kind::Claude, Some(Ok(vec![model].into())))]),
                window,
                cx,
            );
            cx.notify();
            subscription
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "right right down enter");
    cx.run_until_parked();
    let result = picked.borrow();
    let result = result
        .as_ref()
        .expect("a target is picked through provider, model and effort");
    assert_eq!(result.target.provider, "claude");
    assert_eq!(result.target.model.as_deref(), Some("claude-review"));
    assert_eq!(result.target.effort.as_deref(), Some("low"));
    assert_eq!(result.target.long_context, Some(true));
    assert_eq!(result.history[0].text, "Review the footer");
    assert_eq!(result.end, 2);
}

#[test]
fn session_load_offers_recovery_without_showing_the_underlying_error() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store.create("codex", "/work/remembered").unwrap();
    let store = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut c = Conversation::new(summary, store, cx);
                // The first frame of a tab whose history is still loading.
                c.history_read = history::ReadState::Reading;
                c
            })
        })
        .unwrap()
    });
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("provider-status").is_none());
    // Once the read fails, only the recovery action is safe to display.
    window
        .update(visual, |c, _, cx| {
            c.history_load_failed("Cannot read /private/db: SQLite error".into(), cx);
            assert_eq!(
                c.provider_status(cx),
                Some("Reopen this chat to load its history.")
            );
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("provider-status").is_some());
}

#[test]
fn picked_access_becomes_the_default_for_new_chats() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let first = store.create("codex", "/work").unwrap();
    let second = store.create("codex", "/work").unwrap();
    let store = Arc::new(Mutex::new(store));
    cx.update(|cx| cx.set_global(vorkspace_ui::preferences::Preferences::default()));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Conversation::new(first, store.clone(), cx))
        })
        .unwrap()
    });
    window
        .update(cx, |c, _, cx| {
            assert_eq!(c.settings.access, AccessMode::Supervised);
            c.menu_choice("access:auto", cx);
        })
        .unwrap();
    cx.update(|cx| {
        assert_eq!(
            cx.global::<vorkspace_ui::preferences::Preferences>()
                .default_access
                .as_deref(),
            Some("auto")
        );
        let next = cx.new_entity(|cx| Conversation::new(second, store, cx));
        assert_eq!(next.read(cx).settings.access, AccessMode::Auto);
    });
}

#[test]
fn effort_choices_survive_provider_switches_and_new_projects() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| cx.set_global(vorkspace_ui::preferences::Preferences::default()));
    let window = conversation(cx);
    window
        .update(cx, |c, _, cx| {
            c.menu_choice("effort:medium", cx);
            c.context = Some(vorkspace_core::context::Usage {
                used: 9860,
                window: Some(20_000),
            });
            c.settings.usage_limit = Some(vorkspace_core::limit::Limit {
                resets_at: Some(chrono::Utc::now().timestamp_millis() + 60_000),
            });
            c.arm_limit_reset(cx);
            assert!(c.limit_reset.is_some());
            c.apply_model_pick(&ModelPicked(Kind::Codex, Some("gpt-6.1-sol".into())), cx)
                .unwrap();
            assert!(c.context.is_none() && c.settings.usage_limit.is_none());
            assert!(c.limit_reset.is_none());
            c.menu_choice("effort:xhigh", cx);
            c.apply_model_pick(
                &ModelPicked(Kind::Claude, Some("claude-opus-5-5".into())),
                cx,
            )
            .unwrap();
            assert_eq!(c.settings.effort.as_deref(), Some("medium"));
            c.apply_model_pick(&ModelPicked(Kind::Codex, Some("gpt-6.1-sol".into())), cx)
                .unwrap();
            assert_eq!(c.settings.effort.as_deref(), Some("xhigh"));
            c.menu_choice("access:auto", cx);
            let encoded =
                serde_json::to_string(cx.global::<vorkspace_ui::preferences::Preferences>())
                    .unwrap();
            let restored: vorkspace_ui::preferences::Preferences =
                serde_json::from_str(&encoded).unwrap();
            assert_eq!(restored.provider_efforts["claude"], "medium");
            assert_eq!(restored.provider_efforts["codex"], "xhigh");
            assert_eq!(restored.default_access.as_deref(), Some("auto"));
            let store = Store::test(Path::new(":memory:")).unwrap();
            let summary = store.create("codex", "/different/project").unwrap();
            let next =
                cx.new_entity(|cx| Conversation::new(summary, Arc::new(Mutex::new(store)), cx));
            assert_eq!(next.read(cx).settings.effort.as_deref(), Some("xhigh"));
            assert_eq!(next.read(cx).settings.access, AccessMode::Auto);
            c.apply_model_pick(&ModelPicked(Kind::Omp, Some("vendor/example".into())), cx)
                .unwrap();
            assert_eq!(c.settings.access, AccessMode::Supervised);
            assert_eq!(
                locked(&c.store)
                    .unwrap()
                    .session(c.summary.id)
                    .unwrap()
                    .unwrap()
                    .provider,
                "omp"
            );
        })
        .unwrap();
}

fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store.create("claude", "/work/vorkspace").unwrap();
    let store = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        input::bind(cx);
        crate::popover::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Conversation::new(summary, store, cx))
        })
        .unwrap()
    });
    window
        .update(cx, |c, w, cx| w.focus(&c.input.focus_handle(cx), cx))
        .unwrap();
    cx.run_until_parked();
    window
}
fn open(window: WindowHandle<Conversation>, kind: ComposerMenu, cx: &mut TestAppContext) {
    window
        .update(cx, |c, w, cx| c.toggle_menu(kind, w, cx))
        .unwrap();
    cx.run_until_parked();
}
fn input_focused(window: WindowHandle<Conversation>, cx: &mut TestAppContext) -> bool {
    window
        .update(cx, |c, w, cx| c.input.focus_handle(cx).is_focused(w))
        .unwrap()
}

#[test]
fn mode_menu_edits_the_inline_prefix_and_removal_preserves_the_draft() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::EntityInputHandler;
    let window = conversation(cx);
    window
        .update(cx, |c, _, cx| {
            c.input
                .update(cx, |i, cx| i.set_text("Review this".into(), cx));
            c.toggle_plan(cx);
            assert_eq!(c.input.read(cx).content, "/plan Review this");
            c.toggle_plan(cx);
            assert_eq!(c.input.read(cx).content, "Review this");
            c.toggle_plan(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |c, w, cx| {
            c.input.update(cx, |i, cx| {
                i.select_range(0..i.content.len(), cx);
                i.replace_text_in_range(None, "New draft", w, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |c, _, cx| {
            assert!(!c.settings.plan);
            assert_eq!(c.input.read(cx).content, "New draft");
            c.enable_plan(cx);
            c.input.update(cx, |i, cx| i.select_range(1..1, cx));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "backspace");
    cx.run_until_parked();
    window
        .update(cx, |c, _, cx| {
            assert!(!c.settings.plan);
            assert_eq!(c.input.read(cx).content, "plan New draft");
        })
        .unwrap();
}

#[test]
fn submitted_plan_clears_for_a_started_turn_and_stays_cleared_after_completion() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkspace_runtime::runtime::{TurnTransition, Update};

    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.loaded = true;
            view.input
                .update(cx, |i, cx| i.set_text("check the composer".into(), cx));
            view.toggle_plan(cx);
            let origin = view.prepare_composer_submission(cx).unwrap();
            view.begin_turn(cx);
            assert!(view.responding());
            assert!(view.settings.plan);
            assert!(!view.input.read(cx).content.is_empty());
            let mut projection = turn_projection::TurnProjection::new(
                view.submission_generation,
                view.summary.provider.clone(),
                view.summary.provider_id.clone(),
                None,
            );
            projection.message_id = Some(origin.clone());
            projection.apply(
                view,
                Update {
                    transition: TurnTransition::MessageAccepted(origin),
                    ..Default::default()
                },
                cx,
            );
            assert!(view.input.read(cx).content.is_empty());
            assert!(!view.settings.plan);
            projection.apply(
                view,
                Update {
                    transition: TurnTransition::settled(TurnOutcome::Completed),
                    status: "Ready".into(),
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            let saved = locked(&view.store)
                .unwrap()
                .agent_preferences(view.summary.id)
                .unwrap()
                .unwrap();
            assert!(!saved.plan);
            assert!(view.input.read(cx).content.is_empty());
        })
        .unwrap();
}

#[test]
fn model_menu_picks_by_keyboard_and_returns_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    open(window, ComposerMenu::Model, cx);
    assert!(
        !input_focused(window, cx),
        "the menu takes focus while open"
    );
    // Open the Model row's flyout, which focuses its search field with
    // Default highlighted, then take the first catalog model.
    cx.simulate_keystrokes(window.into(), "right down enter");
    cx.run_until_parked();
    window
        .update(cx, |c, _, _| {
            assert!(c.menu.is_none());
            assert_eq!(c.selected_model(), Some("sonnet"));
            // The pill drops the catalog's "Claude " prefix.
            assert_eq!(c.model_label(), "Sonnet");
        })
        .unwrap();
    assert!(input_focused(window, cx));

    open(window, ComposerMenu::Model, cx);
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    window
        .update(cx, |c, _, _| {
            assert!(c.menu.is_none());
            assert_eq!(c.selected_model(), Some("sonnet"));
        })
        .unwrap();
    assert!(input_focused(window, cx));
}

#[test]
fn recent_models_open_on_right_click_and_pick_by_keyboard() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |c, _, cx| {
            c.settings.model = Some("opus".into());
            let prefs = vorkspace_ui::preferences::Preferences {
                recent_models: [
                    ("codex", Some("gpt-6.1-sol")),
                    ("claude", Some("opus")),
                    ("claude", None),
                    ("codex", Some("gpt-6-luna")),
                ]
                .into_iter()
                .map(|(provider, model)| vorkspace_ui::preferences::ModelChoice {
                    provider: provider.into(),
                    model: model.map(Into::into),
                })
                .collect(),
                hidden_models: vec![
                    vorkspace_ui::preferences::model_key("codex", "gpt-6.1-sol"),
                    vorkspace_ui::preferences::model_key("claude", "opus"),
                ],
                ..Default::default()
            };
            cx.set_global(prefs);
            cx.notify();
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let pill = window
        .update(visual, |c, _, _| c.model_anchor.get().unwrap())
        .unwrap()
        .center();
    visual.simulate_event(vorkui::MouseDownEvent {
        position: pill,
        button: MouseButton::Right,
        modifiers: Default::default(),
        click_count: 1,
    });
    visual.run_until_parked();
    window
        .update(visual, |c, _, cx| {
            assert!(c.menu_is(ComposerMenu::Recent));
            // Recents with a model, in order; the default is not one.
            let items = c.recent_model_items(cx);
            let labels: Vec<_> = items
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Action(a) => Some((a.label.to_string(), a.checked)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                labels,
                [
                    ("Opus".to_string(), true),
                    ("GPT-6-Luna".to_string(), false),
                ]
            );
        })
        .unwrap();
    // The current model is highlighted; Down then Enter takes the next.
    visual.simulate_keystrokes("down enter");
    visual.run_until_parked();
    window
        .update(visual, |c, _, cx| {
            assert!(c.menu.is_none());
            assert_eq!(c.summary.provider, "codex");
            assert_eq!(c.selected_model(), Some("gpt-6-luna"));
            let recent = &cx
                .global::<vorkspace_ui::preferences::Preferences>()
                .recent_models[0];
            assert_eq!(recent.model.as_deref(), Some("gpt-6-luna"));
            // App: Switch Model toggles the same menu.
        })
        .unwrap();
    window
        .update(visual, |c, w, cx| c.toggle_recent_models(w, cx))
        .unwrap();
    window
        .update(visual, |c, _, _| assert!(c.menu_is(ComposerMenu::Recent)))
        .unwrap();
    window
        .update(visual, |c, w, cx| c.toggle_recent_models(w, cx))
        .unwrap();
    window
        .update(visual, |c, _, _| assert!(c.menu.is_none()))
        .unwrap();
}

#[test]
fn pressing_outside_dismisses_and_the_trigger_toggles() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    open(window, ComposerMenu::Access, cx);
    cx.update_window(window.into(), |_, w, cx| {
        w.dispatch_event(
            vorkui::PlatformInput::MouseDown(vorkui::MouseDownEvent {
                position: point(px(1.), px(1.)),
                button: MouseButton::Left,
                modifiers: Default::default(),
                click_count: 1,
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |c, _, _| assert!(c.menu.is_none()))
        .unwrap();
    open(window, ComposerMenu::Add, cx);
    open(window, ComposerMenu::Add, cx);
    window
        .update(cx, |c, _, _| assert!(c.menu.is_none()))
        .unwrap();
    assert!(input_focused(window, cx));
}

impl Conversation {
    pub(crate) fn sample_commands(&mut self, kind: Kind, cx: &mut Context<Self>) {
        use vorkspace_core::provider::NativeCommand;
        let commands = [
            ("code-review", "Review the working changes for mistakes"),
            (
                "git:review-pr",
                "Review a pull request and summarize the changes",
            ),
            (
                "release-notes",
                "Draft release notes from the latest commits",
            ),
            (
                "test-runner",
                "Run the relevant tests for the current change",
            ),
        ]
        .into_iter()
        .map(|(name, description)| NativeCommand {
            name: name.into(),
            invocation: name.into(),
            source: kind,
            origin: Some("skill".into()),
            description: description.into(),
            aliases: vec![],
            input_hint: None,
            subcommands: vec![],
            skill_path: (kind == Kind::Codex).then(|| format!("skill://project/{name}")),
        })
        .collect();
        self.summary.provider = kind.id().into();
        self.completion.update(cx, |view, cx| {
            view.set_provider(kind.id(), cx);
            view.set_native_commands(commands, cx);
        });
    }
}

#[test]
fn project_review_requires_a_new_turn_and_keeps_an_incompatible_draft() {
    let cx = &mut TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.sample_commands(Kind::Codex, cx);
            view.loaded = true;
            assert!(!view.project_review("/reviewed"));
            assert!(view.project_review(" /review inspect the parser"));
            view.input.update(cx, |input, cx| {
                input.set_text("/review inspect the parser".into(), cx)
            });
            view.attachments.push("/tmp/example".into());
            view.send(cx);
            assert!(
                view.composer_draft
                    .refusal
                    .as_ref()
                    .is_some_and(|s| s.contains("attachments"))
            );
            assert_eq!(view.input.read(cx).content, "/review inspect the parser");
            assert_eq!(view.attachments.len(), 1);
            assert!(!view.turn_in_flight());
            view.attachments.clear();
            assert_eq!(
                view.live_input_available(Kind::Codex, cx),
                Err("Start the review when Codex finishes replying.")
            );
            view.sample_commands(Kind::Claude, cx);
            assert!(!view.project_review("/review"));
        })
        .unwrap();
}

#[test]
fn codex_local_controls_open_from_the_keyboard_without_sending() {
    for (text, target) in [
        ("/model", ComposerMenu::Model),
        ("/permissions", ComposerMenu::Access),
    ] {
        let cx = &mut TestAppContext::new();
        let window = conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.sample_commands(Kind::Codex, cx);
                view.input
                    .update(cx, |input, cx| input.set_text(text.into(), cx));
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        window
            .read_with(cx, |view, cx| {
                assert!(
                    view.menu.as_ref().is_some_and(|open| open.kind == target),
                    "{text}"
                );
                assert!(view.input.read(cx).content.is_empty());
                assert!(!view.turn_in_flight());
            })
            .unwrap();
    }
}
