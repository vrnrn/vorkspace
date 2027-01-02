use super::*;
use vorkspace_core::store::Store;
use vorkui::{EntityInputHandler, TestAppContext, WindowHandle};
/// Inspect the actual rounded fill, independent of the selection's state owner.
pub(super) fn rounded_highlight(
    window: WindowHandle<Shell>,
    selector: &str,
    alpha: f32,
    visual: &mut vorkui::VisualTestContext,
) -> bool {
    rounded_background(
        window,
        selector,
        |background| {
            background
                .as_solid()
                .is_some_and(|color| (color.a - alpha).abs() < 0.001)
        },
        visual,
    )
}

fn rounded_background(
    window: WindowHandle<Shell>,
    selector: &str,
    matches: impl Fn(&vorkui::Background) -> bool,
    visual: &mut vorkui::VisualTestContext,
) -> bool {
    let bounds = visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is visible"));
    window
        .update(visual, |_, window, _| {
            let scale = window.scale_factor();
            window.painted_quads().into_iter().any(|quad| {
                (quad.bounds.left().0 - bounds.left().as_f32() * scale).abs() < 0.5
                    && (quad.bounds.top().0 - bounds.top().as_f32() * scale).abs() < 0.5
                    && (quad.bounds.size.width.0 - bounds.size.width.as_f32() * scale).abs() < 0.5
                    && (quad.bounds.size.height.0 - bounds.size.height.as_f32() * scale).abs() < 0.5
                    && matches(&quad.background)
                    && [
                        quad.corner_radii.top_left,
                        quad.corner_radii.top_right,
                        quad.corner_radii.bottom_left,
                        quad.corner_radii.bottom_right,
                    ]
                    .iter()
                    .all(|radius| (radius.0 - 6. * scale).abs() < 0.5)
            })
        })
        .unwrap()
}

#[test]
fn hovering_keeps_card_size() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |session, _| {
                session.summary.cwd = "/work/vorkspace".into();
                session.summary.has_messages = true;
            });
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let selector = Box::leak(format!("rail-session-{a}").into_boxed_str());
    let row = visual.debug_bounds(selector).unwrap();
    visual.simulate_mouse_move(row.center(), None, Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    // Hover reveals nothing on the card, so passing over cards never moves them.
    assert_eq!(visual.debug_bounds(selector).unwrap(), row);
}
#[test]
fn working_marks_animate_independently_and_completed_replies_clear_when_seen() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    let transcript = window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |session, cx| {
                session.set_running_for_test(true);
                session.summary.cwd = "/work/vorkspace".into();
                session.summary.has_messages = true;
                cx.emit(SessionChanged::Loaded);
            });
            shell.sessions[&b].read(cx).transcript.clone()
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let before = transcript.read_with(cx, |view, _| view.render_passes);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(160));
    cx.run_until_parked();
    assert_eq!(
        before,
        transcript.read_with(cx, |view, _| view.render_passes)
    );
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |session, cx| {
                session.set_turn_state_for_test(crate::conversation::TurnState::Settled(
                    vorkspace_runtime::runtime::TurnOutcome::Completed,
                ));
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, window, cx| {
            assert!(
                shell.workspace.unseen_finished.contains_key(&a),
                "a reply completed in the background"
            );
            shell.open(a, window, cx);
            assert!(
                !shell.workspace.unseen_finished.contains_key(&a),
                "opening it restores the provider mark"
            );
        })
        .unwrap();
}
#[test]
fn hovering_rail_rows_keeps_the_gap_and_stays_on_the_current_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |session, _| {
                session.summary.cwd = "/work/vorkspace".into();
                session.summary.has_messages = true;
            });
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let first = visual
        .debug_bounds(Box::leak(format!("rail-session-{b}").into_boxed_str()))
        .unwrap();
    let second = visual
        .debug_bounds(Box::leak(format!("rail-session-{a}").into_boxed_str()))
        .unwrap();
    assert_eq!(
        second.top() - first.bottom(),
        px(1.),
        "rows retain their 1px gap"
    );
    let move_to = |position, cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_mouse_move(position, cx)
        })
        .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
    };
    move_to(second.origin + vorkui::point(px(20.), px(16.)), cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(130));
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("session-preview-content").is_none());
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.sidebar.hovered_session, Some(a));
            assert_eq!(shell.workspace.active, Some(b));
        })
        .unwrap();
}
#[test]
fn opening_settings_keeps_analytics_aligned_above_back() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let rail = visual.debug_bounds("classic-project-rail").unwrap();
    let settings = visual.debug_bounds("classic-rail-settings").unwrap();
    let search = visual.debug_bounds("titlebar-search").unwrap();
    assert!(search.left() >= rail.left() && search.right() <= rail.right());
    assert!(search.bottom() <= rail.top() + px(TITLE_BAR_HEIGHT));
    let running = visual.debug_bounds("rail-analytics").unwrap();
    visual.simulate_click(
        vorkui::point(settings.right() - px(18.), settings.center().y),
        Default::default(),
    );
    visual.run_until_parked();
    let back = visual.debug_bounds("settings-nav-back").unwrap();
    assert_eq!(back, settings);
    assert_eq!(visual.debug_bounds("rail-analytics"), Some(running));
}

#[test]
fn analytics_is_static_and_only_samples_while_execution_is_visible() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    cx.update(bind_keys);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let tabs = window
        .update(visual, |shell, _, _| shell.workspace.tabs.clone())
        .unwrap();
    let click = |visual: &mut vorkui::VisualTestContext, id: &str| {
        visual.simulate_click(
            visual
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("Missing {id}"))
                .center(),
            Default::default(),
        );
        visual.run_until_parked();
    };
    let check = |visual: &mut vorkui::VisualTestContext, open: bool, sampling: bool| {
        assert_eq!(visual.debug_bounds("execution-monitor").is_some(), sampling);
        assert_eq!(visual.debug_bounds("analytics").is_some(), open);
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(shell.showing_analytics(), open);
                assert_eq!(shell.resources.read(cx).is_open(), sampling);
                assert_eq!(shell.workspace.tabs, tabs);
            })
            .unwrap();
    };
    check(visual, false, false);
    click(visual, "rail-analytics");
    check(visual, true, false);
    click(visual, "analytics-execution");
    check(visual, true, true);
    click(visual, "analytics-usage");
    check(visual, true, false);
    click(visual, "analytics-pricing");
    check(visual, true, false);
    click(visual, "rail-home");
    check(visual, false, false);
    window
        .update(visual, |shell, window, cx| {
            shell.show_running_work(window, cx)
        })
        .unwrap();
    visual.run_until_parked();
    check(visual, true, true);
    click(visual, "classic-rail-settings");
    check(visual, false, false);
    click(visual, "rail-analytics");
    check(visual, true, false);
    click(visual, "analytics-execution");
    click(visual, "rail-home");
    check(visual, false, false);
}
#[test]
fn context_menu_click_does_not_activate_the_tab_beneath_it() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(a, w, cx);
            let anchor = Anchor::Point(vorkui::point(px(600.), px(5.)));
            shell.open_menu(MenuTarget::Tab(b), anchor, w, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let position = vorkui::point(px(612.), px(23.));
        w.simulate_mouse_move(position, cx);
        w.dispatch_event(
            vorkui::PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers: Default::default(),
                click_count: 1,
            }),
            cx,
        );
        w.dispatch_event(
            vorkui::PlatformInput::MouseUp(vorkui::MouseUpEvent {
                position,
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
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [a]);
            assert_eq!(shell.workspace.active, Some(a));
            assert!(shell.menu.is_none());
        })
        .unwrap();
}
#[test]
fn closing_all_tabs_from_the_menu_or_keyboard_keeps_the_selected_project() {
    for keyboard in [false, true] {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, a, b) = window(cx);
        if keyboard {
            cx.update(bind_keys);
        }
        window
            .update(cx, |shell, w, cx| {
                shell.open(a, w, cx);
                if !keyboard {
                    shell.run_menu(MenuTarget::Tab(a), "all", None, w, cx);
                }
            })
            .unwrap();
        if keyboard {
            cx.simulate_keystrokes(window.into(), "cmd-alt-w");
        }
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.workspace.project, "/work/another-project");
                assert_eq!(shell.workspace.active, None);
                assert!(shell.visible_tabs(cx).is_empty());
                let db = locked(&shell.store).unwrap();
                assert_eq!(db.sessions().unwrap().len(), 2);
                assert!(db.session(a).unwrap().is_some());
                assert!(db.session(b).unwrap().is_some());
                let saved: Workspace =
                    serde_json::from_str(&db.ui_state().unwrap().unwrap()).unwrap();
                assert_eq!(saved.project, "/work/another-project");
                assert!(saved.tabs.is_empty());
                assert_eq!(saved.active, None);
            })
            .unwrap();
    }
}
#[test]
fn tab_lifecycle_new_and_split_requests_do_not_undo_project_navigation() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    for split in [false, true] {
        window
            .update(cx, |shell, w, cx| {
                shell.open(b, w, cx);
                if split {
                    shell.split_session(SplitDir::Right, cx);
                } else {
                    shell.create(Kind::Codex, cx);
                }
                shell.select_project("/work/another-project".into(), w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert_eq!(shell.workspace.project, "/work/another-project");
                assert_eq!(shell.workspace.active, Some(a));
                assert_eq!(&shell.workspace.tabs[..2], &[a, b]);
                if split {
                    assert_eq!(shell.workspace.tabs.len(), 3);
                    let created = shell.workspace.tabs[2];
                    assert_eq!(
                        shell.session_summary(created, cx).unwrap().cwd,
                        "/work/vorkspace"
                    );
                    let saved = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
                    let restored: Workspace = serde_json::from_str(&saved).unwrap();
                    assert!(restored.tabs.contains(&created));
                    shell.select_project("/work/vorkspace".into(), w, cx);
                    assert!(shell.visible_tabs(cx).contains(&created));
                } else {
                    assert_eq!(shell.workspace.tabs.len(), 2);
                }
                assert!(shell.workspace.layouts.is_empty());
            })
            .unwrap();
    }
}
#[test]
fn tab_lifecycle_closing_an_inactive_tab_keeps_search_and_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open_app_search(w, cx);
            let pane = shell.workspace.active.unwrap();
            let search = shell.pages.search.as_ref().unwrap().view.clone();
            shell.close(a, w, cx);
            assert_eq!(shell.workspace.tab_of(a), None);
            assert_eq!(shell.workspace.active, Some(pane));
            assert_eq!(shell.pages.search.as_ref().unwrap().view, search);
            assert!(search.read(cx).input.focus_handle(cx).is_focused(w));
            assert_eq!(shell.workspace.project, "/work/vorkspace");
        })
        .unwrap();
}
#[test]
fn tab_lifecycle_closing_an_inactive_split_pane_keeps_search() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            let summary = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/another-project")
                .unwrap();
            let c = summary.id;
            shell.add(summary, cx);
            shell.open(a, w, cx);
            shell.workspace.split(c, SplitDir::Right);
            shell.open(b, w, cx);
            shell.open_app_search(w, cx);
            let pane = shell.workspace.active.unwrap();
            let search = shell.pages.search.as_ref().unwrap().view.clone();
            shell.close_pane(a, w, cx);
            assert_eq!(shell.workspace.active, Some(pane));
            assert_eq!(shell.workspace.tabs, [c, b, pane]);
            assert_eq!(shell.pages.search.as_ref().unwrap().view, search);
            assert!(search.read(cx).input.focus_handle(cx).is_focused(w));
            assert_eq!(shell.workspace.project, "/work/vorkspace");
        })
        .unwrap();
}
#[test]
fn tab_lifecycle_opening_a_conversation_replaces_the_blank_tab() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.sessions[&b].update(cx, |s, _| s.summary.has_messages = true);
            shell.close(a, w, cx);
            shell.close(b, w, cx);
            assert!(shell.workspace.active.is_none());
            // Only an explicit new task creates the replacement target.
            shell.create(Kind::Codex, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            let blank = shell.workspace.active.unwrap();
            assert_eq!(shell.workspace.tabs, [blank]);
            shell.open(b, w, cx);
            assert_eq!(shell.workspace.tabs, [b]);
            assert_eq!(shell.workspace.active, Some(b));
        })
        .unwrap();
}
#[test]
fn tab_lifecycle_close_prefers_the_right_neighbor_and_respects_close_others() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            let mut extra = Vec::new();
            for _ in 0..2 {
                let summary = locked(&shell.store)
                    .unwrap()
                    .create("codex", "/work/vorkspace")
                    .unwrap();
                extra.push(summary.id);
                shell.add(summary, cx);
                shell.open(*extra.last().unwrap(), w, cx);
            }
            let (c, d) = (extra[0], extra[1]);
            shell.open(c, w, cx);
            shell.close(c, w, cx);
            assert_eq!(shell.workspace.active, Some(d));
            shell.close(b, w, cx);
            assert_eq!(shell.workspace.active, Some(d));
            let before = shell.workspace.tabs.clone();
            shell.close(c, w, cx);
            shell.run_menu(MenuTarget::Tab(c), "others", None, w, cx);
            shell.run_menu(MenuTarget::Tab(d), "unknown", None, w, cx);
            assert_eq!(shell.workspace.tabs, before);
            assert_eq!(shell.workspace.active, Some(d));
            shell.run_menu(MenuTarget::Tab(a), "others", None, w, cx);
            assert_eq!(shell.workspace.tabs, [a]);
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(shell.workspace.project, "/work/another-project");
        })
        .unwrap();
}
#[test]
fn tab_lifecycle_project_switches_remember_the_last_focused_tab() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            let summary = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let c = summary.id;
            shell.add(summary, cx);
            shell.open(c, w, cx);
            shell.open(b, w, cx);
            shell.select_project("/work/another-project".into(), w, cx);
            assert_eq!(shell.workspace.active, Some(a));
            shell.select_project("/work/vorkspace".into(), w, cx);
            assert_eq!(shell.workspace.active, Some(b));
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let summaries: Vec<_> = shell
                .sessions
                .iter()
                .map(|(id, s)| (*id, s.read(cx).summary.cwd.clone()))
                .collect();
            let restored = Workspace::restore(Some(&saved), &summaries, "/work/vorkspace");
            assert_eq!(restored.project_focus["/work/vorkspace"], b);
            assert_eq!(restored.project_focus["/work/another-project"], a);
            assert_eq!(restored.active, Some(b));
        })
        .unwrap();
}
#[test]
fn tab_lifecycle_closing_a_file_only_tab_restores_the_adjacent_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "/work/vorkspace/README.md".into(),
                },
                w,
                cx,
            );
            let file_pane = shell.files.mounted[&b].clone();
            file_pane.update(cx, |r, cx| {
                r.state.chat_hidden = true;
                r.close_active(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.workspace.active, Some(a));
            assert!(!shell.files.mounted.contains_key(&b));
            let active = shell.workspace.active.unwrap();
            assert_eq!(
                shell.sessions[&active].read(cx).summary.cwd,
                "/work/another-project"
            );
        })
        .unwrap();
}
#[test]
fn projects_without_tabs_land_on_one_reusable_blank_session() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window(cx);
    let blank = |shell: &Shell, cx: &App| {
        let id = shell
            .workspace
            .active
            .expect("a project always has an active session");
        let summary = &shell.sessions[&id].read(cx).summary;
        assert_eq!(summary.cwd, "/work/empty");
        assert!(!summary.has_messages);
        id
    };
    window
        .update(cx, |shell, w, cx| {
            shell.share("/work/empty", cx);
            // Repeated selections before the async blank publishes must share one session.
            for _ in 0..5 {
                shell.select_project("/work/empty".into(), w, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    let first = window
        .update(cx, |shell, w, cx| {
            let id = blank(shell, cx);
            // Close its tab, leave, and come back: the same blank returns.
            shell.close(id, w, cx);
            shell.open(b, w, cx);
            shell.select_project("/work/empty".into(), w, cx);
            id
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(blank(shell, cx), first);
            assert_eq!(shell.workspace.project, "/work/empty");
            let saved = locked(&shell.store).unwrap().sessions().unwrap();
            assert_eq!(
                saved
                    .iter()
                    .filter(|session| session.cwd == "/work/empty")
                    .count(),
                1,
            );
            assert!(shell.workspace.tabs.contains(&first));
        })
        .unwrap();
}
#[test]
fn header_menu_switches_projects_from_its_picker() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    cx.update(|cx| {
        input::bind(cx);
        crate::popover::bind(cx);
    });
    let before = window
        .update(cx, |shell, w, cx| {
            let anchor = Anchor::Slot(shell.sidebar.project_anchor.clone());
            shell.open_menu(MenuTarget::Header, anchor, w, cx);
            shell.workspace.project.clone()
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "down enter");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert!(shell.menu.is_none());
            assert_ne!(shell.workspace.project, before);
        })
        .unwrap();
}
#[test]
fn sidebar_shortcut_keeps_working_after_hiding_focused_search() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    cx.update(|cx| {
        input::bind(cx);
        bind_keys(cx);
    });
    window
        .update(cx, |shell, w, cx| shell.focus_search(w, cx))
        .unwrap();
    cx.refresh().unwrap();
    let m = "cmd";
    for visible in [false, true, false, true] {
        cx.simulate_keystrokes(window.into(), &format!("{m}-b"));
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.project_rail_open, visible)
            })
            .unwrap();
    }
}

#[test]
fn explorer_shortcut_survives_hiding_a_focused_tree() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        bind_keys(cx);
    });
    window
        .update(cx, |shell, w, cx| {
            shell.show_explorer(w, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    let modifier = "cmd";
    for visible in [false, true, false, true] {
        cx.simulate_keystrokes(window.into(), &format!("{modifier}-shift-b"));
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.sidebar_visible, visible);
            })
            .unwrap();
    }
}
#[test]
fn a_session_title_is_readable_on_hover_even_when_its_tab_fits_a_close_button() {
    let cx = &mut vorkui::TestAppContext::new();
    let (win, _, id) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(win.into(), cx);
    let bounds = visual.debug_bounds(&format!("title-tab-{id}")).unwrap();
    assert!(bounds.size.width >= px(TAB_CLOSE_MIN_WIDTH));
    let center = visual.update(|w, _| w.logical_to_platform_bounds(bounds).center());
    visual.simulate_mouse_move(center, None, Default::default());
    visual.run_until_parked();
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    visual.run_until_parked();
    visual.refresh().unwrap();
    let tip = visual.debug_bounds("control-tooltip").unwrap();
    assert!(tip.size.width <= px(400.));
}

#[test]
fn title_tabs_draw_their_own_session_marks() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |session, cx| {
                session.set_running_for_test(true);
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            // One entity drawn in both the sidebar and the cached tab strip
            // only repaints along one path, freezing the tab's spinner.
            assert_ne!(
                shell.tab_marks[&a].entity_id(),
                shell.session_marks[&a].entity_id()
            );
            assert!(shell.tab_marks[&a].read(cx).state() == MarkState::Working);
        })
        .unwrap();
}
#[test]
fn resizing_project_rail_with_working_session_marks_keeps_cached_paint_valid() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::time::Duration;
    let (window, a, b) = window(cx);
    cx.update(|cx| {
        bind_keys(cx);
        crate::input::bind(cx);
    });
    window
        .update(cx, |shell, w, cx| {
            for id in [a, b] {
                shell.sessions[&id].update(cx, |session, cx| {
                    session.summary.cwd = "/work/vorkspace".into();
                    session.summary.has_messages = true;
                    cx.emit(SessionChanged::Loaded);
                });
            }
            shell.sessions[&a].update(cx, |session, cx| {
                session.set_running_for_test(true);
                cx.emit(SessionChanged::Loaded);
            });
            shell.focus_active(w, cx);
            shell.toggle_sidebar(w, cx);
            for _ in 0..30 {
                shell.workspace.tabs.extend([a, b]);
            }
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    let draw = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx);
        })
        .unwrap();
    };
    draw(cx);
    // Reusing the sidebar after an earlier sibling shrinks relocates its
    // text cache. A subsequent uncached slide must not replay old indices.
    window
        .update(cx, |shell, _, cx| {
            shell.workspace.tabs.truncate(2);
            shell.tabs_frame.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .unwrap();
    draw(cx);
    window
        .update(cx, |shell, w, cx| shell.toggle_sidebar(w, cx))
        .unwrap();
    draw(cx);
    for step in 0..20 {
        for _ in 0..5 {
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, w, cx| {
                w.simulate_next_frame(cx);
                w.draw(cx);
            })
            .unwrap();
        }
        window
            .update(cx, |shell, w, cx| {
                if step % 3 == 0 {
                    shell.toggle_sidebar(w, cx);
                }
                shell.toggle_project_rail(cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
}

#[test]
fn rail_and_task_panel_buttons_keep_window_bounds_for_single_and_double_clicks() {
    let cx = &mut vorkui::TestAppContext::new();
    // Keep the chat narrow enough for the Sessions panel to float.
    let (window, _, _) = window_with_explorer(cx);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(vorkui::size(px(1040.), px(800.)));
    window
        .update(cx, |shell, window, cx| {
            let manager = shell.bot_manager();
            manager.update(cx, |manager, cx| {
                manager.create_named(window, cx);
                manager.dismiss_settings(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let original = window.update(cx, |_, w, _| w.window_bounds()).unwrap();
    assert!(cx.debug_bounds("toggle-right-panel").is_none());
    let click = |cx: &mut vorkui::VisualTestContext, selector, click_count| {
        let position = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_mouse_move(position, None, Default::default());
        cx.run_until_parked();
        cx.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count,
            modifiers: Default::default(),
        });
        cx.simulate_event(vorkui::MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count,
            modifiers: Default::default(),
        });
        cx.run_until_parked();
        assert_eq!(
            window.update(cx, |_, w, _| w.window_bounds()).unwrap(),
            original
        );
    };
    for click_count in [1, 2, 1, 2] {
        let before = window
            .update(cx, |shell, _, _| shell.workspace.project_rail_open)
            .unwrap();
        click(cx, "toggle-sidebar", click_count);
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.project_rail_open, !before)
            })
            .unwrap();
    }
    for click_count in [1, 2] {
        let chat = cx.debug_bounds("bot-chat-transcript").unwrap();
        click(cx, "task-panel-toggle", click_count);
        assert!(cx.debug_bounds("task-panel").is_some());
        assert_eq!(cx.debug_bounds("bot-chat-transcript"), Some(chat));
        click(cx, "task-panel-toggle", click_count);
        assert!(cx.debug_bounds("task-panel").is_none());
        assert_eq!(cx.debug_bounds("bot-chat-transcript"), Some(chat));
    }
}

#[test]
fn toggling_explorer_leaves_the_open_file_mounted() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, active) = window(cx);
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        bind_keys(cx);
    });
    window
        .update(cx, |shell, w, cx| {
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "README.md".into(),
                },
                w,
                cx,
            );
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1500.), px(900.)));
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("sidebar-frame").is_none());
    window
        .read_with(visual, |shell, _| {
            assert!(!shell.workspace.sidebar_visible);
            assert!(shell.explorer.is_none());
            assert!(shell.files.mounted.contains_key(&active));
        })
        .unwrap();
    let toggle = visual.debug_bounds("toggle-explorer").unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    vorkspace_ui::clock::settle_animations(window, visual);
    let sidebar = visual.debug_bounds("sidebar-frame").unwrap();
    let tool = visual.debug_bounds("explorer-header").unwrap();
    let file_pane = visual.debug_bounds("file-tab-strip").unwrap();
    assert!(tool.right() <= sidebar.right());
    assert!(file_pane.left() >= sidebar.right());
    assert!(visual.debug_bounds("right-panel-frame").is_none());
    window
        .update(visual, |shell, _, _| {
            assert!(shell.workspace.sidebar_visible);
            assert!(shell.files.mounted.contains_key(&active));
        })
        .unwrap();
    let modifier = "cmd";
    for visible in [false, true, false, true] {
        visual.simulate_keystrokes(&format!("{modifier}-shift-b"));
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.sidebar_visible, visible);
                assert!(shell.files.mounted.contains_key(&active));
            })
            .unwrap();
    }
}
#[test]
fn crowded_tabs_fit_and_open_or_close_without_moving_the_new_tab_button() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window_with_explorer(cx);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(cx, |shell, _, cx| {
            for _ in 0..12 {
                shell.create(Kind::Codex, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    let strip = cx.debug_bounds("title-tab-strip").unwrap();
    // The left sidebar's header holds project tools, leaving a 6px gap
    // before the task panel's button.
    let sidebar = cx.debug_bounds("sidebar-frame").unwrap();
    let pane = cx.debug_bounds("main-pane-frame").unwrap();
    assert_eq!(sidebar.right(), pane.left());
    assert!(strip.left() >= pane.left());
    assert_eq!(
        strip.right(),
        pane.right() - px(6. + task_panel::BUTTON_ROOM)
    );
    let settled = cx.debug_bounds("new-tab").unwrap();
    assert!(settled.right() <= strip.right(), "every tab fits");
    let last = window
        .update(cx, |shell, _, cx| shell.visible_tabs(cx).last().copied())
        .unwrap()
        .unwrap();
    let last = cx
        .debug_bounds(Box::leak(format!("title-tab-{last}").into_boxed_str()))
        .unwrap();
    // The strip's 2px gap and the button's 2px margin, as when it has room.
    assert!(
        settled.left() - last.right() <= px(4.5),
        "a full strip keeps the usual gap before the new-tab button: {:?}",
        settled.left() - last.right()
    );
    let (selected, other) = window
        .update(cx, |shell, _, cx| {
            let tabs = shell.visible_tabs(cx);
            let selected = shell.workspace.active_tab().unwrap();
            let other = tabs.iter().copied().find(|id| *id != selected);
            (selected, other.unwrap())
        })
        .unwrap();
    let bounds = |cx: &mut vorkui::VisualTestContext, id: i64| {
        cx.debug_bounds(Box::leak(format!("title-tab-{id}").into_boxed_str()))
            .unwrap()
    };
    assert_eq!(
        bounds(cx, selected).size.width,
        px(SELECTED_TAB_MIN_WIDTH),
        "the selected tab shrinks only down to its floor"
    );
    assert!(bounds(cx, other).size.width < px(SELECTED_TAB_MIN_WIDTH));
    let close = |cx: &mut vorkui::VisualTestContext, id: i64| {
        cx.debug_bounds(Box::leak(format!("close-title-tab-{id}").into_boxed_str()))
    };
    assert!(close(cx, selected).is_some(), "the selected tab can close");
    if bounds(cx, other).size.width < px(TAB_CLOSE_MIN_WIDTH) {
        assert!(close(cx, other).is_none(), "a collapsed tab only selects");
    }
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.tabs.scroll.max_offset().x, px(0.), "nothing scrolls");
            shell.create(Kind::Codex, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!((cx.debug_bounds("new-tab").unwrap().left() - settled.left()).abs() < px(0.5));
    window
        .update(cx, |shell, w, cx| {
            let first = shell.visible_tabs(cx)[0];
            shell.close(first, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!((cx.debug_bounds("new-tab").unwrap().left() - settled.left()).abs() < px(0.5));
}
#[test]
fn titlebar_search_stays_between_toggles_as_the_rail_collapses() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let toggle = visual.debug_bounds("toggle-sidebar").unwrap();
    assert_eq!(toggle.left(), px(traffic_light_inset(1., false)));
    assert!(visual.debug_bounds("classic-project-rail").is_some());
    let search = visual.debug_bounds("titlebar-search").unwrap();
    let explorer = visual.debug_bounds("toggle-explorer").unwrap();
    assert_eq!(search.left(), toggle.right());
    assert_eq!(explorer.left(), search.right());
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds("toggle-sidebar").unwrap(), toggle);
    assert_eq!(
        visual
            .debug_bounds("classic-project-rail")
            .unwrap()
            .size
            .width,
        px(48.)
    );
    assert_eq!(visual.debug_bounds("titlebar-search").unwrap(), search);
    assert_eq!(visual.debug_bounds("toggle-explorer").unwrap(), explorer);
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.project_rail_open);
            assert!(!shell.workspace.sidebar_visible);
        })
        .unwrap();
    window
        .update(visual, |_, window, _| window.toggle_fullscreen())
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |_, window, _| window.refresh())
        .unwrap();
    visual.run_until_parked();
    assert_eq!(
        visual.debug_bounds("toggle-sidebar").unwrap().left(),
        px(NO_TRAFFIC_LIGHTS)
    );
    assert_eq!(
        visual.debug_bounds("toggle-explorer").unwrap().right(),
        px(NO_TRAFFIC_LIGHTS + 72.)
    );
}
#[test]
fn compact_rail_opens_the_global_session_browser_without_creating_a_blank_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, active) = window(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.toggle_project_rail(cx);
            assert!(!shell.workspace.project_rail_open);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("sidebar-navigation-Search").is_none());
    let search = visual.debug_bounds("titlebar-search").unwrap();
    let sessions = visual.debug_bounds("classic-compact-tasks").unwrap();
    assert!(search.bottom() <= sessions.top());
    // Project tools live in the sidebar; the icon rail has no tab buttons.
    assert!(
        visual
            .debug_bounds("classic-compact-tab-explorer")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("classic-compact-project-picker")
            .is_none()
    );
    visual.simulate_click(sessions.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.project_rail_open);
            assert_eq!(shell.workspace.project, "/work/vorkspace");
            assert!(shell.on_work_page(crate::workspace::AppPane::Sessions));
            assert!(shell.workspace.tab_of(active).is_some());
            assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), 2);
        })
        .unwrap();
    assert!(visual.debug_bounds("all-sessions").is_some());
}
#[test]
fn original_layout_keeps_project_rail_sidebar_and_workspace_independent() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::theme::configure(&vorkspace_ui::preferences::Preferences::default());
    let (window, a, b) = window_with_explorer(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1600.), px(1000.)));
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    visual
        .update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx);
        })
        .unwrap();
    window
        .update(visual, |_, window, _| {
            let marker = vorkui::render::backdrop_blur(24. * window.scale_factor());
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.effect == marker
                        && quad.corner_radii.top_left.0 == 7. * window.scale_factor()),
                "composer frosting keeps its blur and corner radius"
            );
        })
        .unwrap();
    let rail = visual.debug_bounds("classic-project-rail").unwrap();
    let sidebar = visual.debug_bounds("sidebar-frame").unwrap();
    let main = visual.debug_bounds("main-pane-frame").unwrap();
    let tabs = visual.debug_bounds("title-tab-strip").unwrap();
    assert_eq!(rail.left(), px(0.));
    assert_eq!(rail.size.width, px(200.));
    assert_eq!(sidebar.left(), rail.right());
    assert_eq!(
        sidebar.size.width,
        px(crate::file_tools::explorer::WIDTH_DEFAULT)
    );
    assert_eq!(main.left(), sidebar.right());
    let tasks = visual.debug_bounds("task-panel-frame").unwrap();
    assert_eq!(main.right(), px(1600.));
    assert_eq!(tasks.right(), px(1600.));
    assert_eq!(tasks.top(), px(TITLE_BAR_HEIGHT));
    assert_eq!(tasks.bottom(), rail.bottom());
    assert_eq!(rail.top(), px(0.));
    assert_eq!(sidebar.top(), px(0.));
    assert_eq!(main.top(), px(0.));
    assert_eq!(rail.size.height, px(1000.));
    assert_eq!(sidebar.size.height, rail.size.height);
    assert_eq!(main.size.height, rail.size.height);
    assert!(tabs.left() >= main.left());
    assert!(visual.debug_bounds("right-panel-frame").is_none());
    for selector in ["sidebar-project-button", "explorer-header"] {
        assert!(visual.debug_bounds(selector).is_some());
    }
    let session_entity = window
        .update(visual, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, cx| {
                session.input.update(cx, |input, cx| {
                    input.set_text("Keep this original-layout draft".into(), cx)
                });
            });
            shell.workspace.split(a, SplitDir::Right);
            shell.workspace.active = Some(b);
            shell.invalidate_chrome(cx);
            shell.publish_layout(cx);
            shell.sessions[&b].entity_id()
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    for rail_open in [false, true] {
        let toggle = visual.debug_bounds("toggle-sidebar").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        assert_eq!(rail.size.width, px(if rail_open { 200. } else { 48. }));
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(shell.workspace.project_rail_open, rail_open);
                assert!(shell.workspace.sidebar_visible);
                assert_eq!(shell.workspace.active, Some(b));
                assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, a]);
                assert_eq!(shell.sessions[&b].entity_id(), session_entity);
                assert_eq!(
                    shell.sessions[&b].read(cx).input.read(cx).content,
                    "Keep this original-layout draft"
                );
            })
            .unwrap();
    }
    for visible in [false, true] {
        window
            .update(visual, |shell, window, cx| shell.toggle_sidebar(window, cx))
            .unwrap();
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, visual);
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        let main = visual.debug_bounds("main-pane-frame").unwrap();
        assert_eq!(rail.size.width, px(200.));
        assert_eq!(
            main.left(),
            rail.right()
                + px(if visible {
                    crate::file_tools::explorer::WIDTH_DEFAULT
                } else {
                    0.
                })
        );
        assert_eq!(main.right(), px(1600.));
        // Split panes and the explorer together leave no room to dock it.
        assert!(
            visual
                .debug_bounds("task-panel-frame")
                .is_none_or(|tasks| tasks.right() == main.right())
        );
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(shell.workspace.sidebar_visible, visible);
                assert!(shell.workspace.project_rail_open);
                assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, a]);
                assert_eq!(
                    shell.sessions[&b].read(cx).input.read(cx).content,
                    "Keep this original-layout draft"
                );
                let saved = shell.latest_window_layout(cx);
                let summaries =
                    [a, b].map(|id| (id, shell.session_metadata(id, cx).summary.cwd.clone()));
                let restored = Workspace::restore(Some(&saved), &summaries, "/work/vorkspace");
                assert_eq!(
                    restored.project_rail_open,
                    shell.workspace.project_rail_open
                );
                assert!(!restored.sidebar_visible);
                assert_eq!(restored.layout(b).leaf_ids(), [b, a]);
            })
            .unwrap();
    }
}

#[test]
fn toggling_the_sidebar_after_its_cached_frames_does_not_replay_stale_paint() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window_with_explorer(cx);
    let draw = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx);
        })
        .unwrap();
    };
    // The sidebar's search records its paint behind a long tab strip.
    window
        .update(cx, |shell, _, cx| {
            for _ in 0..30 {
                shell.workspace.tabs.extend([a, b]);
            }
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    draw(cx);
    // The strip shrinks while the sidebar replays its cached frame.
    window
        .update(cx, |shell, _, cx| {
            shell.workspace.tabs.truncate(2);
            shell.tabs_frame.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .unwrap();
    draw(cx);
    // Sliding paints the sidebar uncached; its search must not replay
    // the indices it recorded two frames ago.
    window
        .update(cx, |shell, w, cx| shell.toggle_sidebar(w, cx))
        .unwrap();
    draw(cx);
    draw(cx);
}
#[test]
fn sidebar_transition_uses_executor_frames_and_retargets_without_jumping() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::time::Duration;
    let (window, _, _) = window_with_explorer(cx);
    let draw = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx);
        })
        .unwrap();
    };
    window
        .update(cx, |shell, w, cx| shell.toggle_sidebar(w, cx))
        .unwrap();
    draw(cx);
    window
        .update(cx, |shell, _, _| {
            assert!(shell.sidebar.slide.is_some());
            assert_eq!(shell.sidebar.fraction, 1.);
        })
        .unwrap();
    draw(cx);
    window
        .update(cx, |shell, _, _| assert_eq!(shell.sidebar.fraction, 1.))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(70));
    draw(cx);
    let middle = window
        .update(cx, |shell, w, cx| {
            let middle = shell.sidebar.fraction;
            assert!(middle > 0. && middle < 1.);
            shell.toggle_sidebar(w, cx);
            middle
        })
        .unwrap();
    draw(cx);
    window
        .update(cx, |shell, _, _| {
            // Retargeting recomputes the spring around a new target.
            assert!((shell.sidebar.fraction - middle).abs() < f32::EPSILON);
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    draw(cx);
    window
        .update(cx, |shell, _, _| {
            assert!(shell.sidebar.slide.is_none());
            assert_eq!(shell.sidebar.fraction, 1.);
        })
        .unwrap();
}

#[test]
fn main_pane_covers_a_fixed_sidebar_with_a_clipped_fade() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::time::Duration;
    let (window, _, active) = window_with_explorer(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&active].update(cx, |session, _| {
                session.summary.has_messages = true;
            });
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        w.simulate_next_frame(cx);
        w.draw(cx);
    })
    .unwrap();
    let row = window
        .update(cx, |shell, w, _| {
            w.painted_quads()
                .into_iter()
                .find(|q| {
                    // The Explorer's bottom divider travels with its clipped header.
                    q.border_widths.bottom.0 > 0.
                        && q.border_color.a == crate::panel_kit::stroke().a
                        && q.bounds.size.height.0 == PANE_HEADER_HEIGHT * w.scale_factor()
                        && q.bounds.left().0 >= shell.classic_rail_width() * w.scale_factor()
                        && q.bounds.right().0
                            <= (shell.classic_rail_width() + shell.workspace.right_panel_width)
                                * w.scale_factor()
                })
                .expect("the Explorer header has a painted divider")
                .bounds
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let toggle = visual.debug_bounds("toggle-sidebar").unwrap();
    for visible in [false, true] {
        window
            .update(visual, |shell, w, cx| {
                shell.toggle_sidebar(w, cx);
                assert_eq!(shell.workspace.sidebar_visible, visible);
            })
            .unwrap();
        let mut previous = if visible { 0. } else { 1. };
        for ms in [30, 65, 110, 170] {
            window
                .update(visual, |shell, _, cx| {
                    shell
                        .sidebar
                        .slide
                        .as_ref()
                        .unwrap()
                        .freeze_elapsed(Duration::from_millis(ms));
                    cx.notify();
                })
                .unwrap();
            visual
                .update_window(window.into(), |_, w, cx| {
                    w.simulate_next_frame(cx);
                    w.draw(cx);
                })
                .unwrap();
            let clip = visual.debug_bounds("sidebar-frame").unwrap();
            let content = visual.debug_bounds("sidebar-content").unwrap();
            let main = visual.debug_bounds("main-pane-frame").unwrap();
            assert_eq!(
                visual.debug_bounds("toggle-sidebar").unwrap().origin,
                toggle.origin
            );
            assert_eq!(content.left(), clip.left());
            assert!((clip.right() - main.left()).abs() < px(1.));
            window
                    .update(visual, |shell, w, _| {
                        let fraction = shell.sidebar.fraction;
                        assert!(if visible {
                            fraction > previous
                        } else {
                            fraction < previous
                        });
                        previous = fraction;
                        assert_eq!(content.size.width, px(shell.workspace.right_panel_width));
                        let quad = w.painted_quads().into_iter().find(|q| q.bounds == row);
                        if clip.right().as_f32() * w.scale_factor() <= row.left().0 {
                            assert!(quad.is_none(), "fully covered rows are culled");
                            return;
                        }
                        let quad = quad.expect("exposed sidebar row paints at its full size");
                        let alpha = quad.border_color.a;
                        assert!(
                            (alpha - crate::panel_kit::stroke().a * fraction).abs() < 0.0001,
                            "painted alpha {alpha} follows {fraction}"
                        );
                        // The main pane covers the sidebar from its right edge.
                        let clip_edge = clip.right().as_f32() * w.scale_factor();
                        assert!(
                            (quad.content_mask.bounds.right().0 - clip_edge).abs() < w.scale_factor(),
                            "row mask {:?} follows the inner sidebar clip edge {clip_edge} before main {main:?}",
                            quad.content_mask.bounds
                        );
                    })
                    .unwrap();
        }
        window
            .update(visual, |shell, _, cx| {
                shell
                    .sidebar
                    .slide
                    .as_ref()
                    .unwrap()
                    .elapsed(Duration::from_secs(1));
                cx.notify();
            })
            .unwrap();
        visual
            .update_window(window.into(), |_, w, cx| {
                w.simulate_next_frame(cx);
                w.draw(cx);
            })
            .unwrap();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.sidebar.slide.is_none());
                assert_eq!(shell.sidebar.fraction, if visible { 1. } else { 0. });
            })
            .unwrap();
    }
    // Reopening the sidebar reverses its closing motion without jumping its edge.
    window
        .update(visual, |shell, w, cx| {
            shell.toggle_sidebar(w, cx);
            shell
                .sidebar
                .slide
                .as_ref()
                .unwrap()
                .elapsed(Duration::from_millis(65));
            let before = shell
                .sidebar
                .slide
                .as_ref()
                .unwrap()
                .at(vorkspace_ui::clock::Instant::now())
                .0;
            shell.toggle_sidebar(w, cx);
            assert!(shell.workspace.sidebar_visible);
            let after = shell
                .sidebar
                .slide
                .as_ref()
                .unwrap()
                .at(vorkspace_ui::clock::Instant::now())
                .0;
            assert!((after - before).abs() < 0.01);
        })
        .unwrap();
    visual.executor().advance_clock(Duration::from_secs(1));
    visual
        .update_window(window.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx);
        })
        .unwrap();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.sidebar.slide.is_none());
            assert_eq!(shell.sidebar.fraction, 1.);
        })
        .unwrap();
}
#[test]
fn switching_session_in_current_tab_keeps_its_slot_and_selection_settled() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, first, current) = same_project_window(cx);
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        input::bind(cx);
        bind_keys(cx);
    });
    let next = window
        .update(cx, |shell, w, cx| {
            let mut summary = locked(&shell.store)
                .unwrap()
                .create("codex", &shell.workspace.project)
                .unwrap();
            summary.has_messages = true;
            summary.updated_at = 3;
            let next = summary.id;
            shell.add(summary, cx);
            for (id, updated_at) in [(first, 1), (current, 2)] {
                shell.sessions[&id].update(cx, |session, _| {
                    session.summary.has_messages = true;
                    session.summary.updated_at = updated_at;
                });
            }
            shell.open(current, w, cx);
            next
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let original_button = visual.debug_bounds("new-tab").unwrap();
    for (step, expected) in [(-1, next), (1, current), (-1, next), (1, current)] {
        window
            .update(visual, |shell, w, cx| {
                shell.step_session(step, true, w, cx);
                assert_eq!(shell.workspace.active, Some(expected));
                let tabs = shell.visible_tabs(cx);
                assert_eq!(tabs, [first, expected]);
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(visual.debug_bounds("new-tab").unwrap(), original_button);
    }
    // Also exercise the actual shortcuts from the focused composer.
    let modifier = "cmd";
    for (key, expected) in [("up", next), ("down", current)] {
        visual.simulate_keystrokes(&format!("{modifier}-{key}"));
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.active, Some(expected));
                assert_eq!(shell.workspace.tabs.len(), 2);
            })
            .unwrap();
    }
}

#[test]
fn tab_project_and_session_keys_follow_vorkspace() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    cx.update(|cx| {
        input::bind(cx);
        bind_keys(cx);
    });
    let m = "cmd";
    let active = |cx: &mut TestAppContext| {
        window
            .update(cx, |shell, _, _| shell.workspace.active)
            .unwrap()
    };
    let keys = |keys: String, cx: &mut TestAppContext| {
        cx.simulate_keystrokes(window.into(), &keys);
        cx.run_until_parked();
    };
    window
        .update(cx, |shell, w, cx| shell.focus_active(w, cx))
        .unwrap();
    // Tabs are [a, b]: slots, the last slot, and wrapping next/previous.
    keys(format!("{m}-1"), cx);
    assert_eq!(active(cx), Some(a));
    keys(format!("{m}-9"), cx);
    assert_eq!(active(cx), Some(b));
    keys(format!("{m}-}}"), cx);
    assert_eq!(active(cx), Some(a));
    keys(format!("{m}-shift-["), cx);
    assert_eq!(active(cx), Some(b));
    keys("ctrl-tab".into(), cx);
    assert_eq!(active(cx), Some(a));

    // An empty composer hands Cmd+Shift+Right to project navigation...
    let project = |cx: &mut TestAppContext| {
        window
            .update(cx, |shell, _, _| shell.workspace.project.clone())
            .unwrap()
    };
    let before = project(cx);
    keys(format!("{m}-shift-right"), cx);
    let after = project(cx);
    assert_ne!(after, before);
    // ...but with a draft it selects text, as in any field.
    window
        .update(cx, |shell, w, cx| {
            let id = shell.workspace.active.unwrap();
            let input = shell.sessions[&id].read(cx).input.clone();
            w.focus(&input.focus_handle(cx), cx);
            input.update(cx, |i, cx| i.replace_text_in_range(None, "draft", w, cx));
        })
        .unwrap();
    keys(format!("{m}-shift-right"), cx);
    assert_eq!(project(cx), after);

    // Close the other tabs, keeping the active one.
    keys(format!("{m}-alt-t"), cx);
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(
                shell.visible_tabs(cx),
                [shell.workspace.active_tab().unwrap()]
            );
        })
        .unwrap();
}
#[test]
fn desktop_database_sessions_load_and_copy_their_original_ids() {
    let cx = &mut vorkui::TestAppContext::new();
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store.create("codex", "/work/vorkspace").unwrap();
    let id = summary.id;
    store
        .write_rows(
            id,
            0,
            &[vorkspace_core::transcript::Row {
                role: "user".into(),
                text: "Existing desktop history".into(),
                first: true,
                sent_at: Some(123),
            }],
        )
        .unwrap();
    let summaries = store.sessions().unwrap();
    let mut state = Workspace::default();
    state.open(id);
    let saved = serde_json::to_string(&state).unwrap();
    let database = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    database,
                    summaries,
                    "/work/vorkspace".into(),
                    Some(saved),
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    cx.update(crate::popover::bind);
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.workspace.active, Some(id));
            let transcript = shell.sessions[&id].read(cx).transcript.read(cx);
            assert_eq!(transcript.source_rows()[0].text, "Existing desktop history");
            shell.open_menu(
                MenuTarget::Session(id),
                Anchor::Point(vorkui::point(px(40.), px(120.))),
                w,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    // Open the Copy task ID submenu and select the saved app ID.
    cx.simulate_keystrokes(window.into(), "down down right down enter");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| assert!(shell.menu.is_none()))
        .unwrap();
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied, Some(id.to_string()));
}
#[test]
fn typing_in_the_session_filter_matches_titles_without_case_and_keeps_session_state() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    window
        .update(cx, |shell, _, cx| {
            for (id, title) in [(a, "Alpha retained work"), (b, "Beta current work")] {
                shell.sessions[&id].update(cx, |session, cx| {
                    session.summary.title = title.into();
                    session.summary.has_messages = true;
                    cx.emit(SessionChanged::Loaded);
                });
            }
            shell.sessions[&b].update(cx, |session, cx| {
                session.input.update(cx, |input, cx| {
                    input.set_text("Keep the composer draft".into(), cx)
                })
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let identities = window
        .update(visual, |shell, _, _| {
            [
                shell.sessions[&a].entity_id(),
                shell.sessions[&b].entity_id(),
            ]
        })
        .unwrap();
    for (query, expected) in [
        ("aLpHa", vec![a]),
        ("bEtA", vec![b]),
        ("missing conversation", vec![]),
        ("", vec![b, a]),
    ] {
        window
            .update(visual, |shell, _, cx| {
                shell
                    .sidebar_search
                    .update(cx, |input, cx| input.set_text(query.into(), cx))
            })
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(shell.sidebar_session_ids(cx), expected, "query={query}");
                assert_eq!(shell.workspace.active, Some(b));
                assert_eq!(shell.sessions.len(), 2);
                assert_eq!(
                    [
                        shell.sessions[&a].entity_id(),
                        shell.sessions[&b].entity_id()
                    ],
                    identities
                );
                assert_eq!(
                    shell.sessions[&b].read(cx).input.read(cx).content,
                    "Keep the composer draft"
                );
            })
            .unwrap();
        for id in [a, b] {
            let selector = Box::leak(format!("rail-session-{id}").into_boxed_str());
            assert_eq!(
                visual.debug_bounds(selector).is_some(),
                expected.contains(&id),
                "query={query}, row={id}"
            );
        }
    }
}
#[test]
fn hovering_sidebar_navigation_does_not_rebuild_the_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, active) = window(cx);
    let root = window.root(cx).unwrap();
    let transcript = root.read_with(cx, |s, cx| s.sessions[&active].read(cx).transcript.clone());
    let before = transcript.read_with(cx, |t, _| t.render_passes);
    let search = vorkui::VisualTestContext::from_window(window.into(), cx)
        .debug_bounds("titlebar-search")
        .unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        w.simulate_mouse_move(search.center(), cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(transcript.read_with(cx, |t, _| t.render_passes), before);
}
#[test]
fn many_blank_tabs_fit_without_creating_sidebar_conversations() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            for _ in 0..18 {
                let summary = locked(&shell.store)
                    .unwrap()
                    .create("codex", "/work/vorkspace")
                    .unwrap();
                let id = summary.id;
                assert!(!summary.has_messages);
                shell.add(summary, cx);
                shell.workspace.open(id);
            }
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            // The tabs share the strip instead of scrolling it.
            assert_eq!(
                shell.tabs.scroll.max_offset().x,
                px(0.),
                "viewport {:?}, strip {:?}, children {}, first {:?}, last {:?}",
                w.viewport_size(),
                shell.tabs.scroll.bounds(),
                shell.tabs.scroll.children_count(),
                shell.tabs.scroll.bounds_for_item(0),
                shell
                    .tabs
                    .scroll
                    .bounds_for_item(shell.workspace.tabs.len() - 1)
            );
            let id = shell.workspace.active.unwrap();
            let anchor = Anchor::Point(vorkui::point(px(400.), px(30.)));
            shell.open_menu(MenuTarget::Tab(id), anchor, w, cx);
            // Even a final empty tab can close. No placeholder owns Home.
            for id in shell.workspace.tabs.clone() {
                shell.close(id, w, cx);
            }
            assert!(shell.workspace.tabs.is_empty());
            assert_eq!(shell.workspace.active, None);
        })
        .unwrap();
    cx.run_until_parked();
}
#[test]
fn stepping_to_another_project_does_not_replace_a_split_leaf() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.workspace.close(a);
            for (id, updated_at) in [(a, 10), (b, 20)] {
                shell.sessions[&id].update(cx, |session, _| {
                    session.summary.has_messages = true;
                    session.summary.updated_at = updated_at;
                });
            }
            let sibling = locked(&shell.store)
                .unwrap()
                .create("codex", &shell.workspace.project)
                .unwrap();
            let sibling_id = sibling.id;
            shell.add(sibling, cx);
            shell.workspace.split(sibling_id, SplitDir::Down);
            shell.open(b, w, cx);
            let layout = shell.workspace.layout(b);
            assert!(layout.is_split());
            assert_eq!(shell.sidebar_navigation_ids(cx), [b, a]);
            shell.step_session(1, true, w, cx);
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(shell.workspace.layout(b), layout);
            assert_ne!(shell.workspace.tab_of(a), shell.workspace.tab_of(b));
        })
        .unwrap();
}

pub(super) fn same_project_window(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    fixture_window(cx, 100, "/work/vorkspace")
}
#[test]
fn pane_limit_rejects_a_fourth_session_and_preserves_the_source() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    cx.update(bind_keys);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1500.), px(900.)));
    window
        .update(visual, |shell, w, cx| {
            shell.open(b, w, cx);
            let c = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let c_id = c.id;
            shell.add(c, cx);
            shell.workspace.split(c_id, SplitDir::Down);
            let d = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let d_id = d.id;
            shell.add(d, cx);
            shell.workspace.split(d_id, SplitDir::Down);
            shell.workspace.open(a);
            shell.workspace.open(d_id);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, w, cx| {
            let before = shell.workspace.clone();
            let target = shell.workspace.active.unwrap();
            assert!(!shell.placement_allowed(DragSource::Session(a), target, Edge::Bottom));
            shell.panes.drag = Some(PaneDrag {
                source: DragSource::Session(a),
                start: vorkui::point(px(0.), px(0.)),
                position: vorkui::point(px(0.), px(0.)),
                active: true,
                over: Some((target, Edge::Bottom)),
                insert: None,
                join: None,
            });
            shell.finish_pane_drag(w, cx);
            assert_eq!(shell.workspace.tabs, before.tabs);
            assert_eq!(shell.workspace.layout(b), before.layout(b));
            assert_eq!(shell.workspace.active, before.active);
            assert_eq!(shell.error.as_deref(), Some(PANE_LIMIT_MESSAGE));
            shell.split_session(SplitDir::Down, cx);
            assert_eq!(shell.workspace.open_sessions(), before.open_sessions());
            shell.error = None;
            shell.focus_active(w, cx);
        })
        .unwrap();
    visual.simulate_keystrokes("cmd-shift-d");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.layout(b).max_session_stack(|id| id >= 0), 3);
            assert_eq!(shell.error.as_deref(), Some(PANE_LIMIT_MESSAGE));
        })
        .unwrap();
}

#[test]
fn pane_limit_async_creation_rechecks_space_before_publication() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(session, w, cx);
            shell.window.viewport_width = 1800.;
            shell.panes.viewport.set(Some(Bounds::new(
                vorkui::point(px(0.), px(0.)),
                vorkui::size(px(1200.), px(800.)),
            )));
            let layout = shell.workspace.layout(session);
            assert!(shell.pane_layout_allowed(
                &layout,
                &layout.split_pane(session, SplitDir::Right, i64::MAX)
            ));
            let summary = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let revision = shell.navigation_revision;
            // Exercise the actual foreground continuation with a new size.
            shell.panes.viewport.set(Some(Bounds::new(
                vorkui::point(px(0.), px(0.)),
                vorkui::size(px(500.), px(800.)),
            )));
            shell.finish_split_creation(summary, (Some(session), revision, SplitDir::Right), w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let new = shell.workspace.active.unwrap();
            assert_ne!(new, session);
            assert_eq!(shell.workspace.tab_of(new), Some(new));
            assert_eq!(shell.workspace.layout(session).leaf_ids(), [session]);
            assert_eq!(shell.error.as_deref(), Some(PANE_LIMIT_MESSAGE));
            assert!(shell.has_session(new, cx));
        })
        .unwrap();
}

#[test]
fn pane_limit_rejected_chat_drop_keeps_attached_file() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("draft.txt");
    std::fs::write(&path, "original").unwrap();
    let (window, _, target) = window(cx);
    let source = window
        .update(cx, |shell, w, cx| {
            shell.open(target, w, cx);
            for _ in 0..2 {
                let summary = locked(&shell.store)
                    .unwrap()
                    .create("codex", "/work/vorkspace")
                    .unwrap();
                let id = summary.id;
                shell.add(summary, cx);
                shell.workspace.split(id, SplitDir::Down);
            }
            let summary = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let source = summary.id;
            shell.add(summary, cx);
            shell.workspace.split(source, SplitDir::Right);
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: directory.path().to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
            source
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, cx| {
            let file_pane = shell.files.mounted[&source].clone();
            let editor = file_pane.read(cx).active_editor().unwrap();
            let input = editor.read(cx).input.clone();
            input.update(cx, |input, cx| input.select_range(2..6, cx));
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, w, cx| {
            let file_pane = shell.files.mounted[&source].clone();
            let editor = file_pane.read(cx).active_editor().unwrap();
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 2..6);
            let before = shell.workspace.layout(target);
            assert!(!shell.placement_allowed(DragSource::Pane(source), target, Edge::Bottom));
            shell.panes.drag = Some(PaneDrag {
                source: DragSource::Pane(source),
                start: vorkui::point(px(0.), px(0.)),
                position: vorkui::point(px(0.), px(0.)),
                active: true,
                over: Some((target, Edge::Bottom)),
                insert: None,
                join: None,
            });
            shell.finish_pane_drag(w, cx);
            assert_eq!(shell.workspace.layout(target), before);
            assert!(shell.workspace.file_owners.is_empty());
            assert_eq!(shell.files.mounted[&source], file_pane);
            assert_eq!(file_pane.read(cx).active_editor().unwrap(), editor);
            assert_eq!(editor.read(cx).input.read(cx).selection_range(), 2..6);
        })
        .unwrap();
}

#[test]
fn pane_limit_overfull_layout_retains_and_reveals_all_panes() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(800.)));
    let ids = window
        .update(visual, |shell, w, cx| {
            shell.open(b, w, cx);
            let mut ids = vec![b];
            for _ in 0..4 {
                let summary = locked(&shell.store)
                    .unwrap()
                    .create("codex", "/work/vorkspace")
                    .unwrap();
                let id = summary.id;
                shell.add(summary, cx);
                shell.workspace.split(id, SplitDir::Down);
                ids.push(id);
            }
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let sessions = shell
                .directory
                .summaries()
                .map(|summary| (summary.id, summary.cwd.clone()))
                .collect::<Vec<_>>();
            shell.workspace = Workspace::restore(Some(&saved), &sessions, "/work/vorkspace");
            cx.notify();
            ids
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("pane-scroll-down").is_some());
    assert!(visual.debug_bounds("pane-scroll-up").is_some());
    window
        .update(visual, |shell, w, cx| shell.open(ids[0], w, cx))
        .unwrap();
    visual.run_until_parked();
    let top_offset = window
        .update(visual, |shell, _, _| shell.panes.scroll.offset().y)
        .unwrap();
    let down = visual.debug_bounds("pane-scroll-down").unwrap().center();
    visual.simulate_click(down, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.panes.scroll.offset().y < top_offset)
        })
        .unwrap();
    window
        .update(visual, |shell, w, cx| {
            shell.open(*ids.last().unwrap(), w, cx)
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.panes.scroll.offset().y < top_offset);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), ids);
        })
        .unwrap();
}
#[test]
fn pane_limit_width_changes_with_window_and_preserves_horizontal_overflow() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1800.), px(800.)));
    window
        .update(visual, |shell, w, cx| shell.open(b, w, cx))
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.pane_available_width() >= 840.);
            assert!(shell.placement_allowed(DragSource::Session(a), b, Edge::Right));
        })
        .unwrap();
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.place(a, b, Edge::Right);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let before = window
        .update(visual, |shell, _, _| shell.workspace.layout(b))
        .unwrap();
    visual.simulate_resize(vorkui::size(px(700.), px(800.)));
    visual.run_until_parked();
    visual.refresh().unwrap();
    visual.run_until_parked();
    let geometry = window
        .update(visual, |shell, _, _| {
            (
                shell.panes.viewport.get(),
                shell.panes.bounds.get(),
                shell.workspace.layout(b),
                shell.workspace.active,
            )
        })
        .unwrap();
    assert!(
        visual.debug_bounds("pane-scroll-left").is_some(),
        "{geometry:?}"
    );
    assert!(visual.debug_bounds("pane-scroll-right").is_some());
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.layout(b), before);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, a]);
            let viewport = shell.panes.viewport.get().unwrap().size.width.as_f32();
            let canvas = shell.panes.bounds.get().unwrap().size.width.as_f32();
            assert!(
                canvas > viewport,
                "the other pane remains reachable by scrolling"
            );
            assert!(
                (canvas / 2. - viewport.min(MIN_CHAT_WIDTH)).abs() < 1.,
                "an even split fits one pane within the narrow viewport"
            );
            assert!(!shell.placement_allowed(DragSource::Session(i64::MAX), a, Edge::Right));
            assert!(shell.placement_allowed(DragSource::Session(i64::MAX), a, Edge::Bottom));
        })
        .unwrap();
}
#[test]
#[ignore = "Requires Metal and VORKSPACE_PANE_CAPTURE_DIR"]
fn pane_limit_native_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_PANE_CAPTURE_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let store = Arc::new(Mutex::new(
        Store::test(std::path::Path::new(":memory:")).unwrap(),
    ));
    let sessions: Vec<_> = (0..5)
            .map(|_| {
                let mut store = locked(&store).unwrap();
                let mut session = store.create("codex", "/work/pane-fixture").unwrap();
                store.write_rows(session.id, 0, &[
                    vorkspace_core::transcript::Row { role: "user".into(), text: "Please review this change and explain what happens when the window gets smaller.".into(), first: true, sent_at: None },
                    vorkspace_core::transcript::Row { role: "assistant".into(), text: "The panes retain their sessions. You can use the arrows below to reach any pane outside the visible area.".into(), first: true, sent_at: None },
                ]).unwrap();
                session.has_messages = true;
                session
            })
            .collect();
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    for (name, dir, count, viewport) in [
        ("two-wide", SplitDir::Right, 2, (1500., 900.)),
        (
            "restored-horizontal-overflow",
            SplitDir::Right,
            5,
            (1200., 800.),
        ),
        (
            "restored-vertical-overflow",
            SplitDir::Down,
            5,
            (1200., 800.),
        ),
    ] {
        let mut state = Workspace::default();
        state.add_project("/work/pane-fixture");
        state.project = "/work/pane-fixture".into();
        state.open(sessions[0].id);
        for session in sessions.iter().take(count).skip(1) {
            state.split(session.id, dir);
        }
        let saved = serde_json::to_string(&state).unwrap();
        let store = store.clone();
        let summaries = sessions.clone();
        let window = cx
            .open_window(vorkui::size(px(viewport.0), px(viewport.1)), |_, cx| {
                cx.new_entity(|cx| {
                    Shell::new(
                        store,
                        summaries,
                        "/work/pane-fixture".into(),
                        Some(saved),
                        cx,
                    )
                })
            })
            .unwrap();
        cx.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, &mut cx);
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
#[test]
fn selected_file_reference_preserves_the_live_draft_and_requests_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, active) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&active].update(cx, |chat, cx| {
                chat.input.update(cx, |input, cx| {
                    input.set_text("Existing draft\n".into(), cx)
                });
            });
            shell
                .add_to_chat(active, "@src/main.rs (lines 2-4)", cx)
                .unwrap();
            let chat = shell.sessions[&active].read(cx);
            assert_eq!(
                chat.input.read(cx).content,
                "Existing draft\n\n@src/main.rs (lines 2-4)\n\n"
            );
            assert_eq!(shell.pending_composer_focus, Some(active));
        })
        .unwrap();
}
pub(crate) fn window(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    window_with_scale(cx, 100)
}

pub(super) fn window_with_explorer(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| shell.toggle_sidebar(w, cx))
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, cx);
    (window, a, b)
}

#[test]
fn escape_closes_shared_file_search_before_stopping_a_turn() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(bind_keys);
    let (window, _, id) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, window, cx| {
            let chat = shell.sessions[&id].clone();
            chat.update(cx, |chat, cx| {
                chat.set_running_for_test(true);
                window.focus(&chat.input.read(cx).focus_handle(cx), cx);
                cx.notify();
            });
        })
        .unwrap();
    visual.simulate_keystrokes("cmd-shift-f");
    visual.run_until_parked();
    assert!(visual.debug_bounds("app-search").is_some());
    assert!(visual.debug_bounds("search-file-controls").is_some());
    window
        .update(visual, |shell, window, cx| {
            let input = &shell.sessions[&id].read(cx).input;
            window.focus(&input.read(cx).focus_handle(cx), cx);
        })
        .unwrap();
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("app-search").is_none());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.sessions[&id].read(cx).responding());
        })
        .unwrap();
}
pub(super) fn window_with_scale(
    cx: &mut TestAppContext,
    scale: u32,
) -> (WindowHandle<Shell>, i64, i64) {
    fixture_window(cx, scale, "/work/another-project")
}

pub(super) fn fixture_window(
    cx: &mut TestAppContext,
    scale: u32,
    first_project: &str,
) -> (WindowHandle<Shell>, i64, i64) {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut a = store.create("codex", first_project).unwrap();
    let mut b = store.create("claude", "/work/vorkspace").unwrap();
    store
        .write_rows(
            a.id,
            0,
            &[vorkspace_core::transcript::Row {
                role: "assistant".into(),
                text: "History loaded when the adjacent tab becomes active".into(),
                first: true,
                sent_at: None,
            }],
        )
        .unwrap();
    a.has_messages = true;
    let conn = rusqlite::Connection::open(store.database_path()).unwrap();
    for (session, time) in [(&mut a, 1_000), (&mut b, 2_000)] {
        session.updated_at = time;
        conn.execute(
            "UPDATE sessions SET updated_at=?2 WHERE id=?1",
            rusqlite::params![session.id, i64::try_from(time).unwrap()],
        )
        .unwrap();
    }
    let ids = (a.id, b.id);
    let mut state = Workspace::default();
    state.preferences.ui_scale = scale;
    state.add_project("/work/another-project");
    state.add_project("/work/vorkspace");
    state.open(a.id);
    state.open(b.id);
    let saved = serde_json::to_string(&state).unwrap();
    let store = Arc::new(Mutex::new(store));
    crate::workspace::FIXTURE_FOLDERS.with_borrow_mut(|all| {
        let temp = std::env::temp_dir();
        *all = vec![
            temp.canonicalize().unwrap(),
            temp,
            "/tmp".into(),
            "/missing".into(),
        ];
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut shell =
                    Shell::new(store, vec![b, a], "/work/vorkspace".into(), Some(saved), cx);
                // This shared fixture intentionally exposes both entities to
                // interaction tests; production restoration stays lazy.
                shell.ensure_session(ids.0, cx);
                shell
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    (window, ids.0, ids.1)
}
#[test]
fn skill_rows_accept_pointer_clicks_in_a_scaled_window_and_keep_the_draft_focused() {
    use vorkspace_core::provider::Kind;
    let cx = &mut TestAppContext::new();
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, codex, claude) = window_with_scale(cx, 80);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|w, _| w.activate_window());
    visual.simulate_resize(vorkui::size(px(850.), px(610.)));
    for (id, provider, draft, expected) in [
        (codex, Kind::Codex, "Use $code", "Use $code-review "),
        (claude, Kind::Claude, "/code", "/code-review "),
    ] {
        window
            .update(visual, |shell, w, cx| shell.open(id, w, cx))
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, w, cx| {
                shell.sessions[&id].clone().update(cx, |view, cx| {
                    view.sample_commands(provider, cx);
                    view.input
                        .update(cx, |input, cx| input.set_text(draft.into(), cx));
                    w.focus(&view.input.focus_handle(cx), cx);
                });
            })
            .unwrap();
        visual.run_until_parked();
        visual.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx);
            assert!((w.ui_scale() - 0.8).abs() < f32::EPSILON);
        });
        visual.run_until_parked();
        let row = visual
            .debug_bounds("completion-row-0")
            .expect("first suggestion");
        let composer = visual.debug_bounds("composer-box").unwrap();
        assert!(row.top() >= px(0.) && row.bottom() <= composer.top());
        let center = visual.update(|w, _| w.logical_to_platform_bounds(row).center());
        visual.simulate_click(center, Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, w, cx| {
                let input = &shell.sessions[&id].read(cx).input;
                assert_eq!(input.read(cx).content, expected);
                assert!(input.focus_handle(cx).is_focused(w));
            })
            .unwrap();
        assert!(visual.debug_bounds("completion-row-0").is_none());
    }
}

#[test]
fn compact_file_switches_surfaces_without_changing_the_draft_or_split() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        bind_keys(cx);
        file_viewer::bind(cx);
    });
    let (window, other, id) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1500.), px(850.)));
    visual.run_until_parked();
    let ratio = window
        .update(visual, |shell, w, cx| {
            shell.set_sidebar_visible(true);
            shell.open(id, w, cx);
            let input = shell.sessions[&id].read(cx).input.clone();
            input.update(cx, |input, cx| input.set_text("Keep my draft".into(), cx));
            shell.sessions[&id].update(cx, |chat, _| chat.set_running_for_test(true));
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "/work/vorkspace/README.md".into(),
                },
                w,
                cx,
            );
            shell.files.mounted[&id].read(cx).state.ratio
        })
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    visual.simulate_resize(vorkui::size(px(600.), px(680.)));
    vorkspace_ui::clock::settle_animations(window, visual);
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let chat = visual.debug_bounds("compact-file-Chat").unwrap().center();
    visual.simulate_click(chat, Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("composer-box").unwrap().size.height > px(20.));
    window
        .update(visual, |shell, w, cx| {
            assert!(!shell.files.focused);
            assert!(shell.sessions[&id].read(cx).responding());
            let input = shell.sessions[&id].read(cx).input.read(cx);
            assert_eq!(input.content, "Keep my draft");
            assert!(input.focus_handle(cx).is_focused(w));
        })
        .unwrap();
    let file_pane = visual.debug_bounds("compact-file-File").unwrap().center();
    visual.simulate_click(file_pane, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, w, cx| {
            shell.open_title_tab(&other, w, cx);
            assert_eq!(shell.workspace.active_tab(), Some(other));
            assert!(shell.tab_file_focused(id));
            shell.open_title_tab(&id, w, cx);
            assert_eq!(shell.workspace.active_tab(), Some(id));
            assert!(shell.files.focused);
        })
        .unwrap();
    visual.simulate_resize(vorkui::size(px(1500.), px(850.)));
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("compact-file-switcher").is_none());
    assert!(visual.debug_bounds("file-frame").is_some());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.files.focused);
            assert_eq!(shell.files.mounted[&id].read(cx).state.ratio, ratio);
            assert!(!shell.files.mounted[&id].read(cx).state.chat_hidden);
        })
        .unwrap();
}

#[test]
fn compact_title_strip_keeps_every_open_tab_in_the_switcher() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(750.), px(680.)));
    window
        .update(visual, |shell, _, cx| {
            for _ in 0..12 {
                shell.create(Kind::Codex, cx);
            }
        })
        .unwrap();
    visual.run_until_parked();
    let (tabs, active) = window
        .update(visual, |shell, _, cx| {
            (
                shell.visible_tabs(cx),
                shell.workspace.active_tab().unwrap(),
            )
        })
        .unwrap();
    let bounds = |visual: &mut vorkui::VisualTestContext, tab: &TabId| {
        let selector = format!("title-tab-{}", tab);
        visual.debug_bounds(Box::leak(selector.into_boxed_str()))
    };
    assert!(tabs.len() > 10);
    assert!(bounds(visual, &active).unwrap().size.width >= px(112.));
    for tab in tabs.iter().filter(|tab| **tab != active) {
        assert!(bounds(visual, tab).is_none());
    }
    let menu = visual.debug_bounds("open-title-tabs").unwrap().center();
    visual.simulate_click(menu, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(shell.menu.as_ref().is_some_and(
                |menu| matches!(&menu.target, MenuTarget::Tabs(listed) if *listed == tabs)
            ));
        })
        .unwrap();
}

#[test]
fn tab_delete_confirms_and_targets_the_original_session() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window.update(cx, |shell, w, cx| {
            shell.open(a, w, cx);
            let (_, items, _, _) = shell.menu_items(&MenuTarget::Tab(a), &mut Vec::new(), w, cx);
            assert!(items.iter().any(|item| matches!(item, MenuItem::Action(action) if action.id == "delete" && !action.disabled && action.danger)));
            shell.run_menu(MenuTarget::Tab(a), "delete", None, w, cx);
            shell.open(b, w, cx);
        }).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert!(shell.has_session(a, cx));
            shell.open(a, w, cx);
            shell.run_menu(MenuTarget::Tab(a), "delete", None, w, cx);
            shell.open(b, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(!shell.has_session(a, cx));
            assert!(shell.has_session(b, cx));
            assert!(
                !locked(&shell.store)
                    .unwrap()
                    .sessions()
                    .unwrap()
                    .iter()
                    .any(|s| s.id == a)
            );
        })
        .unwrap();
}
#[test]
fn sidebar_and_file_surfaces_keep_their_width_during_motion() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::time::Duration;
    let (window, _, id) = window_with_explorer(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(id, w, cx);
            shell.set_sidebar_visible(false);
        })
        .unwrap();
    for ms in [30, 65, 110, 170] {
        window
            .update(cx, |shell, _, cx| {
                shell
                    .sidebar
                    .slide
                    .as_ref()
                    .unwrap()
                    .freeze_elapsed(Duration::from_millis(ms));
                cx.notify();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx);
        })
        .unwrap();
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        let clip = visual.debug_bounds("sidebar-frame").unwrap();
        let content = visual.debug_bounds("sidebar-content").unwrap();
        assert!((content.left() - clip.left()).abs() < px(2.));
        let full = window
            .update(visual, |shell, _, _| shell.workspace.right_panel_width)
            .unwrap();
        assert!((content.size.width - px(full)).abs() < px(1.));
        assert!(content.size.width > clip.size.width);
    }
    window
        .update(cx, |shell, w, cx| {
            shell
                .sidebar
                .slide
                .as_ref()
                .unwrap()
                .elapsed(Duration::from_secs(1));
            shell.open(id, w, cx);
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "/work/vorkspace/README.md".into(),
                },
                w,
                cx,
            );
            shell
                .files
                .slide
                .as_ref()
                .unwrap()
                .1
                .freeze_elapsed(Duration::ZERO);
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    })
    .unwrap();
    let mut settled_width = None;
    for ms in [30, 65, 110, 170] {
        window
            .update(cx, |shell, _, cx| {
                shell
                    .files
                    .slide
                    .as_ref()
                    .unwrap()
                    .1
                    .freeze_elapsed(Duration::from_millis(ms));
                cx.notify();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx);
        })
        .unwrap();
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        let clip = visual.debug_bounds("file-frame").unwrap();
        let content = visual.debug_bounds("file-content").unwrap();
        assert!((content.left() - clip.left()).abs() < px(2.));
        let expected = *settled_width.get_or_insert(content.size.width);
        assert!((content.size.width - expected).abs() < px(1.));
        assert!(content.size.width > clip.size.width);
    }
    window
        .update(cx, |shell, _, _| {
            let late = Duration::from_secs(2);
            if let Some(slide) = &shell.sidebar.slide {
                slide.elapsed(late);
            }
            if let Some((_, slide, _)) = &shell.files.slide {
                slide.elapsed(late);
            }
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    })
    .unwrap();
    window
        .update(cx, |shell, _, _| {
            assert!(shell.sidebar.slide.is_none());
            assert!(shell.files.slide.is_none());
        })
        .unwrap();
}

#[test]
#[ignore = "Manual CoreText CPU frame-cost measurement; opens no native window"]
fn pane_motion_frame_cost_with_long_history() {
    let cx = &mut vorkui::TestAppContext::new();
    // Animation time is frozen per sample. Measure each draw in real time.
    use std::time::{Duration, Instant};
    let (window, _, id) = window(cx);
    let transcript = window.update(cx, |shell, w, cx| {
            shell.open(id, w, cx);
            let session = shell.sessions[&id].clone();
            session.update(cx, |session, cx| {
                session.summary.has_messages = true;
                let mut history = vorkspace_core::transcript::Transcript::default();
                for _ in 0..10_000 {
                    history.begin("assistant");
                    history.append("A conversation with enough text to wrap while its pane changes width.\nA second line of native text.");
                }
                session.transcript.update(cx, |view, cx| view.patch(0, history.rows, cx));
                cx.notify();
                session.transcript.clone()
            })
        }).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    })
    .unwrap();
    let mut frames = Vec::new();
    let mut rendered_frames = 0;
    for opening in [true, false] {
        window
            .update(cx, |shell, w, cx| shell.toggle_sidebar(w, cx))
            .unwrap();
        for frame in 1..=40 {
            let root = window.root(cx).unwrap();
            let before = root.read_with(cx, |shell, _| shell.window.render_passes);
            let start = Instant::now();
            window
                .update(cx, |shell, window, cx| {
                    if let Some(slide) = &shell.sidebar.slide {
                        slide.freeze_elapsed(Duration::from_secs_f32(frame as f32 / 120.));
                    }
                    // Deliver animation invalidations before drawing. Doing
                    // this inside the explicit draw leaves queued notify
                    // effects that cause a second render after that draw.
                    window.simulate_next_frame(cx);
                    cx.notify();
                })
                .unwrap();
            if root.read_with(cx, |shell, _| shell.window.render_passes) == before {
                cx.update_window(window.into(), |_, window, cx| {
                    window.draw(cx);
                })
                .unwrap();
            }
            let rendered = root.read_with(cx, |shell, _| shell.window.render_passes) - before;
            // The workspace sidebar keeps the current composer focus.
            // Each controlled animation sample must draw exactly once,
            // including the frame that completes the transition.
            assert_eq!(rendered, 1, "opening={opening}, sample={frame}");
            rendered_frames += rendered;
            frames.push(start.elapsed().as_secs_f64() * 1000.);
            let rendered = transcript.read_with(cx, |view, _| view.rendered);
            assert!(
                rendered > 0 && rendered < 100,
                "expected visible history work, got {rendered}"
            );
        }
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.sidebar_visible, opening)
            })
            .unwrap();
    }
    frames.sort_by(f64::total_cmp);
    eprintln!(
        "CoreText, 10,000 messages, {} simulated 120Hz samples / {rendered_frames} rendered frames: elapsed p50={:.2}ms p95={:.2}ms max={:.2}ms (workspace sidebar motion; excludes presentation/GPU)",
        frames.len(),
        frames[frames.len() / 2],
        frames[frames.len() * 95 / 100],
        frames.last().unwrap()
    );
}

#[test]
fn closing_a_read_only_file_keeps_disk_contents() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file.rs");
    std::fs::write(&path, "fn main() {}\n").unwrap();
    let (window, _, id) = window(cx);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(id, w, cx);
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: directory.path().to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                },
                w,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, w, cx| {
            let pane = shell.files.mounted[&id].clone();
            pane.update(cx, |pane, cx| {
                pane.navigate_file(1, 4, cx);
                let viewer = pane.active_editor().unwrap();
                let input = viewer.read(cx).input.clone();
                input.update(cx, |i, cx| i.replace_text_in_range(None, " edited", w, cx));
                pane.close_active(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn main() {}\n");
    window
        .update(cx, |shell, _, _| {
            assert!(!shell.files.mounted.contains_key(&id))
        })
        .unwrap();
}

#[test]
fn native_workspace_menu_retains_its_root_fallback_for_a_retired_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(crate::app_menu::init);
    let (window, _, _) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let before = window
        .read_with(visual, |shell, _| shell.workspace.sidebar_visible)
        .unwrap();
    visual.deactivate_window();
    assert!(
        !window
            .read_with(visual, |shell, _| shell.window.active)
            .unwrap()
    );
    window
        .update(visual, |shell, window, cx| {
            let retired = cx.focus_handle();
            window.focus(&retired, cx);
            assert!(!window.is_action_available_in(&ToggleRightPanel, &retired));
            assert!(window.is_action_available_in(&ToggleRightPanel, &shell.menu_focus()));
        })
        .unwrap();
    visual.cx.update(|cx| cx.dispatch_action(&ToggleRightPanel));
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert!(
                shell.window.active,
                "returning through a menu must resume the shell"
            );
            assert_eq!(shell.workspace.sidebar_visible, !before);
        })
        .unwrap();
}

#[test]
fn native_find_menu_uses_retained_viewer_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        crate::app_menu::init(cx);
        crate::file_tools::file_viewer::bind(cx);
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("menu.json");
    let source = "{\"emoji\":\"🙂\",\"items\":[1,2]}";
    std::fs::write(&path, source).unwrap();
    let (window, _, id) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, window, cx| {
            shell.open(id, window, cx);
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: directory.path().to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                },
                window,
                cx,
            );
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let editor = window
        .update(visual, |shell, window, cx| {
            let editor = shell.files.mounted[&id].read(cx).active_editor().unwrap();
            let input = &editor.read(cx).input;
            assert_eq!(input.read(cx).content.as_str(), source);
            let focus = input.read(cx).focus_handle(cx);
            assert!(window.is_action_available_in(&crate::file_tools::file_viewer::Find, &focus));
            window.focus(&focus, cx);
            editor
        })
        .unwrap();
    visual.deactivate_window();
    visual.cx.update(|cx| {
        assert!(cx.active_window().is_none());
        cx.dispatch_action(&crate::file_tools::file_viewer::Find);
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("file-find-status").is_some());
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("file-find-status").is_none());
    editor.read_with(visual, |editor, cx| {
        assert_eq!(editor.input.read(cx).content.as_str(), source)
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn panes_share_a_spot_by_their_titles_and_leave_it_again() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = same_project_window(cx);
    cx.update(|cx| {
        bind_keys(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(vorkui::size(px(1700.), px(900.)));
    window
        .update(cx, |shell, w, cx| {
            shell.workspace.place(a, b, Edge::Right);
            shell.open(a, w, cx);
        })
        .unwrap();
    let settle = |cx: &mut vorkui::VisualTestContext| {
        cx.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, cx);
        cx.refresh().unwrap();
        cx.run_until_parked();
    };
    settle(cx);
    let at = |cx: &mut vorkui::VisualTestContext, name: String| {
        cx.debug_bounds(Box::leak(name.into_boxed_str()))
    };
    // Only the pane without focus is dimmed.
    assert!(at(cx, format!("pane-dim-{a}")).is_none());
    assert!(at(cx, format!("pane-dim-{b}")).is_some());

    let drag = |cx: &mut vorkui::VisualTestContext, from, to| {
        cx.simulate_mouse_down(from, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(to, MouseButton::Left, Default::default());
        cx.run_until_parked();
    };
    let grip = at(cx, format!("drag-session-pane-{a}")).unwrap().center();
    let title = at(cx, format!("split-header-{b}")).unwrap().center();
    drag(cx, grip, title);
    assert!(at(cx, "join-hint".into()).is_some());
    cx.simulate_mouse_up(title, MouseButton::Left, Default::default());
    settle(cx);
    let tab = window
        .update(cx, |shell, _, _| {
            let tab = shell.workspace.tab_of(b).unwrap();
            assert_eq!(shell.workspace.layout(tab).spot_tabs(b), [b, a]);
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(shell.shown_panes_for_test(), [a]);
            tab
        })
        .unwrap();

    // Its neighbour's title shows it again. A small slip there moves nothing.
    let other = at(cx, format!("spot-title-{b}")).unwrap().center();
    drag(cx, other, other + vorkui::point(px(9.), px(0.)));
    cx.simulate_mouse_up(other, MouseButton::Left, Default::default());
    settle(cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.active, Some(b));
            assert_eq!(shell.workspace.layout(tab).spot_tabs(b), [b, a]);
            let saved = serde_json::to_string(&shell.workspace).unwrap();
            let sessions = [(a, "/work/vorkspace".into()), (b, "/work/vorkspace".into())];
            let restored = Workspace::restore(Some(&saved), &sessions, "/work/vorkspace");
            assert_eq!(restored.layout(tab), shell.workspace.layout(tab));
        })
        .unwrap();

    // Dragged off by its title, it takes half of the spot it leaves.
    let from = at(cx, format!("spot-title-{a}")).unwrap().center();
    let spot = at(cx, format!("pane-{b}")).unwrap();
    let below = vorkui::point(spot.center().x, spot.bottom() - px(20.));
    drag(cx, from, below);
    cx.simulate_mouse_up(below, MouseButton::Left, Default::default());
    settle(cx);
    window
        .update(cx, |shell, w, cx| {
            let layout = shell.workspace.layout(tab);
            assert_eq!(shell.shown_panes_for_test(), [b, a]);
            assert!(layout.spot_tabs(a).is_empty());
            // Closing one of two leaves the other in the same place.
            shell.workspace.join(&[a], a, b);
            shell.close_pane(a, w, cx);
            assert_eq!(shell.shown_panes_for_test(), [b]);
            assert_eq!(shell.workspace.active, Some(b));
            // A tab that already holds several panes stays out of a spot.
            shell.workspace.join(&[a], a, b);
            let new = shell.workspace.active_tab().unwrap();
            assert!(!shell.join_allowed(DragSource::Tab(new), i64::MAX));
        })
        .unwrap();
}

#[test]
fn panes_split_resize_and_take_drops_from_panes_tabs_and_the_sidebar() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::{Modifiers, point};
    let (window, a, b) = same_project_window(cx);
    cx.update(|cx| {
        bind_keys(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    window
        .update(cx, |shell, w, cx| {
            shell.sessions[&b].update(cx, |chat, _| chat.summary.has_messages = true);
            shell.open(b, w, cx);
            shell.focus_active(w, cx);
        })
        .unwrap();
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let count_selector: &'static str =
        Box::leak(format!("title-tab-pane-count-{b}").into_boxed_str());
    let close_selector: &'static str = Box::leak(format!("close-title-tab-{b}").into_boxed_str());
    assert!(
        cx.debug_bounds(close_selector).is_some(),
        "a single pane can still be closed"
    );
    assert!(
        cx.debug_bounds(count_selector).is_none(),
        "a single pane has no count badge"
    );
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let new = window
        .update(cx, |shell, _, _| {
            let new = shell.workspace.active.unwrap();
            assert_eq!(shell.workspace.tabs, [a, b]);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, new]);
            new
        })
        .unwrap();
    window
        .update(cx, |shell, _, cx| {
            // Two sessions, one line each; the new pane has focus.
            let copy = shell.tab_copy(b, cx);
            let keys: Vec<_> = copy.panes.iter().map(|p| p.key).collect();
            assert_eq!(keys, [(b, false), (new, false)]);
            assert_eq!(copy.focus, 1);
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    assert!(
        cx.debug_bounds(count_selector).is_some(),
        "split tabs show their pane count"
    );
    let left = cx
        .debug_bounds(Box::leak(format!("pane-{b}").into_boxed_str()))
        .unwrap();
    let right = cx
        .debug_bounds(Box::leak(format!("pane-{new}").into_boxed_str()))
        .unwrap();
    assert!((left.right() - right.left()).abs() < px(1.));
    assert!((left.size.width - right.size.width).abs() < px(2.));

    // The sash between them drags the split.
    let sash = point(left.right(), left.center().y);
    cx.simulate_mouse_down(sash, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        sash - point(px(100.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_up(
        sash - point(px(100.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, _| {
            let leaves = shell.workspace.layout(b).leaves();
            assert!(leaves[0].rect.w < 0.45, "{leaves:?}");
        })
        .unwrap();

    // A sidebar session dropped on a pane's lower half stacks under it,
    // and the tab that held it closes.
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |s, _| {
                s.summary.has_messages = true;
            });
            shell.invalidate_chrome(cx);
            // The split took the docked list's room, so it floats.
            shell.show_task_panel(cx);
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let row = cx
        .debug_bounds(Box::leak(format!("rail-session-{a}").into_boxed_str()))
        .unwrap()
        .center();
    let below = point(right.center().x, right.bottom() - px(20.));
    cx.simulate_mouse_down(row, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        row + point(px(20.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    window
        .update(cx, |shell, _, _| {
            let drag = shell.panes.drag.as_ref().unwrap();
            assert_eq!(drag.over, Some((new, Edge::Bottom)));
        })
        .unwrap();
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [b]);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, new, a]);
            assert_eq!(shell.workspace.active, Some(a));
            assert!(shell.panes.drag.is_none());
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);

    // Its header drags it up onto the title strip: a tab of its own.
    let grip = cx
        .debug_bounds(Box::leak(format!("drag-session-pane-{a}").into_boxed_str()))
        .unwrap()
        .center();
    let strip = cx
        .debug_bounds(Box::leak(format!("title-tab-{b}").into_boxed_str()))
        .unwrap();
    let before_b = point(strip.left() + px(10.), strip.center().y);
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        grip + point(px(0.), px(-20.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(before_b, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(before_b, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [a, b]);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, new]);
            assert_eq!(shell.workspace.active, Some(a));
        })
        .unwrap();

    // A tab press whose release the title bar swallowed stays inert:
    // dragging a pane below never drags that tab.
    let pressed = cx
        .debug_bounds(Box::leak(format!("title-tab-{b}").into_boxed_str()))
        .unwrap()
        .center();
    window
        .update(cx, |shell, _, cx| {
            let event = MouseDownEvent {
                position: pressed,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
            };
            shell.start_tab_drag(b, &event, cx);
            assert!(shell.tabs.drag.is_some());
        })
        .unwrap();
    cx.simulate_mouse_move(
        pressed + point(px(0.), px(300.)),
        None,
        Modifiers::default(),
    );
    window
        .update(cx, |shell, _, _| assert!(shell.tabs.drag.is_none()))
        .unwrap();
    // A title tab pulled down onto a pane's left half moves in beside it.
    // This successful drop needs enough room for all three panes.
    cx.simulate_resize(vorkui::size(px(2800.), px(900.)));
    window
        .update(cx, |shell, w, cx| shell.open(b, w, cx))
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let tab = cx
        .debug_bounds(Box::leak(format!("title-tab-{a}").into_boxed_str()))
        .unwrap()
        .center();
    let pane = cx
        .debug_bounds(Box::leak(format!("pane-{b}").into_boxed_str()))
        .unwrap();
    let left_half = point(pane.left() + px(20.), pane.center().y);
    cx.simulate_mouse_down(tab, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        point(tab.x, px(TITLE_BAR_HEIGHT + PANE_DROP_PULL + 10.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    // Pulled out of the strip, sideways motion no longer slides the tab.
    cx.simulate_mouse_move(
        point(
            tab.x + px(300.),
            px(TITLE_BAR_HEIGHT + PANE_DROP_PULL + 10.),
        ),
        MouseButton::Left,
        Modifiers::default(),
    );
    window
        .update(cx, |shell, _, _| {
            let drag = shell.tabs.drag.as_ref().unwrap();
            assert!(drag.armed);
            assert_eq!((drag.offset, drag.to), (px(0.), drag.from));
            assert!(shell.panes.drag.is_some());
        })
        .unwrap();
    cx.simulate_mouse_move(left_half, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(left_half, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [b]);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [a, b, new]);
            assert_eq!(shell.workspace.active, Some(a));
        })
        .unwrap();

    // ⌘W closes the focused pane only; its neighbour takes focus.
    cx.simulate_keystrokes("cmd-w");
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [b]);
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b, new]);
            assert_eq!(shell.workspace.active, Some(b));
        })
        .unwrap();
}
#[test]
fn the_tab_on_screen_splits_with_the_last_one_even_across_projects() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::Modifiers;
    let (window, a, b) = window(cx);
    cx.update(|cx| vorkspace_ui::clock::use_test_clock(cx));
    window
        .update(cx, |shell, w, cx| {
            let folders = [a, b].map(|id| shell.session_metadata(id, cx).summary.cwd.clone());
            assert_ne!(folders[0], folders[1]);
            shell.open(a, w, cx);
            shell.open(b, w, cx);
        })
        .unwrap();
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(vorkui::size(px(1600.), px(900.)));
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let tab = cx
        .debug_bounds(Box::leak(format!("title-tab-{b}").into_boxed_str()))
        .unwrap()
        .center();
    let body = window
        .update(cx, |shell, _, _| shell.panes.bounds.get().unwrap())
        .unwrap();
    let right = vorkui::point(body.right() - px(40.), body.center().y);
    cx.simulate_mouse_down(tab, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(right, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    cx.refresh().unwrap();
    assert!(cx.debug_bounds("split-partner").is_some());
    cx.simulate_mouse_up(right, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
        .update(cx, |shell, w, cx| {
            let tab = shell.workspace.active_tab().unwrap();
            assert_eq!(shell.workspace.layout(tab).leaf_ids(), [a, b]);
            assert_eq!(shell.workspace.tabs.len(), 1);
            assert_eq!(shell.workspace.active, Some(b));
            assert!(shell.error.is_none(), "{:?}", shell.error);
            // Each pane still selects its own project.
            let folder = shell.session_metadata(b, cx).summary.cwd.clone();
            assert_eq!(shell.workspace.project, folder);

            // The menu does the same without a drag.
            shell.workspace.detach(b, 1);
            shell.open(a, w, cx);
            shell.run_menu(MenuTarget::Tab(b), "split-down", None, w, cx);
            let tab = shell.workspace.active_tab().unwrap();
            let leaves = shell.workspace.layout(tab).leaves();
            assert_eq!([leaves[0].id, leaves[1].id], [a, b]);
            assert!(leaves[1].rect.y > leaves[0].rect.y);
        })
        .unwrap();
}
#[test]
fn a_split_pane_slides_in_from_its_edge_then_settles() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window(cx);
    cx.update(bind_keys);
    window
        .update(cx, |shell, w, cx| {
            shell.open(b, w, cx);
            shell.focus_active(w, cx);
        })
        .unwrap();
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-d");
    window
        .update(cx, |shell, _, _| {
            shell
                .panes
                .motion
                .as_ref()
                .unwrap()
                .slide
                .freeze_elapsed(std::time::Duration::from_millis(16));
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let new = window
        .update(cx, |shell, _, _| {
            let new = shell.workspace.active.unwrap();
            let motion = shell.panes.motion.as_ref().expect("the split animates");
            assert_eq!(motion.entering.get(&new), Some(&Edge::Right));
            assert_eq!(motion.from[&b].w, 1.);
            new
        })
        .unwrap();
    let entering = cx
        .debug_bounds(Box::leak(format!("pane-{new}").into_boxed_str()))
        .unwrap();
    let pane = cx
        .debug_bounds(Box::leak(format!("pane-{b}").into_boxed_str()))
        .unwrap();
    // Mid-slide: the chat still holds most of the width.
    assert!(
        entering.size.width < pane.size.width,
        "{entering:?} {pane:?}"
    );
    window
        .update(cx, |shell, _, cx| {
            shell
                .panes
                .motion
                .as_ref()
                .unwrap()
                .slide
                .elapsed(std::time::Duration::from_secs(1));
            cx.notify();
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| assert!(shell.panes.motion.is_none()))
        .unwrap();
    let entering = cx
        .debug_bounds(Box::leak(format!("pane-{new}").into_boxed_str()))
        .unwrap();
    let pane = cx
        .debug_bounds(Box::leak(format!("pane-{b}").into_boxed_str()))
        .unwrap();
    assert!((entering.size.width - pane.size.width).abs() < px(2.));
}
#[test]
fn a_closed_pane_slides_out_to_its_edge_while_its_neighbour_grows() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window(cx);
    cx.update(|cx| {
        bind_keys(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    window
        .update(cx, |shell, w, cx| {
            shell.open(b, w, cx);
            shell.focus_active(w, cx);
        })
        .unwrap();
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-d");
    cx.run_until_parked();
    vorkspace_ui::clock::use_test_clock(cx);
    let new = window
        .update(cx, |shell, w, cx| {
            let new = shell.workspace.active.unwrap();
            shell.close_pane(new, w, cx);
            let motion = shell.panes.motion.as_ref().expect("closing animates");
            assert_eq!(motion.header, Some(false));
            assert_eq!(motion.leaving.len(), 1);
            assert_eq!(
                (motion.leaving[0].0.id, motion.leaving[0].1),
                (new, Edge::Right)
            );
            assert_eq!(shell.workspace.layout(b).leaf_ids(), [b]);
            new
        })
        .unwrap();
    cx.refresh().unwrap();
    assert!(
        cx.debug_bounds(Box::leak(format!("split-header-{new}").into_boxed_str()))
            .is_some(),
        "still painted while it slides out"
    );
    window
        .update(cx, |shell, _, _| {
            // Midway it has slid half its width toward the right edge,
            // and the lone pane has grown over the same distance.
            let motion = shell.panes.motion.as_ref().unwrap();
            let (leaf, _, to) = motion.leaving[0];
            let mid = leaf.rect.lerp(to, 0.5);
            let grown = motion.from[&b].lerp(Rect::FULL, 0.5);
            assert!((mid.x - (grown.x + grown.w)).abs() < 1e-5);
            assert!((mid.w - 0.25).abs() < 1e-5);
        })
        .unwrap();
    window
        .update(cx, |shell, _, cx| {
            let motion = shell.panes.motion.as_ref().unwrap();
            motion.slide.elapsed(std::time::Duration::from_secs(1));
            cx.notify();
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| assert!(shell.panes.motion.is_none()))
        .unwrap();
    assert!(
        cx.debug_bounds(Box::leak(format!("pane-{new}").into_boxed_str()))
            .is_none()
    );
}
#[test]
fn closing_session_header_stays_hidden_on_the_settling_frame() {
    let cx = &mut vorkui::TestAppContext::new();
    assert_closed_header_stays_hidden(cx, false);
}

#[test]
fn closing_file_header_stays_hidden_on_the_settling_frame() {
    let cx = &mut vorkui::TestAppContext::new();
    assert_closed_header_stays_hidden(cx, true);
}

fn assert_closed_header_stays_hidden(cx: &mut TestAppContext, file: bool) {
    use std::time::Duration;
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, session, other) = same_project_window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(session, w, cx);
            if file {
                shell.open_file(
                    crate::file_tools::file_pane::FileTab {
                        cwd: "/work/vorkspace".into(),
                        path: "/tmp/header-close.rs".into(),
                    },
                    w,
                    cx,
                );
            } else {
                shell.workspace.place(other, session, Edge::Right);
                shell.open(session, w, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let header = Box::leak(format!("split-header-{session}").into_boxed_str());
    assert!(visual.debug_bounds(header).is_some());
    vorkspace_ui::clock::use_test_clock(cx);
    window
        .update(visual, |shell, w, cx| {
            if file {
                shell.close_file_pane(session, cx);
            } else {
                shell.close_pane(other, w, cx);
            }
        })
        .unwrap();

    // Inspect the exact frame that consumes the finished animation. A
    // later refresh would hide a one-frame return of the full header.
    visual
        .update_window(window.into(), |_, w, cx| {
            let root = w.root::<Shell>().unwrap();
            root.update(cx, |shell, _| {
                if file {
                    shell
                        .files
                        .slide
                        .as_ref()
                        .unwrap()
                        .1
                        .elapsed(Duration::from_secs(1));
                } else {
                    shell
                        .panes
                        .motion
                        .as_ref()
                        .unwrap()
                        .slide
                        .elapsed(Duration::from_secs(1));
                }
            });
            w.refresh();
            w.draw(cx);
        })
        .unwrap();
    assert!(
        visual.debug_bounds(header).is_none(),
        "the settled frame must already omit the disappearing header"
    );
    let transcript = window
        .update(visual, |shell, _, cx| {
            shell.sessions[&session].read(cx).transcript.clone()
        })
        .unwrap();
    let settled = transcript.read_with(visual, |t, _| t.list.viewport_bounds());
    visual
        .update_window(window.into(), |_, w, cx| {
            w.refresh();
            w.draw(cx);
        })
        .unwrap();
    assert!(visual.debug_bounds(header).is_none());
    assert_eq!(
        transcript.read_with(visual, |t, _| t.list.viewport_bounds()),
        settled,
        "the transcript must not jump after the closing animation settles"
    );
}

#[test]
fn dragged_tabs_reorder_and_settle_without_a_timer() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::{Modifiers, point};
    let (window, a, b) = same_project_window(cx);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let first = cx
        .debug_bounds(Box::leak(format!("title-tab-{a}").into_boxed_str()))
        .unwrap();
    let second = cx
        .debug_bounds(Box::leak(format!("title-tab-{b}").into_boxed_str()))
        .unwrap();
    let slot = (second.left() - first.left()).as_f32();
    let grab = first.center();
    cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(
        grab + point(px(slot * 0.8), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.tab_shift(1), px(-slot));
            assert_eq!(shell.workspace.tabs, [a, b]);
        })
        .unwrap();
    cx.simulate_mouse_up(
        grab + point(px(slot * 0.8), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.tabs, [b, a]);
            assert_eq!(shell.tab_shift(0), px(0.));
            assert_eq!(shell.tab_shift(1), px(0.));
        })
        .unwrap();
}
#[test]
fn closing_the_last_file_tab_removes_the_pane() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window(cx);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(cx, |shell, window, cx| {
            shell.open(b, window, cx);
            shell.open_file(
                crate::file_tools::file_pane::FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "/work/vorkspace/README.md".into(),
                },
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.files.mounted.contains_key(&b));
            assert_eq!(shell.workspace.file_panes[&b].tabs.len(), 1);
            // A chat with a file beside it: the chat's line, then the
            // file's, which heads the tab while it has focus.
            let label = shell.workspace.file_panes[&b].tabs[0].label();
            let copy = shell.tab_copy(b, cx);
            assert_eq!(copy.headline, label);
            let keys: Vec<_> = copy.panes.iter().map(|p| p.key).collect();
            assert_eq!((keys, copy.focus), (vec![(b, false), (b, true)], 1));
            shell.files.focused = false;
            shell.sessions[&b].update(cx, |s, _| s.summary.title = "Fix login".into());
            let copy = shell.tab_copy(b, cx);
            assert_eq!(copy.headline, "Fix login");
            assert_eq!((copy.panes[0].title.as_str(), copy.focus), ("Fix login", 0));
            let file_pane = shell.files.mounted[&b].clone();
            file_pane.update(cx, |r, cx| r.close_active(cx));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(!shell.files.mounted.contains_key(&b));
            assert!(!shell.workspace.file_panes.contains_key(&b));
            // Rendering again never rebuilds an empty pane.
            assert!(shell.file_pane_for(b, cx).is_none());
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert!(!shell.files.mounted.contains_key(&b))
        })
        .unwrap();
}
#[test]
fn closing_and_reopening_tabs_preserves_neighbor_focus_busy_draft_and_history() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.sessions[&b].update(cx, |view, cx| {
                view.set_running_for_test(true);
                view.input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "A retained draft 🙂", w, cx)
                });
            });
            shell.close(b, w, cx);
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert!(
                shell.sessions[&a]
                    .read(cx)
                    .input
                    .focus_handle(cx)
                    .is_focused(w)
            );
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.visible_tabs(cx), [a]);
            assert!(shell.sessions[&b].read(cx).responding());
            shell.open(b, w, cx);
            assert_eq!(shell.workspace.active, Some(b));
            assert_eq!(
                shell.sessions[&b].read(cx).input.read(cx).content.as_str(),
                "A retained draft 🙂"
            );
            shell.close(a, w, cx);
            shell.close(b, w, cx);
            assert!(shell.visible_tabs(cx).is_empty());
            assert!(shell.workspace.active.is_none());
            shell.open(b, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            let saved = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let saved: Workspace = serde_json::from_str(&saved).unwrap();
            assert_eq!(saved.tabs, [b]);
            shell.open(a, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(a));
            let transcript = shell.sessions[&a].read(cx).transcript.read(cx);
            assert!(
                transcript.source_rows().iter().any(|row| {
                    row.text == "History loaded when the adjacent tab becomes active"
                })
            );
        })
        .unwrap();
}
#[test]
fn chat_edits_and_catalog_refreshes_do_not_rebuild_sidebar_or_tabs() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, b) = window_with_explorer(cx);
    let root = window.root(cx).unwrap();
    let chrome = root.read_with(cx, |s, _| (s.sidebar_frame.clone(), s.tabs_frame.clone()));
    let before = (
        chrome.0.read_with(cx, |v, _| v.renders),
        chrome.1.read_with(cx, |v, _| v.renders),
    );
    assert!(
        before.0 > 0 && before.1 > 0,
        "the cached surfaces must have actually rendered"
    );
    window
        .update(cx, |shell, w, cx| {
            shell.sessions[&b].update(cx, |v, cx| {
                v.input.update(cx, |i, cx| {
                    i.replace_text_in_range(None, "Local keystrokes", w, cx)
                });
                v.transcript.update(cx, |t, cx| {
                    t.patch(
                        0,
                        vec![vorkspace_core::transcript::Row {
                            role: "assistant".into(),
                            text: "Streaming output".into(),
                            first: true,
                            sent_at: None,
                        }],
                        cx,
                    )
                });
                cx.emit(SessionChanged::Configuration);
                cx.emit(SessionChanged::History);
                cx.notify();
            })
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    assert_eq!(
        chrome.0.read_with(cx, |v, _| v.renders),
        before.0,
        "chat changes must reuse the sidebar"
    );
    assert_eq!(
        chrome.1.read_with(cx, |v, _| v.renders),
        before.1,
        "chat changes must reuse the tabs"
    );
}

#[test]
fn settled_title_does_not_schedule_decorative_redraws() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, id) = window(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    // Blank tabs deliberately have no sidebar card. Mount a conversation
    // before changing its title, so this exercises an existing label.
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&id].update(cx, |session, cx| {
                session.summary.has_messages = true;
                session.rename("Original session title".into(), cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&id].update(cx, |session, cx| {
                session.rename("Updated session title".into(), cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    // Settle the title-change layout, and the new title's 0.7 s scramble,
    // before measuring idle redraw work.
    vorkspace_ui::clock::settle_animations(window, cx);
    let (sidebar, tabs, transcript) = window
        .read_with(cx, |shell, cx| {
            (
                shell.sidebar_frame.clone(),
                shell.tabs_frame.clone(),
                shell.sessions[&id].read(cx).transcript.clone(),
            )
        })
        .unwrap();
    let before = (
        sidebar.read_with(cx, |view, _| view.renders),
        tabs.read_with(cx, |view, _| view.renders),
        transcript.read_with(cx, |view, _| view.render_passes),
    );
    for _ in 0..3 {
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(sidebar.read_with(cx, |view, _| view.renders), before.0);
    assert_eq!(tabs.read_with(cx, |view, _| view.renders), before.1);
    assert_eq!(
        transcript.read_with(cx, |view, _| view.render_passes),
        before.2
    );
}

#[test]
fn reopening_activates_the_workspace_over_a_floating_window() {
    let cx = &mut vorkui::TestAppContext::new();
    let (workspace, _, _) = window(cx);
    let panel = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| vorkui::EmptyView)
        })
        .unwrap()
    });
    panel
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    let active = |cx: &mut TestAppContext| cx.update(|cx| workspace.is_active(cx));
    assert_eq!(active(cx), Some(false));
    cx.update(crate::app_menu::reopen_workspace);
    cx.run_until_parked();
    assert_eq!(active(cx), Some(true));
}

#[path = "render_cache_tests.rs"]
mod render_cache_tests;
