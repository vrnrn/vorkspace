use super::*;
use std::sync::Mutex;
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, WindowHandle};

fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store.create("claude", "/work/response-picker").unwrap();
    let window = cx.update(|cx| {
        input::bind(cx);
        crate::popover::bind(cx);
        vorkspace_ui::clock::use_test_clock(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Conversation::new(summary, Arc::new(Mutex::new(store)), cx))
        })
        .unwrap()
    });
    window
        .update(cx, |view, window, cx| {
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
                );
            });
            window.focus(&view.input.focus_handle(cx), cx)
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        alias_target: None,
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("high".into()),
        fast: false,
        thinking: false,
        default: false,
        tiers: Vec::new(),
        long_context: false,
    }
}

#[test]
fn response_picker_loads_only_the_opened_provider_and_keeps_the_flyout() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, window, cx| {
            view.response_request = Some((1, Instant::now()));
            view.make_response_menu(
                1,
                AnchorSlot::default(),
                Some(vec![(Kind::Codex, None), (Kind::Claude, None)]),
                window,
                cx,
            );
            assert!(view.response_menu.as_ref().unwrap().requested.is_empty());
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "right");
    cx.run_until_parked();
    window
        .update(cx, |view, window, cx| {
            let menu = view.response_menu.as_ref().unwrap();
            assert_eq!(menu.requested, HashSet::from([Kind::Codex]));
            let root = menu.menu.entity_id();
            let models = menu.models[&Kind::Codex].clone();
            assert!(models.focus_handle(cx).is_focused(window));
            view.finish_response_models(
                view.response_request,
                Kind::Codex,
                &models,
                Ok(vec![model("review", "Review model")].into()),
                cx,
            );
            assert_eq!(view.response_menu.as_ref().unwrap().menu.entity_id(), root);
            assert!(models.focus_handle(cx).is_focused(window));
        })
        .unwrap();
    cx.run_until_parked();
    // The now-loaded model can open its effort submenu without reopening
    // the provider picker or waiting for either other catalog.
    cx.simulate_keystrokes(window.into(), "right down enter");
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| assert!(view.response_menu.is_none()))
        .unwrap();
}

#[test]
fn response_picker_ignores_old_completions_and_insets_model_rows() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    let stale = Some((1, Instant::now()));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1));
    window
        .update(cx, |view, window, cx| {
            let request = Some((1, Instant::now()));
            view.response_request = request;
            let anchor = AnchorSlot::default();
            anchor.set(Some(vorkui::Bounds::new(
                vorkui::point(px(100.), px(300.)),
                vorkui::size(px(20.), px(20.)),
            )));
            view.make_response_menu(
                1,
                anchor,
                Some(vec![(
                    Kind::Codex,
                    Some(Ok(vec![model("review", "Review model")].into())),
                )]),
                window,
                cx,
            );
            let models = view.response_menu.as_ref().unwrap().models[&Kind::Codex].clone();
            view.finish_response_models(
                stale,
                Kind::Codex,
                &models,
                Err("Stale failure".into()),
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "right");
    cx.run_until_parked();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    let target = serde_json::to_string(&Target {
        provider: "codex".into(),
        model: Some("review".into()),
        effort: None,
        long_context: None,
    })
    .unwrap();
    let row = visual
        .debug_bounds(&format!("menu-action-{target}"))
        .expect("the stale failure did not replace the model");
    let surface = window
        .update(visual, |view, _, cx| {
            let models = &view.response_menu.as_ref().unwrap().models[&Kind::Codex];
            models.read(cx).surface_region().get().unwrap()
        })
        .unwrap();
    assert_eq!(row.left() - surface.left(), px(5.));
    assert_eq!(surface.right() - row.right(), px(5.));
    assert_eq!(row.top() - surface.top(), px(5.));
    assert_eq!(surface.bottom() - row.bottom(), px(5.));
}

#[test]
fn response_transfer_menus_hide_models_for_their_provider() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            cx.set_global(vorkspace_ui::preferences::Preferences {
                hidden_models: vec![vorkspace_ui::preferences::model_key("claude", "hidden")],
                ..Default::default()
            });
            for provider in [Kind::Claude, Kind::Codex] {
                let options = view.response_model_items(
                    provider,
                    Ok(vec![model("hidden", "Hidden"), model("visible", "Visible")].into()),
                    cx,
                );
                let ids: Vec<_> = options
                    .iter()
                    .filter_map(|option| match option {
                        MenuItem::Action(action) => Some(
                            serde_json::from_str::<Target>(&action.id)
                                .unwrap()
                                .model
                                .unwrap(),
                        ),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    ids,
                    if provider == Kind::Claude {
                        vec!["visible"]
                    } else {
                        vec!["hidden", "visible"]
                    }
                );
            }
        })
        .unwrap();
}
