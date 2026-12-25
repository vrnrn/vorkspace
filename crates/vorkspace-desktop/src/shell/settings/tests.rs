use super::*;
use crate::shell::tests::window;

#[test]
fn settings_replace_native_rail_and_tabs_and_return_to_the_same_session() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(super::super::bind_keys);
    let (window, _, active) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            w.resize(vorkui::size(px(1280.), px(1080.)));
            shell.focus_active(w, cx);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_keystrokes("cmd-,");
    visual.run_until_parked();
    let navigation = visual.debug_bounds("settings-nav").unwrap();
    let content = visual.debug_bounds("settings-view").unwrap();
    let header = visual.debug_bounds("settings-header").unwrap();
    let page = visual.debug_bounds("settings-page-header").unwrap();
    assert!(
        header.bottom() <= px(40.),
        "breadcrumb and search live in the title bar"
    );
    assert!(
        navigation.right() <= content.left(),
        "settings navigation stays beside the page: navigation={navigation:?}, content={content:?}"
    );
    assert!(
        (page.left()
            - content.left()
            - (content.size.width - px(1024.)).max(px(0.)) / 2.
            - px(32.))
        .abs()
            < px(1.),
        "the centered page keeps its 32px padding: page={page:?}, content={content:?}"
    );
    assert!(visual.debug_bounds("settings-toggle-sounds").is_some());
    assert!(visual.debug_bounds("sidebar-content").is_none());
    let selectors = [
        "settings-nav-general",
        "settings-nav-appearance",
        "settings-nav-keybindings",
        "settings-nav-chat",
        "settings-nav-providers",
        "settings-nav-bots",
    ];
    assert_eq!(selectors.len(), Section::ALL.len());
    for (section, selector) in Section::ALL.into_iter().zip(selectors) {
        let bounds = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(
                    shell.pages.settings.as_ref().unwrap().read(cx).section,
                    section
                )
            })
            .unwrap();
        assert!(
            visual.debug_bounds("settings-page-header").is_some(),
            "page {} renders",
            section.label()
        );
    }
    let back = visual.debug_bounds("settings-nav-back").unwrap();
    visual.simulate_click(back.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.pages.settings.is_none());
            assert_eq!(shell.workspace.active, Some(active));
            assert_eq!(shell.workspace.tabs.len(), 2);
        })
        .unwrap();
    assert!(visual.debug_bounds("sidebar-content").is_some());
}
#[test]
fn glass_setting_persists_without_changing_the_dark_palette() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open_settings(Section::Appearance, w, cx)
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-toggle-inset-layout")
            .is_none()
    );
    assert!(visual.debug_bounds("settings-theme-light").is_none());
    let glass = visual
        .debug_bounds("settings-toggle-main-pane-glass")
        .unwrap();
    visual.simulate_click(glass.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.workspace.preferences.body_glass);
            let saved = shell.latest_window_layout(cx);
            let restored: Workspace = serde_json::from_str(&saved).unwrap();
            assert!(!restored.preferences.body_glass);
            assert!(content(1.).l > 0.8);
        })
        .unwrap();
}

#[test]
fn picker_edits_survive_a_layout_save_and_merge_with_settings_in_the_same_update() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            let before = shell.workspace.preferences.clone();
            let mut after = before.clone();
            after.file_word_wrap = !before.file_word_wrap;

            crate::pickers::remember_model(Kind::Codex, Some("first-pick".into()), cx);
            shell.workspace.sidebar_visible = !shell.workspace.sidebar_visible;
            shell.publish_layout(cx);
            assert_eq!(
                cx.global::<Preferences>().recent_models[0].model.as_deref(),
                Some("first-pick")
            );

            crate::pickers::remember_model(Kind::Claude, Some("second-pick".into()), cx);
            shell.edit_preferences(Some(window), cx, |prefs| prefs.apply_edits(&before, &after));
            let prefs = &shell.workspace.preferences;
            assert_eq!(prefs.file_word_wrap, after.file_word_wrap);
            assert_eq!(prefs.recent_models[0].model.as_deref(), Some("second-pick"));
            assert_eq!(prefs.recent_models[1].model.as_deref(), Some("first-pick"));
            assert_eq!(cx.global::<Preferences>(), prefs);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let saved: Workspace =
                serde_json::from_str(&locked(&shell.store).unwrap().ui_state().unwrap().unwrap())
                    .unwrap();
            assert_eq!(saved.preferences, shell.workspace.preferences);
            assert_eq!(cx.global::<Preferences>(), &saved.preferences);
        })
        .unwrap();
}

#[test]
fn changing_or_clearing_wallpaper_releases_retained_background_views() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, hidden, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            for path in [Some("replacement.png".into()), None] {
                shell.workspace.preferences.chat_background = Some("old.png".into());
                shell.backgrounds.insert(
                    hidden,
                    cx.new_entity(|_| crate::chat_background::ChatBackground::default()),
                );
                shell.edit_preferences(Some(window), cx, |prefs| prefs.chat_background = path);
                assert!(shell.backgrounds.is_empty());
            }
        })
        .unwrap();
}
