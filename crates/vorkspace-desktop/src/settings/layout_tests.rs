use super::*;
use vorkui::{
    Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions, point,
    size,
};

fn catalog_model(id: &str, name: &str) -> vorkspace_core::catalog::Model {
    vorkspace_core::catalog::Model {
        id: id.into(),
        name: name.into(),
        alias_target: None,
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("low".into()),
        fast: false,
        thinking: false,
        default: false,
        tiers: Vec::new(),
        long_context: false,
    }
}

fn window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(800.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new_entity(|cx| {
                    let mut view = SettingsView::new(
                        section,
                        Preferences::default(),
                        SettingsContext::default(),
                        cx,
                    );
                    view.discovery_task = None;
                    view.discovery_loading = false;
                    view
                })
            },
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
}

#[test]
fn discovery_is_scoped_to_the_visible_settings_page() {
    let cx = &mut vorkui::TestAppContext::new();
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().display().to_string();
    let view = cx.new_entity(|cx| {
        SettingsView::new(
            Section::General,
            Preferences::default(),
            SettingsContext {
                cwd: cwd.clone(),
                ..Default::default()
            },
            cx,
        )
    });
    view.update(cx, |view, cx| {
        assert!(view.discovery_task.is_none());
        assert!(!view.discovery_loading);
        view.select_section(Section::Providers, cx);
        assert_eq!(view.discovery_scope, Some(cwd.clone()));
        assert!(view.discovery_loading);
        view.select_section(Section::General, cx);
        assert!(view.discovery_task.is_none());
        assert!(view.discovery_scope.is_none());
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(!view.discovery_loading);
        assert!(view.discovery.binaries.is_empty());
    });
}

#[test]
fn bot_avatar_is_beside_name_and_show_bots_switch_stays_visible() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = window(Section::Bots, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.bots = vec![BotSetting {
                id: "layout-bot".into(),
                name: "Big Boss".into(),
                look: crate::avatar::BotLookConfig::from_bot(&vorkspace_core::bot::Bot {
                    color: 0xee99bb,
                    ..Default::default()
                }),
                projects: vec!["vorkspace".into(), "bot-web".into()],
            }];
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let avatar = visual.debug_bounds("settings-bot-mascot").unwrap();
    let reset = visual.debug_bounds("settings-bot-reset").unwrap();
    let switch = visual.debug_bounds("settings-toggle-bots-enabled").unwrap();
    assert_eq!(avatar.size, size(px(16.), px(16.)));
    assert_eq!(switch.size, size(px(36.), px(20.)));
    let name = visual.debug_bounds("settings-bot-name").unwrap();
    assert!(avatar.right() < name.left());
    assert!(avatar.left() < px(200.));
    assert!(reset.right() <= px(1200.));
    assert!(
        visual
            .debug_bounds("settings-toggle-bot-sidebar-folders")
            .is_none()
    );
    visual.simulate_click(reset.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-management-dialog").is_some());
    window
        .update(visual, |view, window, cx| {
            view.close_management(window, cx);
            cx.notify();
        })
        .unwrap();
    visual.simulate_resize(size(px(700.), px(800.)));
    visual.run_until_parked();
    let switch = visual.debug_bounds("settings-toggle-bots-enabled").unwrap();
    assert_eq!(switch.size, size(px(36.), px(20.)));
}

#[test]
fn models_menu_hides_and_restores_individual_models() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkspace_core::provider::Kind;
    cx.update(input::bind);
    let window = window(Section::Providers, cx);
    window
        .update(cx, |view, _, cx| {
            view.discovery.binaries = vec![(Kind::Claude, Some("/bin/claude".into()))];
            let generation = vorkspace_core::catalog::generation(Kind::Claude);
            view.discovered_catalogs.insert(
                (Kind::Claude, generation),
                vec![catalog_model("a", "Alpha"), catalog_model("b", "Beta")].into(),
            );
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let at = visual.debug_bounds("models-claude").unwrap().center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
    let row = |visual: &mut VisualTestContext, ix: usize| {
        let selector = ["model-visible-claude-0", "model-visible-claude-1"][ix];
        visual.debug_bounds(selector).unwrap().center()
    };
    let at = row(visual, 1);
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.prefs.hidden_models, ["claude:b"]);
            assert!(view.prefs.model_hidden("claude", "b"));
            assert!(!view.prefs.model_hidden("claude", "a"));
            assert!(!view.prefs.model_hidden("codex", "b"));
        })
        .unwrap();
    // A hidden model stays in the list so it can be restored.
    let at = row(visual, 1);
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert!(view.prefs.hidden_models.is_empty())
        })
        .unwrap();
    visual.simulate_keystrokes("down down enter");
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.prefs.hidden_models, ["claude:b"]);
            assert_eq!(view.model_active.as_deref(), Some("b"));
        })
        .unwrap();
}

#[test]
fn models_menu_scrolls_to_lower_rows() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkspace_core::provider::Kind;
    let window = window(Section::Providers, cx);
    window
        .update(cx, |view, _, cx| {
            view.discovery.binaries = vec![(Kind::Claude, Some("/bin/claude".into()))];
            let generation = vorkspace_core::catalog::generation(Kind::Claude);
            view.discovered_catalogs.insert(
                (Kind::Claude, generation),
                (0..30)
                    .map(|n| catalog_model(&format!("model-{n}"), &format!("Model {n}")))
                    .collect(),
            );
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let at = visual.debug_bounds("models-claude").unwrap().center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
    let scroll = visual.debug_bounds("models-scroll-claude").unwrap();
    assert!(scroll.size.height <= px(320.));
    visual.simulate_event(vorkui::ScrollWheelEvent {
        position: scroll.center(),
        delta: vorkui::ScrollDelta::Pixels(point(px(0.), px(-1200.))),
        modifiers: Default::default(),
    });
    visual.run_until_parked();
    let last = visual.debug_bounds("model-visible-claude-29").unwrap();
    assert!(last.center().y >= scroll.top() && last.center().y < scroll.bottom());
    visual.simulate_click(last.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert!(view.prefs.model_hidden("claude", "model-29"))
        })
        .unwrap();
}

#[test]
fn providers_without_an_open_conversation_list_their_loaded_models() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkspace_core::provider::Kind;
    let window = window(Section::Providers, cx);
    window
        .update(cx, |view, _, cx| {
            view.discovery.binaries = vec![(Kind::Codex, Some("/bin/codex".into()))];
            view.discovered_catalogs.insert(
                (
                    Kind::Codex,
                    vorkspace_core::catalog::generation(Kind::Codex),
                ),
                vec![catalog_model("a", "Alpha")].into(),
            );
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("models-codex").is_some());
    assert!(visual.debug_bounds("settings-select-codex").is_some());
    // Provider defaults are global; there is no project scope selector.
    assert!(
        visual
            .debug_bounds("settings-select-provider-scope")
            .is_none()
    );
}

/// Native screenshots use disposable data without starting inference.
#[test]
#[ignore = "Requires Metal and VORKSPACE_SETTINGS_CAPTURE_DIR"]
fn native_settings_captures() {
    use vorkspace_core::provider::Kind;
    struct Fixture {
        view: Entity<SettingsView>,
        nav: bool,
        monitor: Entity<crate::resource_pressure::ResourceMonitor>,
        _observe: Subscription,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .bg(vorkspace_ui::theme::shell_fill())
                .when(self.nav, |d| {
                    d.child(div().w(px(180.)).h_full().flex_shrink_0().child(nav(
                        self.view.read(cx).section,
                        |_, _, _| {},
                        |_, _| {},
                        self.monitor.clone(),
                    )))
                })
                .child(div().min_w_0().flex_1().h_full().child(self.view.clone()))
        }
    }
    let output =
        std::path::PathBuf::from(std::env::var_os("VORKSPACE_SETTINGS_CAPTURE_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    for (viewport, width, show_nav) in [("wide", 1200., true), ("narrow", 480., false)] {
        for section in Section::ALL {
            let prefs = Preferences {
                notifications: false,
                ..Default::default()
            };
            vorkspace_ui::theme::configure(&prefs);
            let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
            vorkspace_ui::clock::use_test_clock(&cx);
            let window = cx
                .open_window(size(px(width), px(1000.)), |_, cx| {
                    let view = cx.new_entity(|cx| {
                        let mut view =
                            SettingsView::new(section, prefs, SettingsContext::default(), cx);
                        view.discovery_task = None;
                        view.discovery_loading = false;
                        view.discovery.binaries = vec![(Kind::Codex, Some("/bin/codex".into()))];
                        view.discovered_catalogs.insert(
                            (
                                Kind::Codex,
                                vorkspace_core::catalog::generation(Kind::Codex),
                            ),
                            vec![catalog_model("gpt-6.1-terra", "GPT-6.1 Terra")].into(),
                        );
                        view
                    });
                    cx.new_entity(|cx| Fixture {
                        _observe: cx.observe(&view, |_, _, cx| cx.notify()),
                        view,
                        nav: show_nav,
                        monitor: cx.new_entity(crate::resource_pressure::ResourceMonitor::new),
                    })
                })
                .unwrap();
            cx.run_until_parked();
            vorkspace_ui::clock::settle_headless_animations(window, &mut cx);
            cx.capture_screenshot(window.into())
                .unwrap()
                .save(output.join(format!("{}-dark-{viewport}.png", section.id())))
                .unwrap();
        }
    }
}
