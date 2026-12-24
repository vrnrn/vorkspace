use super::*;
use crate::shell::tests::window;

#[test]
fn settings_only_project_archived_sessions_on_the_archive_page() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, saved) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            let project = shell.session_summary(saved, cx).unwrap().cwd.clone();
            shell.workspace.project = project.clone();
            shell.directory.edit(saved, |row| {
                row.summary.archived = true;
            });
            let general = shell.settings_context(Section::General, cx);
            assert!(general.archived.is_empty());
            let archive = shell.settings_context(Section::Archive, cx);
            assert_eq!(
                archive
                    .archived
                    .iter()
                    .map(|session| session.id)
                    .collect::<Vec<_>>(),
                [saved]
            );
        })
        .unwrap();
}

#[test]
fn project_archive_leaves_the_selected_project_and_refuses_running_work() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            // Running work in a project refuses its archive.
            shell.sessions[&a].update(cx, |view, _| view.set_running_for_test(true));
            let busy_project = shell.session_metadata(a, cx).summary.cwd.clone();
            shell.archive_project(&busy_project, w, cx);
            assert!(
                shell
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("running conversations"))
            );
            assert_ne!(
                shell.workspace.project_archive.get(&busy_project),
                Some(&true)
            );
            shell.sessions[&a].update(cx, |view, _| view.set_running_for_test(false));
            // The selected project can be archived: another one is selected.
            shell.workspace.add_project("/work/archive");
            shell.workspace.project = "/work/archive".into();
            shell.archive_project("/work/archive", w, cx);
            assert_eq!(
                shell.workspace.project_archive.get("/work/archive"),
                Some(&true)
            );
            assert!(!shell.workspace.projects.contains(&"/work/archive".into()));
            assert_ne!(shell.workspace.project, "/work/archive");
        })
        .unwrap();
    window
        .update(cx, |shell, w, cx| {
            shell.open_settings(Section::Archive, w, cx)
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let restore = visual
        .debug_bounds("restore-project-/work/archive")
        .expect("restore control");
    visual.simulate_click(restore.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.project_archive.get("/work/archive"), None);
            assert!(shell.workspace.projects.contains(&"/work/archive".into()));
            let saved = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert!(saved["project_archive"].get("/work/archive").is_none());
        })
        .unwrap();
}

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
        "settings-nav-skills",
        "settings-nav-bots",
        "settings-nav-archive",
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
            shell.persist(cx);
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

#[test]
fn shortcut_recording_rebinds_native_settings_and_reset_restores_it() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(crate::input::bind);
    cx.update(super::super::bind_keys);
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open_settings(Section::Keybindings, w, cx)
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let recorder = visual.debug_bounds("shortcut-App: Settings").unwrap();
    visual.simulate_click(recorder.center(), Default::default());
    visual.simulate_keystrokes("cmd-k");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(
                !shell
                    .workspace
                    .preferences
                    .keybindings
                    .contains_key("App: Settings"),
                "a default shortcut cannot be claimed twice"
            )
        })
        .unwrap();
    visual.simulate_keystrokes("cmd-alt-y");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(
                shell.workspace.preferences.keybindings["App: Settings"]
                    .as_ref()
                    .unwrap()
                    .ends_with('y')
            )
        })
        .unwrap();
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.pages.settings.is_none())
        })
        .unwrap();
    visual.simulate_keystrokes("cmd-,");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.pages.settings.is_none(), "old chord is removed")
        })
        .unwrap();
    visual.simulate_keystrokes("cmd-alt-y");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(
                shell.pages.settings.is_some(),
                "the newly recorded chord dispatches the native action"
            )
        })
        .unwrap();
    window
        .update(visual, |shell, _, cx| {
            shell.select_settings(Section::Keybindings, cx)
        })
        .unwrap();
    visual.run_until_parked();
    let reset = visual.debug_bounds("reset-shortcut-App: Settings").unwrap();
    visual.simulate_click(reset.center(), Default::default());
    visual.run_until_parked();
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.simulate_keystrokes("cmd-,");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(
                shell.pages.settings.is_some(),
                "reset restores the native default shortcut"
            )
        })
        .unwrap();
}
