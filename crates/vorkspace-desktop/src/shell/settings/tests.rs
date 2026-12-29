use super::*;
use crate::shell::tests::window;

#[test]
fn settings_replace_native_rail_and_tabs_and_return_to_the_same_session() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(super::super::bind_keys);
    let (window, _, active) = crate::shell::tests::window_with_explorer(cx);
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
        "settings-nav-profile",
        "settings-nav-appearance",
        "settings-nav-keybindings",
        "settings-nav-chat",
        "settings-nav-providers",
        "settings-nav-filesystem",
        "settings-nav-execution",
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
fn filesystem_and_execution_offer_independent_persistent_global_controls() {
    let cx = &mut vorkui::TestAppContext::new();
    let (win, _, _) = window(cx);
    let folder = tempfile::tempdir().unwrap();
    win.update(cx, |shell, w, cx| {
        w.resize(vorkui::size(px(1280.), px(1080.)));
        shell.open_settings(Section::Filesystem, w, cx);
        shell.change_folders(vec![folder.path().into()], None, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let visual = &mut vorkui::VisualTestContext::from_window(win.into(), cx);
    let click = |visual: &mut vorkui::VisualTestContext, id: &'static str| {
        let rect = visual.debug_bounds(id).unwrap_or_else(|| panic!("No {id}"));
        visual.simulate_click(rect.center(), Default::default());
        visual.run_until_parked();
    };
    assert!(visual.debug_bounds("settings-add-folders").is_some());
    // The fixture's own two folders, then the one just added.
    for _ in 0..3 {
        click(visual, "settings-remove-folder-0");
    }
    win.update(visual, |shell, _, cx| {
        assert!(
            locked(&shell.store)
                .unwrap()
                .filesystem_roots()
                .unwrap()
                .is_empty()
        );
        assert!(shell.workspace.projects.is_empty());
        shell.select_settings(Section::Execution, cx);
    })
    .unwrap();
    visual.run_until_parked();
    click(visual, "settings-select-session-limit");
    // The menu initially scrolls to the selected row.
    visual.simulate_keystrokes("up up enter");
    visual.run_until_parked();
    click(visual, "settings-select-bot-session-limit");
    click(visual, "settings-option-bot-session-limit-3");
    win.update(visual, |shell, w, cx| {
        let limits = locked(&shell.store).unwrap().execution_limits().unwrap();
        assert_eq!((limits.global, limits.per_bot), (4, 4));
        shell.close_settings(w, cx);
        shell.open_settings(Section::Execution, w, cx);
        assert_eq!(shell.settings_context(cx).limits, limits);
    })
    .unwrap();
}

#[test]
fn withdrawn_history_stays_readable_without_seeding_splits_or_search() {
    let cx = &mut vorkui::TestAppContext::new();
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let path = root.to_str().unwrap();
    let (win, history, _) = crate::shell::tests::fixture_window(cx, 100, path);
    crate::workspace::FIXTURE_FOLDERS.with_borrow_mut(Vec::clear);
    win.update(cx, |shell, _, cx| {
        shell.change_folders(vec![root.clone()], None, cx);
        for folder in ["/work/another-project", "/work/vorkspace"] {
            shell.change_folders(vec![], Some(folder.into()), cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
    let original_search = win
        .update(cx, |shell, window, cx| {
            shell.open(history, window, cx);
            assert_eq!(shell.focused_folder(cx), path);
            shell.open_project_file_search(None, window, cx);
            let search = shell.pages.search.as_ref().unwrap().view.clone();
            shell.open_settings(Section::Filesystem, window, cx);
            shell.change_folders(vec![], Some(path.into()), cx);
            search
        })
        .unwrap();
    cx.run_until_parked();
    let count = win
        .update(cx, |shell, window, cx| {
            shell.close_settings(window, cx);
            assert!(!original_search.read(cx).is_visible());
            let current = shell.pages.search.as_ref().unwrap();
            assert_ne!(current.view, original_search);
            assert!(shell.search_available(current, "", cx));
            shell.open(history, window, cx);
            assert_eq!(shell.workspace.active, Some(history));
            assert_eq!(shell.session_summary(history, cx).unwrap().cwd, path);
            assert_eq!(shell.focused_folder(cx), "");
            shell.open_project_file_search(Some(path), window, cx);
            assert_eq!(
                shell.pages.settings.as_ref().unwrap().read(cx).section,
                Section::Filesystem
            );
            shell.close_settings(window, cx);
            let count = locked(&shell.store).unwrap().sessions().unwrap().len();
            shell.split_session(SplitDir::Right, cx);
            count
        })
        .unwrap();
    cx.run_until_parked();
    win.update(cx, |shell, _, cx| {
        assert_eq!(
            shell.pages.settings.as_ref().unwrap().read(cx).section,
            Section::Filesystem
        );
        assert_eq!(
            locked(&shell.store).unwrap().sessions().unwrap().len(),
            count
        );
        assert!(shell.workspace.projects.is_empty());
    })
    .unwrap();
}
