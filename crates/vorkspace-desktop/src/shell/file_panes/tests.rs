use super::*;
use crate::{file_tools::file_pane::FileTab, shell::tests::window};
use vorkui::{TestAppContext, VisualTestContext, point};

#[test]
fn bot_file_link_opens_visible_viewer_and_preserves_its_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    check_bot_file_link(cx, 800., false);
}

#[test]
fn bot_file_link_tiles_beside_its_chat_when_space_allows() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    check_bot_file_link(cx, 1500., true);
}

fn check_bot_file_link(cx: &mut TestAppContext, width: f32, tiled: bool) {
    let (window, _, session) = window(cx);
    let folder = tempfile::tempdir().unwrap();
    let primary = folder.path().to_string_lossy().into_owned();
    let other = tempfile::tempdir().unwrap();
    let secondary = other.path().to_string_lossy().into_owned();
    std::fs::write(other.path().join("README.md"), "A different file").unwrap();
    let path = folder
        .path()
        .join("README.md")
        .to_string_lossy()
        .into_owned();
    std::fs::write(&path, "# Heading\nsecond line\nthird line\n").unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(width), px(800.)));
    window
        .update(visual, |shell, w, cx| {
            for folder in ["/work/another-project", "/work/vorkspace"] {
                shell.change_folders(vec![], Some(folder.into()), cx);
            }
            // A relative link uses the first folder. An absolute link
            // to the second one must still open the named file.
            let mut roots = [&primary, &secondary];
            if !tiled {
                roots.reverse();
            }
            for root in roots {
                shell.share(root, cx);
            }
            shell
                .bot_manager()
                .update(cx, |m, cx| m.create_named(w, cx));
        })
        .unwrap();
    visual.run_until_parked();
    let (bot, chat, layout_project) = window
        .update(visual, |shell, w, cx| {
            assert!(shell.bot_active());
            assert!(shell.workspace.has_project(&primary));
            assert!(shell.workspace.has_project(&secondary));
            let bot = shell.workspace.active.unwrap();
            let manager = shell.bot_manager();
            assert!(manager.update(cx, |m, cx| m.dismiss_settings(w, cx)));
            let chat = manager.read(cx).chat().unwrap();
            assert!(chat.read(cx).input.focus_handle(cx).is_focused(w));
            chat.read(cx).input.clone().update(cx, |input, cx| {
                input.set_text("Keep my Bot draft".into(), cx)
            });
            (bot, chat, shell.workspace.project.clone())
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-dialog").is_none());
    assert!(
        visual.debug_bounds("composer-box").is_some(),
        "the action starts in the visible Bot"
    );
    window
        .update(visual, |_, w, cx| {
            w.dispatch_action(
                Box::new(crate::file_link::OpenPath::Link(
                    if tiled {
                        "README.md:2:3".to_owned()
                    } else {
                        format!("{path}:2:3")
                    },
                    None,
                )),
                cx,
            );
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("file-tab-strip").is_some(),
        "the file pane is rendered"
    );
    if tiled {
        let composer = visual
            .debug_bounds("composer-box")
            .expect("Bot remains visible");
        let file_pane = visual.debug_bounds("file-frame").unwrap();
        assert!(composer.right() <= file_pane.left());
    } else {
        assert!(visual.debug_bounds("composer-box").is_none());
    }
    let (pane, editor) = window
        .update(visual, |shell, w, cx| {
            assert!(!shell.bot_active());
            let pane = shell.workspace.active.unwrap();
            assert_eq!(shell.workspace.session_for_pane(pane), None);
            let expected_tab = if tiled { bot } else { pane };
            assert_eq!(shell.workspace.tab_of(pane), Some(expected_tab));
            if tiled {
                assert_eq!(shell.workspace.layout(bot).leaf_ids(), [bot, pane]);
            }
            assert!(shell.visible_tabs(cx).contains(&bot), "the Bot stays open");
            assert!(shell.visible_tabs(cx).contains(&session));
            let file_pane = shell.active_file_pane(cx).unwrap();
            assert!(file_pane.read(cx).state.chat_hidden);
            let editor = file_pane
                .read(cx)
                .active_editor()
                .expect("the file viewer is mounted");
            assert_eq!(editor.read(cx).path, path);
            assert_eq!(shell.workspace.project, layout_project);
            assert_eq!(file_pane.read(cx).state.tabs[0].cwd, primary);
            assert!(
                editor.read(cx).focus_handle(cx).contains_focused(w, cx),
                "focus is inside the visible editor"
            );
            assert_eq!(
                editor.read(cx).input.read(cx).selection_range(),
                12..12,
                "line and column survive navigation"
            );
            editor.read(cx).input.clone().update(cx, |input, cx| {
                input.select_range(2..6, cx);
            });
            shell.open(bot, w, cx);
            assert!(
                chat.read(cx).input.focus_handle(cx).is_focused(w),
                "opening the Bot requests composer focus (tiled={tiled})"
            );
            (pane, editor)
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("composer-box").is_some());
    window
        .update(visual, |shell, w, cx| {
            assert_eq!(shell.workspace.active, Some(bot));
            let restored = shell.bot_manager().read(cx).chat().unwrap();
            assert_eq!(
                restored, chat,
                "the original live Bot conversation is retained"
            );
            assert_eq!(
                restored.read(cx).input.read(cx).content.as_str(),
                "Keep my Bot draft"
            );
            assert!(
                restored.read(cx).input.focus_handle(cx).is_focused(w),
                "the returning Bot composer receives focus (tiled={tiled}, focused={:?})",
                w.focused(cx)
            );
            shell.close_pane(pane, w, cx);
            assert_eq!(shell.workspace.tab_of(pane), None);
            assert!(restored.read(cx).input.focus_handle(cx).is_focused(w));
            w.dispatch_action(
                Box::new(crate::file_link::OpenPath::Link(path.clone(), None)),
                cx,
            );
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, w, cx| {
            assert_eq!(shell.workspace.active, Some(pane));
            let reopened = shell
                .active_file_pane(cx)
                .unwrap()
                .read(cx)
                .active_editor()
                .unwrap();
            assert_eq!(reopened, editor, "reopening keeps the existing file viewer");
            assert_eq!(reopened.read(cx).input.read(cx).selection_range(), 2..6);
            assert!(reopened.read(cx).focus_handle(cx).contains_focused(w, cx));
            assert!(
                shell.visible_tabs(cx).contains(&bot),
                "reopening the file keeps the Bot"
            );
            reopened.update(cx, |_, cx| {
                cx.emit(crate::file_tools::file_viewer::FileEvent::AddToChat(
                    "@README.md (line 2)".into(),
                ));
            });
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(
                chat.read(cx).input.read(cx).content,
                "Keep my Bot draft\n\n@README.md (line 2)\n\n"
            );
            assert!(
                shell.sessions[&session]
                    .read(cx)
                    .input
                    .read(cx)
                    .content
                    .is_empty()
            );
        })
        .unwrap();
}

#[test]
fn file_word_wrap_is_shared_and_persisted_across_restart() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, session) = window(cx);
    let folder = std::env::temp_dir().join(format!("vorkspace-wrap-prefs-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for file in ["one.txt", "two.txt"] {
        std::fs::write(folder.join(file), "a long line ".repeat(50)).unwrap();
    }
    window
        .update(cx, |shell, w, cx| {
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: folder.join("one.txt").to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |_, w, cx| {
            w.dispatch_action(Box::new(crate::file_tools::file_viewer::ToggleWordWrap), cx)
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, w, cx| {
            assert!(!shell.workspace.preferences.file_word_wrap);
            assert!(
                !shell.files.mounted[&session]
                    .read(cx)
                    .active_editor()
                    .unwrap()
                    .read(cx)
                    .input
                    .read(cx)
                    .word_wrap()
            );
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: folder.join("two.txt").to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let (store, summaries, saved, project) = window
        .update(visual, |shell, _, cx| {
            assert!(
                !shell.files.mounted[&session]
                    .read(cx)
                    .active_editor()
                    .unwrap()
                    .read(cx)
                    .input
                    .read(cx)
                    .word_wrap(),
                "new files inherit the setting"
            );
            let store = locked(&shell.store).unwrap();
            let saved = store.ui_state().unwrap();
            let persisted: Workspace = serde_json::from_str(saved.as_ref().unwrap()).unwrap();
            assert!(!persisted.preferences.file_word_wrap);
            (
                shell.store.clone(),
                store.sessions().unwrap(),
                saved,
                shell.workspace.project.clone(),
            )
        })
        .unwrap();
    let restored = visual.update(|_, cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(store, summaries, project, saved, cx))
        })
        .unwrap()
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    visual.refresh().unwrap();
    restored
        .update(visual, |shell, _, cx| {
            assert!(!shell.workspace.preferences.file_word_wrap);
            let editor = shell.files.mounted[&session]
                .read(cx)
                .active_editor()
                .unwrap();
            assert!(
                !editor.read(cx).input.read(cx).word_wrap(),
                "restart restores the setting"
            );
        })
        .unwrap();
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn numbered_shortcuts_return_from_file_only_tabs_to_sessions() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        bind_keys(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let modifier = "cmd";
    // File-only tabs can retain a hidden chat or be detached from it.
    for detached in [false, true] {
        let (window, first, session) = window(cx);
        let file = window
            .update(cx, |shell, w, cx| {
                shell.sessions[&first]
                    .update(cx, |s, _| s.summary.cwd = shell.workspace.project.clone());
                shell.open(first, w, cx);
                shell.open_file(
                    FileTab {
                        cwd: shell.workspace.project.clone(),
                        path: "/missing/shortcut-test.txt".into(),
                    },
                    w,
                    cx,
                );
                shell.open_file(
                    FileTab {
                        cwd: shell.workspace.project.clone(),
                        path: "/missing/another-shortcut-test.txt".into(),
                    },
                    w,
                    cx,
                );
                let file = if detached {
                    let file = shell.independent_file_pane(first, cx).unwrap();
                    shell.workspace.close(first);
                    shell.reorder_title_tab(&file, 0, cx);
                    file
                } else {
                    shell.files.mounted[&first].update(cx, |r, cx| {
                        r.state.chat_hidden = true;
                        cx.emit(crate::file_tools::file_pane::FilePaneEvent::Changed);
                    });
                    first
                };
                shell.open(session, w, cx);
                assert_eq!(shell.visible_tabs(cx), [file, session]);
                file
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        for (nested_tab, restored) in [(1, false), (0, false), (1, true)] {
            if restored {
                window
                    .update(visual, |shell, _, _| {
                        // A restored tab has saved state before its pane is mounted.
                        shell.files.mounted.remove(&file);
                        shell.workspace.file_panes.get_mut(&file).unwrap().active = nested_tab;
                    })
                    .unwrap();
            }
            visual.simulate_keystrokes(&format!("{modifier}-1"));
            visual.run_until_parked();
            window
                .update(visual, |shell, _, _| {
                    assert_eq!(shell.workspace.active, Some(file));
                })
                .unwrap();
            if nested_tab == 0 {
                let tab = visual.debug_bounds("file-tab-0").unwrap();
                visual.simulate_click(tab.center(), Default::default());
                visual.run_until_parked();
            }
            visual.simulate_keystrokes(&format!("{modifier}-2"));
            visual.run_until_parked();
            window
                    .update(visual, |shell, w, cx| {
                        assert_eq!(
                            shell.workspace.active,
                            Some(session),
                            "Cmd+2 returns from nested tab {nested_tab} (detached={detached}, restored={restored})"
                        );
                        assert!(
                            shell.sessions[&session]
                                .read(cx)
                                .input
                                .focus_handle(cx)
                                .is_focused(w)
                        );
                    })
                    .unwrap();
        }
    }
}

#[test]
fn session_pane_grip_detaches_and_redocks_preserving_chat_and_file_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        bind_keys(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let (window, other, session) = window(cx);
    let path = std::env::temp_dir().join(format!(
        "vorkspace-chat-pane-drag-{}.txt",
        std::process::id()
    ));
    std::fs::write(&path, "original\n").unwrap();
    let (chat, file_pane) = window
        .update(cx, |shell, w, cx| {
            let chat = shell.sessions[&session].clone();
            chat.read(cx).input.clone().update(cx, |input, cx| {
                input.set_text("Keep this draft".into(), cx);
            });
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: path.to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
            (chat, shell.files.mounted[&session].clone())
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let editor = window
        .update(cx, |_, _, cx| {
            let editor = file_pane.read(cx).active_editor().unwrap();
            editor.read(cx).input.clone().update(cx, |input, cx| {
                input.select_range(0..3, cx);
            });
            editor
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let grip_selector = Box::leak(format!("drag-session-pane-{session}").into_boxed_str());
    let grip = visual.debug_bounds(grip_selector).unwrap().center();

    // Clicks, tiny moves, self drops, outside drops and Escape do not
    // split the attached file from its session.
    for end in [
        grip,
        grip + point(px(2.), px(0.)),
        grip + point(px(30.), px(0.)),
        point(px(6.), px(100.)),
    ] {
        visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    }
    let strip = visual
        .debug_bounds(Box::leak(format!("title-tab-{session}").into_boxed_str()))
        .unwrap();
    let before = point(strip.left() + px(8.), strip.center().y);
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(before, MouseButton::Left, Default::default());
    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_up(before, MouseButton::Left, Default::default());
    window
        .update(visual, |shell, _, _| {
            assert!(shell.workspace.file_owners.is_empty());
            assert_eq!(shell.files.mounted[&session], file_pane);
            assert!(shell.panes.drag.is_none());
        })
        .unwrap();

    // Pulling the chat onto the title strip leaves the file in its tab.
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(before, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(before, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let file = window
        .update(visual, |shell, w, cx| {
            let file = *shell.workspace.file_owners.keys().next().unwrap();
            assert_eq!(shell.visible_tabs(cx), [other, session, file]);
            assert_eq!(shell.workspace.active, Some(session));
            assert!(!shell.files.mounted.contains_key(&session));
            assert_eq!(shell.files.mounted[&file], file_pane);
            shell.open(file, w, cx);
            file
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);

    // Redock the session next to the file, then reorder it with its grip.
    let tab = visual
        .debug_bounds(Box::leak(format!("title-tab-{session}").into_boxed_str()))
        .unwrap()
        .center();
    let bounds = window
        .update(visual, |shell, _, _| shell.panes.bounds.get().unwrap())
        .unwrap();
    let right = point(bounds.right() - px(12.), bounds.center().y);
    visual.simulate_mouse_down(tab, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(right, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(right, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.layout(file).leaf_ids(), [file, session]);
        })
        .unwrap();
    let grip = visual.debug_bounds(grip_selector).unwrap().center();
    let left = point(bounds.left() + px(12.), bounds.center().y);
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(left, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(left, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.layout(file).leaf_ids(), [session, file]);
            assert_eq!(shell.workspace.active, Some(session));
            assert_eq!(shell.sessions[&session], chat);
            assert_eq!(
                chat.read(cx).input.read(cx).content.as_str(),
                "Keep this draft"
            );
            assert_eq!(shell.files.mounted[&file], file_pane);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 0..3);
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let sessions: Vec<_> = shell
                .sessions
                .iter()
                .map(|(id, s)| (*id, s.read(cx).summary.cwd.clone()))
                .collect();
            let restored = Workspace::restore(Some(&saved), &sessions, &shell.workspace.project);
            assert_eq!(restored.layout(file), shell.workspace.layout(file));
            assert_eq!(restored.active, Some(session));
            assert_eq!(restored.file_owners, shell.workspace.file_owners);
        })
        .unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn session_pane_grip_places_chat_on_each_edge_of_its_attached_file() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        let (window, _, session) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_file(
                    FileTab {
                        cwd: shell.workspace.project.clone(),
                        path: "/tmp/chat-pane-edge.rs".into(),
                    },
                    w,
                    cx,
                );
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        let grip = visual
            .debug_bounds(Box::leak(
                format!("drag-session-pane-{session}").into_boxed_str(),
            ))
            .unwrap()
            .center();
        let file_bounds = visual.debug_bounds("file-frame").unwrap();
        let end = match edge {
            Edge::Left => point(file_bounds.left() + px(12.), file_bounds.center().y),
            Edge::Right => point(file_bounds.right() - px(12.), file_bounds.center().y),
            Edge::Top => point(file_bounds.center().x, file_bounds.top() + px(12.)),
            Edge::Bottom => point(file_bounds.center().x, file_bounds.bottom() - px(12.)),
        };
        visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.panes.drag.as_ref().unwrap().over,
                    Some((session, edge))
                );
            })
            .unwrap();
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        window
            .update(visual, |shell, _, _| {
                let file = *shell.workspace.file_owners.keys().next().unwrap();
                let tab = shell.workspace.tab_of(session).unwrap();
                let leaves = shell.workspace.layout(tab).leaves();
                let chat_rect = leaves.iter().find(|l| l.id == session).unwrap().rect;
                let file_rect = leaves.iter().find(|l| l.id == file).unwrap().rect;
                assert_eq!(shell.workspace.active, Some(session));
                assert!(match edge {
                    Edge::Left => chat_rect.x < file_rect.x,
                    Edge::Right => chat_rect.x > file_rect.x,
                    Edge::Top => chat_rect.y < file_rect.y,
                    Edge::Bottom => chat_rect.y > file_rect.y,
                });
            })
            .unwrap();
    }
}

#[test]
fn file_pane_grip_detaches_and_redocks_preserving_viewer_and_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, other, session) = window(cx);
    let path = std::env::temp_dir().join(format!("vorkspace-pane-drag-{}.txt", std::process::id()));
    std::fs::write(&path, "original\n").unwrap();
    let file = path.to_string_lossy().into_owned();
    let file_pane = window
        .update(cx, |shell, w, cx| {
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: file.clone(),
                },
                w,
                cx,
            );
            shell.files.mounted[&session].clone()
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let editor = window
        .update(cx, |_, _, cx| {
            let editor = file_pane.read(cx).active_editor().unwrap();
            let input = editor.read(cx).input.clone();
            input.update(cx, |i, cx| i.select_range(0..3, cx));
            editor
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let grip = visual.debug_bounds("drag-file-pane").unwrap().center();
    // A click and a drop outside the workspace leave the pane attached.
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    let outside = point(px(6.), px(100.));
    visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, _| {
            assert!(shell.workspace.file_owners.is_empty());
            assert_eq!(shell.files.mounted[&session], file_pane);
        })
        .unwrap();
    let tab = visual
        .debug_bounds(Box::leak(format!("title-tab-{session}").into_boxed_str()))
        .unwrap();
    let drop = point(tab.left() + px(8.), tab.center().y);
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(drop, MouseButton::Left, Default::default());
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.panes.drag.as_ref().unwrap().insert, Some(1));
        })
        .unwrap();
    visual.simulate_mouse_up(drop, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let pane = window
        .update(visual, |shell, _, cx| {
            let pane = shell.workspace.active.unwrap();
            assert!(pane < 0);
            assert_eq!(shell.workspace.session_for_pane(pane), Some(session));
            assert!(!shell.files.mounted.contains_key(&session));
            assert_eq!(shell.files.mounted[&pane], file_pane);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 0..3);
            assert_eq!(shell.visible_tabs(cx), [other, pane, session]);
            assert_eq!(
                shell.tab_copy(pane, cx).headline,
                path.file_name().unwrap().to_string_lossy()
            );
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let sessions: Vec<_> = shell
                .sessions
                .iter()
                .map(|(id, s)| (*id, s.read(cx).summary.cwd.clone()))
                .collect();
            let restored = Workspace::restore(Some(&saved), &sessions, &shell.workspace.project);
            assert_eq!(restored.active, Some(pane));
            assert_eq!(restored.tabs, shell.workspace.tabs);
            assert_eq!(restored.file_owners, shell.workspace.file_owners);
            pane
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds(Box::leak(format!("title-tab-{pane}").into_boxed_str()))
            .is_some()
    );

    // A closed title tab retains its file selection for reopening.
    window
        .update(visual, |shell, w, cx| shell.close(pane, w, cx))
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, w, cx| {
            assert!(shell.workspace.tab_of(pane).is_none());
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: file.clone(),
                },
                w,
                cx,
            );
            assert_eq!(shell.workspace.active, Some(pane));
            assert_eq!(shell.files.mounted[&pane], file_pane);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 0..3);
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);

    // The independent file tab can be pulled back into a split.
    window
        .update(visual, |shell, w, cx| shell.open(session, w, cx))
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let tab = visual
        .debug_bounds(Box::leak(format!("title-tab-{pane}").into_boxed_str()))
        .unwrap()
        .center();
    let bounds = window
        .update(visual, |shell, _, _| shell.panes.bounds.get().unwrap())
        .unwrap();
    let left = point(bounds.left() + px(12.), bounds.center().y);
    visual.simulate_mouse_down(tab, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(left, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(left, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.layout(session).leaf_ids(), [pane, session]);
            assert_eq!(shell.files.mounted[&pane], file_pane);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 0..3);
        })
        .unwrap();

    // Its grip also reorders panes within the split.
    let grip = visual.debug_bounds("drag-file-pane").unwrap().center();
    // The split has the task panel's room as well.
    let bounds = window
        .update(visual, |shell, _, _| shell.panes.bounds.get().unwrap())
        .unwrap();
    let right = point(bounds.right() - px(12.), bounds.center().y);
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(right, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(right, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.layout(session).leaf_ids(), [session, pane]);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 0..3);
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let sessions: Vec<_> = shell
                .sessions
                .iter()
                .map(|(id, s)| (*id, s.read(cx).summary.cwd.clone()))
                .collect();
            let restored = Workspace::restore(Some(&saved), &sessions, &shell.workspace.project);
            assert_eq!(restored.layout(session).leaf_ids(), [session, pane]);
            assert_eq!(restored.active, Some(pane));
            let remaining: Vec<_> = sessions
                .into_iter()
                .filter(|(id, _)| *id != session)
                .collect();
            let pruned = Workspace::restore(Some(&saved), &remaining, &shell.workspace.project);
            assert!(!pruned.file_owners.contains_key(&pane));
            assert!(!pruned.file_panes.contains_key(&pane));
            assert!(pruned.tab_of(pane).is_none());
        })
        .unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn file_tab_drag_reorders_and_keeps_the_selected_editor() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, session) = window(cx);
    let file_pane = window
        .update(cx, |shell, w, cx| {
            for name in ["a.rs", "b.rs", "c.rs"] {
                shell.open_file(
                    FileTab {
                        cwd: shell.workspace.project.clone(),
                        path: format!("/tmp/{name}"),
                    },
                    w,
                    cx,
                );
            }
            shell.files.mounted[&session].clone()
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let first = visual.debug_bounds("file-tab-0").unwrap();
    let last = visual.debug_bounds("file-tab-2").unwrap();
    let start = point(first.left() + px(20.), first.center().y);
    let end = start + point(last.left() - first.left(), px(0.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    let editor = window
        .update(visual, |_, _, cx| {
            file_pane.read(cx).active_editor().unwrap()
        })
        .unwrap();
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    window
        .update(visual, |shell, _, cx| {
            let state = &file_pane.read(cx).state;
            assert_eq!(
                state.tabs.iter().map(FileTab::label).collect::<Vec<_>>(),
                ["b.rs", "c.rs", "a.rs"]
            );
            assert_eq!(state.active, 2);
            assert_eq!(shell.workspace.file_panes[&session].active, 2);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
        })
        .unwrap();
}

#[test]
fn file_pane_grip_places_an_embedded_file_on_each_edge() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, session) = window(cx);
    let file_pane = window
        .update(cx, |shell, w, cx| {
            shell.open_file(
                FileTab {
                    cwd: shell.workspace.project.clone(),
                    path: "/tmp/pane-edge.rs".into(),
                },
                w,
                cx,
            );
            shell.files.mounted[&session].clone()
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    for edge in [Edge::Left, Edge::Top, Edge::Bottom, Edge::Right] {
        let grip = visual.debug_bounds("drag-file-pane").unwrap().center();
        let target = visual
            .debug_bounds(Box::leak(format!("pane-{session}").into_boxed_str()))
            .unwrap_or_else(|| {
                window
                    .update(visual, |shell, _, _| shell.panes.bounds.get().unwrap())
                    .unwrap()
            });
        let end = match edge {
            Edge::Left => point(target.left() + px(12.), target.center().y),
            Edge::Right => point(target.right() - px(12.), target.center().y),
            // Below the title, where a drop would share the spot instead.
            Edge::Top => point(target.center().x, target.top() + px(48.)),
            Edge::Bottom => point(target.center().x, target.bottom() - px(12.)),
        };
        visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        window
            .update(visual, |shell, _, _| {
                let pane = shell.workspace.active.unwrap();
                assert_eq!(shell.workspace.file_owners.len(), 1);
                assert_eq!(shell.files.mounted[&pane], file_pane);
                assert!(!shell.workspace.file_panes.contains_key(&session));
                let leaves = shell.workspace.layout(session).leaves();
                let chat = leaves.iter().find(|l| l.id == session).unwrap().rect;
                let file = leaves.iter().find(|l| l.id == pane).unwrap().rect;
                assert!(match edge {
                    Edge::Left => file.x < chat.x,
                    Edge::Right => file.x > chat.x,
                    Edge::Top => file.y < chat.y,
                    Edge::Bottom => file.y > chat.y,
                });
            })
            .unwrap();
    }
}

#[test]
fn tab_and_window_visibility_retire_attached_and_detached_file_watchers() {
    let cx = &mut TestAppContext::new();
    let (window, other, session) = crate::shell::tests::same_project_window(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.html");
    let original = "<link rel=stylesheet href=report.css><p>Original";
    let changed_off_tab = "<link rel=stylesheet href=report.css><p>Off tab";
    let changed_while_hidden = "<link rel=stylesheet href=report.css><p>While hidden";
    std::fs::write(directory.path().join("report.css"), "p { color: navy; }").unwrap();
    std::fs::write(&path, original).unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1500.), px(900.)));
    let editor = window
        .update(visual, |shell, w, cx| {
            shell.open(session, w, cx);
            shell.open_file(
                FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: path.to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
            shell.files.mounted[&session]
                .read(cx)
                .active_editor()
                .unwrap()
        })
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    visual.run_until_parked();
    let assert_file = |visual: &mut VisualTestContext, watching, content: &str| {
        window
            .update(visual, |_, _, cx| {
                let viewer = editor.read(cx);
                assert_eq!(viewer.is_watching(), watching);
                assert_eq!(viewer.input.read(cx).content.as_str(), content);
            })
            .unwrap();
    };
    assert_file(visual, true, original);

    window
        .update(visual, |shell, w, cx| shell.open(other, w, cx))
        .unwrap();
    assert_file(visual, false, original);
    std::fs::write(&path, changed_off_tab).unwrap();
    window
        .update(visual, |_, _, cx| editor.read(cx).refresh())
        .unwrap();
    visual.run_until_parked();
    assert_file(visual, false, original);
    let detached = window
        .update(visual, |shell, w, cx| {
            shell.open(session, w, cx);
            let detached = shell.independent_file_pane(session, cx).unwrap();
            shell.open_file_pane(detached, w, cx);
            detached
        })
        .unwrap();
    visual.run_until_parked();
    assert_file(visual, true, changed_off_tab);

    window
        .update(visual, |shell, w, cx| shell.open(other, w, cx))
        .unwrap();
    assert_file(visual, false, changed_off_tab);
    window
        .update(visual, |shell, w, cx| shell.open(detached, w, cx))
        .unwrap();
    visual.run_until_parked();
    assert_file(visual, true, changed_off_tab);

    visual.simulate_window_visibility(false);
    assert_file(visual, false, changed_off_tab);
    std::fs::write(&path, changed_while_hidden).unwrap();
    visual.simulate_window_visibility(true);
    assert_file(visual, true, changed_while_hidden);
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(detached));
            assert_eq!(
                shell.files.mounted[&detached].read(cx).active_editor(),
                Some(editor)
            );
        })
        .unwrap();
}

#[test]
fn detached_file_pane_stays_with_its_chat_until_its_last_file_closes() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, first, second) = crate::shell::tests::fixture_window(cx, 100, "/work/vorkspace");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.md");
    std::fs::write(&path, "shared").unwrap();
    let tab = FileTab {
        cwd: "/work/vorkspace".into(),
        path: path.to_string_lossy().into_owned(),
    };
    window
        .update(cx, |shell, w, cx| {
            shell.open_file(tab.clone(), w, cx);
            assert!(
                shell.session_has_open_files(second, cx),
                "clean editors can still accept edits"
            );
        })
        .unwrap();
    cx.run_until_parked();
    let pane = window
        .update(cx, |shell, w, cx| {
            let pane = shell.independent_file_pane(second, cx).unwrap();
            shell.close_pane(pane, w, cx);
            assert_eq!(shell.workspace.tab_of(pane), None);
            shell.open(first, w, cx);
            shell.open_file(tab.clone(), w, cx);
            assert_eq!(shell.workspace.active, Some(first));
            assert_ne!(shell.files.mounted[&first], shell.files.mounted[&pane]);
            shell.open(second, w, cx);
            shell.open_file(tab.clone(), w, cx);
            assert_eq!(shell.workspace.active, Some(pane));
            shell.files.mounted[&pane].update(cx, |files, cx| files.close_active(cx));
            pane
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert!(!shell.workspace.file_owners.contains_key(&pane));
            assert!(!shell.session_has_open_files(second, cx));
            shell.open(second, w, cx);
            shell.deleting.insert(second);
            shell.open_file(tab, w, cx);
            assert!(!shell.session_has_open_files(second, cx));
            assert!(shell.independent_file_pane(second, cx).is_none());
        })
        .unwrap();
}
