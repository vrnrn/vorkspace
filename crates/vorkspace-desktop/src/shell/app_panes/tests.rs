use super::*;
use crate::shell::tests::window;

#[test]
fn reopening_a_mixed_app_layout_restores_scope_and_cli_rejects_foreign_siblings() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, other, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bind_test_bot(other, cx);
            shell.open(other, w, cx);
            shell.open_app_search(w, cx);
            let search = shell.workspace.active.unwrap();
            shell.open(session, w, cx);
            let project = shell.workspace.project.clone();
            shell.workspace.place(search, session, Edge::Right);
            shell.select_project("/work/another-project".into(), w, cx);
            let before = shell.workspace.active;
            let result = shell.app_workspace_action(
                other,
                "/work/another-project",
                "workspace.open",
                &serde_json::json!({"kind":"search"}),
                w,
                cx,
            );
            assert!(result.is_err());
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.workspace.active, before);
            shell.open_app_search(w, cx);
            assert_eq!(shell.workspace.active, Some(search));
            assert_eq!(shell.workspace.project, project);
            assert_eq!(shell.app_layout_scope(search, cx), Some(project.as_str()));
            assert!(shell.visible_tabs(cx).contains(&session));
            assert_eq!(
                shell.workspace.layout(session).leaf_ids(),
                [session, search]
            );
        })
        .unwrap();
}

#[test]
#[ignore = "Requires Metal and VORKSPACE_PAGES_SCREEN_DIR"]
fn native_mixed_workspace_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_PAGES_SCREEN_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    for (label, width) in [("wide", 1440.), ("compact", 1080.)] {
        let store = Arc::new(Mutex::new(
            vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap(),
        ));
        let session = locked(&store)
            .unwrap()
            .create("codex", "/work/release-platform")
            .unwrap();
        let session_id = session.id;
        let mut state = Workspace::default();
        state.add_project("/work/release-platform");
        state.project = "/work/release-platform".into();
        state.sidebar_visible = false;
        state.open(session_id);
        let saved = serde_json::to_string(&state).unwrap();
        let window = cx
            .open_window(vorkui::size(px(width), px(900.)), |_, cx| {
                cx.new_entity(|cx| {
                    Shell::new(
                        store,
                        vec![session],
                        "/work/release-platform".into(),
                        Some(saved),
                        cx,
                    )
                })
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |shell, w, cx| {
                shell.open_app_search(w, cx);
                let a = shell.workspace.active.unwrap();
                shell.workspace.place(a, session_id, Edge::Right);
                shell.open(a, w, cx);
                shell.workspace.sidebar_visible = false;
                shell.sidebar.fraction = 0.;
                shell.invalidate_chrome(cx);
            })
            .unwrap();
        cx.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, &mut cx);
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("workspace-mixed-{label}.png")))
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}

#[test]
fn mixed_panes_use_existing_width_and_vertical_limits() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, session) = window(cx);
    window
        .update(cx, |shell, _, _| {
            shell.window.viewport_width = 2000.;
            shell.workspace.sidebar_visible = false;
            let mut leaves = vec![session];
            for id in [1, 2, 3] {
                leaves.push(
                    shell
                        .workspace
                        .app_pane(AppPane::Bot(format!("test-{id}")))
                        .unwrap(),
                );
            }
            let one = vorkspace_model::pane_layout::leaf(session);
            let two = one.split_pane(session, SplitDir::Down, leaves[1]);
            let three = two.split_pane(leaves[1], SplitDir::Down, leaves[2]);
            let four = three.split_pane(leaves[2], SplitDir::Down, leaves[3]);
            assert!(shell.pane_layout_allowed(&one, &two));
            assert!(shell.pane_layout_allowed(&two, &three));
            assert!(!shell.pane_layout_allowed(&three, &four));
            assert!(
                shell.pane_layout_allowed(&four, &three),
                "an old oversized layout can improve"
            );
            shell.window.viewport_width = 700.;
            assert!(!shell.split_allowed(&one, session, SplitDir::Right, leaves[1]));
        })
        .unwrap();
}

#[test]
fn switching_focus_keeps_bot_and_file_siblings_alive() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |m, cx| {
                m.create_named(vec!["/work/vorkspace".into()], w, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("report.txt");
    std::fs::write(&path, "Report contents").unwrap();
    let (bot_pane, file_pane, viewer, chat) = window
        .update(cx, |shell, w, cx| {
            let bot_pane = shell.workspace.active.unwrap();
            let bot = shell.workspace_bot_context().unwrap();
            let chat = shell
                .bot_manager()
                .update(cx, |m, cx| m.chat_for_action(&bot, cx))
                .unwrap();
            chat.update(cx, |chat, cx| {
                chat.input.update(cx, |input, cx| {
                    input.set_text("Unsent Bot draft".into(), cx)
                })
            });
            let project = shell.workspace.project.clone();
            let pane = shell
                .open_file_tab(
                    crate::file_tools::file_pane::FileTab {
                        cwd: project,
                        path: path.to_string_lossy().into(),
                    },
                    true,
                    w,
                    cx,
                )
                .unwrap();
            let file_pane = shell.workspace.active.unwrap();
            let viewer = pane.read(cx).active_editor().unwrap();
            shell.workspace.place(bot_pane, session, Edge::Right);
            if shell.workspace.tab_of(file_pane) != shell.workspace.tab_of(bot_pane) {
                shell.workspace.place(file_pane, bot_pane, Edge::Bottom);
            }
            shell.open(session, w, cx);
            (bot_pane, file_pane, viewer, chat)
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert!(
                !shell.bot_active(),
                "the focused session owns keyboard actions"
            );
            assert!(
                shell.workspace_bot_context().is_some(),
                "the Bot's browse panel stays available"
            );
            assert_eq!(viewer.read(cx).input.read(cx).content, "Report contents");
            assert_eq!(chat.read(cx).input.read(cx).content, "Unsent Bot draft");
            shell.open(file_pane, w, cx);
            assert_eq!(
                shell.workspace.tab_of(file_pane),
                shell.workspace.tab_of(bot_pane)
            );
            assert!(shell.workspace_bot_context().is_some());
            shell.close_pane(file_pane, w, cx);
            assert!(shell.workspace.tab_of(bot_pane).is_some());
            assert_eq!(chat.read(cx).input.read(cx).content, "Unsent Bot draft");
            shell.open(session, w, cx);
            shell.close_pane(bot_pane, w, cx);
            assert_eq!(shell.workspace.active, Some(session));
            assert!(
                shell.workspace_bot_context().is_none(),
                "closing an unfocused Bot clears its browser panel"
            );
            assert_eq!(chat.read(cx).input.read(cx).content, "Unsent Bot draft");
        })
        .unwrap();
}
