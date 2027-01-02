use super::home::tests::click;
use super::*;
use crate::conversation::TurnState;
use std::time::Duration;
use vorkspace_runtime::runtime::TurnOutcome;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn fixture(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    vorkspace_ui::clock::use_test_clock(cx);
    super::super::tests::window(cx)
}
fn busy(window: WindowHandle<Shell>, id: i64, running: bool, cx: &mut TestAppContext) {
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&id].update(cx, |view, cx| {
                view.set_running_for_test(running);
                cx.emit(SessionChanged::Loaded);
                cx.notify();
            });
        })
        .unwrap();
    cx.run_until_parked();
}
fn running(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> usize {
    window
        .update(cx, |shell, _, cx| shell.running_count(cx))
        .unwrap()
}
fn bounds(visual: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    // The native test selector API requires a static name. This fixture
    // creates only a small, bounded set of row selectors.
    visual.debug_bounds(Box::leak(selector.into_boxed_str()))
}

#[test]
fn expanded_rail_counts_background_sessions_and_rests_when_they_finish() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    window
        .update(visual, |shell, w, cx| {
            shell.workspace.task_panel_open = false;
            shell.workspace.project_rail_open = true;
            shell.close_title_tabs(&[a, b], None, w, cx);
            shell.show_home(w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    busy(window, b, true, visual);
    assert!(visual.debug_bounds("rail-tasks").is_some());
    assert!(visual.debug_bounds("rail-sessions-working-1").is_some());
    assert!(visual.debug_bounds("workspace-home").is_some());
    assert!(visual.debug_bounds("task-panel").is_none());
    assert!(bounds(visual, format!("rail-session-{b}")).is_none());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.sidebar_session_ids(cx).contains(&b));
            assert!(shell.session_metadata(b, cx).responding());
        })
        .unwrap();
    assert!(
        visual.update(|w, _| w.pulse_pending()),
        "the sidebar's mark moves while work runs"
    );
    busy(window, b, false, visual);
    assert!(visual.debug_bounds("rail-sessions-working-1").is_none());
    for _ in 0..10 {
        visual.advance_clock(Duration::from_millis(50));
        visual.run_until_parked();
    }
    assert!(
        !visual.update(|w, _| w.pulse_pending()),
        "nothing may keep drawing once work ends"
    );
}

#[test]
fn rail_sessions_list_running_work_across_projects_without_hydrating_history() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1300.), px(900.)));
    visual.run_until_parked();
    busy(window, a, true, visual);
    busy(window, b, true, visual);
    let different = window
        .update(visual, |shell, _, cx| {
            shell.session_metadata(a, cx).summary.cwd != shell.session_metadata(b, cx).summary.cwd
        })
        .unwrap();
    assert!(different, "the two sessions belong to different projects");
    // The rail covers running sessions in both projects.
    assert!(bounds(visual, format!("rail-session-{a}")).is_some());
    assert!(bounds(visual, format!("rail-session-{b}")).is_some());
    // A working session shimmers its title; an idle one draws it plainly.
    assert!(bounds(visual, format!("rail-session-working-{a}")).is_some());
    busy(window, b, false, visual);
    assert!(bounds(visual, format!("rail-session-working-{b}")).is_none());
    busy(window, b, true, visual);
    // The Working card is only for the icon rail.
    assert!(visual.debug_bounds("sidebar-activity-card").is_none());
    // Listing another project's session never loads its saved transcript.
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.sessions[&a].read(cx).history_loaded())
        })
        .unwrap();
    // Opening it selects exactly that session in its project.
    let row = bounds(visual, format!("rail-session-{a}")).unwrap();
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(
                shell.workspace.project,
                shell.session_metadata(a, cx).summary.cwd.clone()
            );
        })
        .unwrap();
    for target in [b, a] {
        window
            .update(visual, |shell, w, cx| {
                let project = shell.session_metadata(target, cx).summary.cwd.clone();
                shell.open_project_from_user(project.clone(), w, cx);
                assert_eq!(shell.workspace.project, project);
            })
            .unwrap();
        visual.run_until_parked();
        for id in [a, b] {
            assert!(bounds(visual, format!("rail-session-{id}")).is_some());
        }
    }
}

#[test]
fn compact_activity_is_one_control_for_working_sessions_and_expands() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.workspace.project_rail_open = false;
            shell.workspace.preferences.collapsed_project_rail = "compact".into();
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1300.), px(900.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("compact-working").is_none());
    busy(window, a, true, visual);
    busy(window, b, true, visual);
    assert!(visual.debug_bounds("compact-working").is_some());
    assert!(bounds(visual, format!("live-agent-{a}")).is_none());
    assert!(bounds(visual, format!("live-agent-{b}")).is_none());
    assert_eq!(running(window, visual), 2);
    assert!(visual.update(|w, _| w.pulse_pending()));

    // The logo shares the same low-rate pulse as working tabs. A
    // reduced-motion window must be able to go completely idle.
    visual.cx.update(|cx| cx.set_reduce_motion(true));
    visual.run_until_parked();
    assert!(visual.debug_bounds("compact-working").is_some());
    assert!(!visual.update(|w, _| w.pulse_pending()));
    visual.cx.update(|cx| cx.set_reduce_motion(false));
    visual.advance_clock(Duration::from_millis(100));
    visual.run_until_parked();
    assert!(visual.update(|w, _| w.pulse_pending()));

    busy(window, a, false, visual);
    assert_eq!(running(window, visual), 1);
    let control = visual.debug_bounds("compact-working").unwrap();
    visual.simulate_click(control.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.project_rail_open);
            assert!(shell.task_panel_visible())
        })
        .unwrap();
    // The task is listed in the panel.
    assert!(bounds(visual, format!("rail-session-{b}")).is_some());
    window
        .update(visual, |shell, _, cx| shell.toggle_project_rail(cx))
        .unwrap();
    visual.run_until_parked();
    busy(window, b, false, visual);
    assert!(visual.debug_bounds("compact-working").is_none());
    assert!(visual.debug_bounds("sidebar-activity-card").is_none());
    // The mark's bar glides back to rest before the window goes idle.
    for _ in 0..10 {
        visual.advance_clock(Duration::from_millis(50));
        visual.run_until_parked();
    }
    assert!(!visual.update(|w, _| w.pulse_pending()));
}

#[test]
fn background_receipts_distinguish_failure_uncertainty_and_cancellation() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = fixture(cx);
    let transition = |state, expected: Option<Completion>, cx: &mut TestAppContext| {
        window
            .update(cx, |shell, _, cx| {
                shell.sessions[&a].update(cx, |view, cx| {
                    view.set_turn_state_for_test(state);
                    cx.emit(SessionChanged::Loaded);
                });
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.workspace.unread_outcomes.get(&a).copied(), expected);
                let mark = match state {
                    TurnState::Running | TurnState::CheckingOutcome => MarkState::Working,
                    _ => expected.map_or(MarkState::Idle, MarkState::Finished),
                };
                assert_eq!(shell.session_marks[&a].read(cx).state(), mark);
                assert_eq!(shell.tab_marks[&a].read(cx).state(), mark);
            })
            .unwrap();
    };
    transition(TurnState::Running, None, cx);
    transition(TurnState::CheckingOutcome, None, cx);
    transition(
        TurnState::Settled(TurnOutcome::Failed),
        Some(Completion::Failed),
        cx,
    );
    transition(TurnState::Running, None, cx);
    transition(TurnState::Unconfirmed, Some(Completion::Unconfirmed), cx);
    window
        .update(cx, |shell, _, cx| {
            let title = &shell.sessions[&a].read(cx).summary.title;
            assert_eq!(
                shell.notification_state.spoken,
                [
                    format!("{title} failed"),
                    format!("{title} has an unconfirmed result"),
                ]
            );
            assert_eq!(shell.work_status(cx).1, "Vorkspace, check session result");
        })
        .unwrap();
    transition(TurnState::Running, None, cx);
    transition(TurnState::Settled(TurnOutcome::Cancelled), None, cx);
}

#[test]
fn fast_completion_and_cancellation_follow_semantic_notifications() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |shell, _, cx| {
            // Publish both changes before painting another frame.
            shell.sessions[&a].update(cx, |view, cx| {
                view.set_running_for_test(true);
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&a].update(cx, |view, cx| {
                view.set_turn_state_for_test(TurnState::Settled(TurnOutcome::Completed));
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(
                shell.workspace.unread_outcomes.get(&a),
                Some(&Completion::Done)
            );
            assert_eq!(
                shell.session_marks[&a].read(cx).state(),
                MarkState::Finished(Completion::Done)
            );
        })
        .unwrap();
    window
        .update(cx, |shell, w, cx| shell.open(a, w, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.workspace.unread_outcomes.is_empty());
            assert_eq!(shell.running_count(cx), 0);
        })
        .unwrap();
    busy(window, b, true, cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |view, cx| {
                view.stop_if_busy(cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.workspace.unread_outcomes.is_empty());
            assert_eq!(shell.running_count(cx), 0);
        })
        .unwrap();
}

#[test]
#[ignore = "Requires Metal and VOKKY_ACTIVITY_CAPTURE_DIR; separate offscreen fixture only"]
fn native_activity_capture() {
    use vorkspace_core::store::Store;
    let output = std::path::PathBuf::from(std::env::var_os("VOKKY_ACTIVITY_CAPTURE_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let directory = tempfile::tempdir().unwrap();
    let store = Store::test(&directory.path().join("native.sqlite")).unwrap();
    let summaries: Vec<_> = (0..6)
        .map(|i| {
            let mut summary = store
                .create(
                    if i % 2 == 0 { "codex" } else { "claude" },
                    if i % 2 == 0 {
                        "/work/vorkspace"
                    } else {
                        "/work/another-project"
                    },
                )
                .unwrap();
            summary.title = [
                "Restore sidebar activity",
                "Review provider ownership",
                "Verify app CLI launches",
                "Update component tokens",
                "Fix delegated session state",
                "Inspect the native layout",
            ][i]
                .into();
            summary.has_messages = true;
            summary
        })
        .collect();
    let store = Arc::new(Mutex::new(store));
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    cx.update(|cx| vorkspace_ui::clock::use_test_clock(cx));
    for (name, compact, height, single) in [
        ("expanded", false, 800., false),
        ("compact", true, 800., false),
        ("short", false, 520., false),
        ("compact-short", true, 520., false),
        ("single", false, 800., true),
        ("plain", false, 800., true),
        ("done", false, 800., true),
        ("motion", true, 800., true),
    ] {
        // TestWindow::resize only changes its backing image size. Opening
        // at the target viewport gives honest native short-window captures.
        let window = cx
            .open_window(vorkui::size(px(1280.), px(height)), |_, cx| {
                cx.new_entity(|cx| {
                    Shell::new(
                        store.clone(),
                        summaries.clone(),
                        "/work/vorkspace".into(),
                        None,
                        cx,
                    )
                })
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |shell, _, cx| {
                let ids = shell.directory.ordered().to_vec();
                for (ix, id) in ids.into_iter().enumerate() {
                    let view = shell.ensure_session(id, cx).unwrap();
                    view.update(cx, |view, cx| {
                        view.set_running_for_test(!single || ix == 2);
                        cx.emit(SessionChanged::Loaded);
                    });
                }
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |shell, _, cx| {
                if !single {
                    let id = shell.directory.ordered()[0];
                    shell.sessions[&id].update(cx, |view, cx| view.sidebar_test_approval(true, cx));
                    let id = shell.directory.ordered()[1];
                    shell.sessions[&id].update(cx, |view, cx| {
                        view.set_turn_state_for_test(TurnState::Settled(TurnOutcome::Completed));
                        cx.emit(SessionChanged::Loaded);
                    });
                }
                if name == "done" {
                    let id = shell.directory.ordered()[2];
                    shell.sessions[&id].update(cx, |view, cx| {
                        view.set_turn_state_for_test(TurnState::Settled(TurnOutcome::Completed));
                        cx.emit(SessionChanged::Loaded);
                    });
                }
                shell.workspace.project_rail_open = !compact;
                shell.invalidate_chrome(cx);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        if name == "motion" {
            window
                .update(&mut cx, |shell, _, cx| {
                    for mark in shell.session_marks.values().chain(shell.tab_marks.values()) {
                        mark.update(cx, |mark, cx| mark.set("codex", MarkState::Idle, cx));
                    }
                })
                .unwrap();
        }
        vorkspace_ui::clock::settle_animations(window, &mut cx);
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("working-dark-{name}.png")))
            .unwrap();
        if name == "motion" {
            let first = cx.capture_screenshot(window.into()).unwrap();
            cx.advance_clock(Duration::from_millis(165));
            cx.run_until_parked();
            let second = cx.capture_screenshot(window.into()).unwrap();
            second
                .save(output.join("working-dark-motion-next.png"))
                .unwrap();
            assert!(
                first.as_raw() != second.as_raw(),
                "working grid must change painted pixels"
            );
        }
        window.update(&mut cx, |_, w, _| w.remove_window()).unwrap();
    }
}

#[test]
fn tool_notifications_preserve_the_rail_focus_draft_and_working_mark() {
    let cx = &mut vorkui::TestAppContext::new();
    use crate::conversation::receive_tests::sidebar_tool_update;
    let (window, a, b) = fixture(cx);
    let tx = window
        .update(cx, |shell, w, cx| {
            let input = shell.sessions[&b].read(cx).input.clone();
            input.update(cx, |input, cx| {
                input.set_text("Keep my unfinished thought".into(), cx)
            });
            w.focus(&input.focus_handle(cx), cx);
            shell.sessions[&a].update(cx, |view, cx| view.sidebar_test_receiver(cx))
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let focus = visual.update(|w, cx| w.focused(cx));
    let renders = window
        .update(visual, |shell, _, cx| {
            shell.project_rail_frame.read(cx).renders
        })
        .unwrap();
    for _ in 0..4 {
        tx.try_send(sidebar_tool_update()).unwrap();
        visual.executor().advance_clock(Duration::from_millis(1));
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(
                    shell.project_rail_frame.read(cx).renders,
                    renders,
                    "tool and output receipts must not redraw the rail"
                );
                assert_eq!(shell.session_marks[&a].read(cx).state(), MarkState::Working);
                assert_eq!(shell.workspace.active, Some(b));
                assert_eq!(
                    shell.sessions[&b].read(cx).input.read(cx).content,
                    "Keep my unfinished thought"
                );
            })
            .unwrap();
        assert_eq!(visual.update(|w, cx| w.focused(cx)), focus);
    }
    // Replacing the run revokes the previous receiver's authority, even if it
    // publishes a plausible label after a new run has started.
    let successor = window
        .update(visual, |shell, _, cx| {
            shell.sessions[&a].update(cx, |view, cx| view.sidebar_test_receiver(cx))
        })
        .unwrap();
    tx.try_send(sidebar_tool_update()).unwrap();
    successor.try_send(sidebar_tool_update()).unwrap();
    visual.executor().advance_clock(Duration::from_millis(1));
    visual.run_until_parked();
}

#[test]
fn the_mark_shows_the_most_urgent_work_and_clears_once_seen() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = fixture(cx);
    let status = |cx: &mut vorkui::TestAppContext| {
        window
            .update(cx, |shell, _, cx| {
                let (status, label) = shell.work_status(cx);
                (status.working, status.color, label)
            })
            .unwrap()
    };
    let finish = |id: i64, failed: bool, cx: &mut vorkui::TestAppContext| {
        busy(window, id, true, cx);
        window
            .update(cx, |shell, _, cx| {
                shell.sessions[&id].update(cx, |view, cx| {
                    if failed {
                        view.fail_turn_for_test();
                    } else {
                        view.set_turn_state_for_test(TurnState::Settled(TurnOutcome::Completed));
                    }
                    cx.emit(SessionChanged::Loaded);
                });
            })
            .unwrap();
        cx.run_until_parked();
    };
    assert_eq!(status(cx), (false, None, "Vorkspace"));
    finish(a, false, cx);
    assert_eq!(status(cx), (false, Some(success()), "Vorkspace, finished"));
    // Running work outranks a finished reply, and a request outranks both.
    busy(window, b, true, cx);
    assert_eq!(status(cx), (true, None, "Vorkspace, working"));
    window
        .update(cx, |shell, _, _| shell.notification_state.waiting = 1)
        .unwrap();
    assert_eq!(status(cx), (true, Some(warning()), "Vorkspace, needs you"));
    window
        .update(cx, |shell, _, _| shell.notification_state.waiting = 0)
        .unwrap();
    finish(a, true, cx);
    assert_eq!(
        status(cx),
        (true, Some(danger()), "Vorkspace, session failed")
    );
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(
                shell.session_marks[&a].read(cx).state(),
                MarkState::Finished(Completion::Failed)
            );
            shell.open(a, w, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(status(cx), (true, None, "Vorkspace, working"));
}

#[test]
fn a_moving_mark_leaves_home_alone_and_shell_changes_still_reach_it() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    window
        .update(visual, |shell, w, cx| {
            shell.workspace.task_panel_open = false;
            shell.close_title_tabs(&[a, b], None, w, cx);
            shell.show_home(w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    busy(window, b, true, visual);
    let renders = |visual: &mut VisualTestContext| {
        window
            .update(visual, |shell, _, cx| shell.home_frame.read(cx).renders)
            .unwrap()
    };
    let before = renders(visual);
    for _ in 0..20 {
        visual.advance_clock(Duration::from_millis(50));
        visual.run_until_parked();
    }
    assert!(visual.update(|w, _| w.pulse_pending()));
    assert_eq!(renders(visual), before, "the bar moved, the page did not");
    window.update(visual, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    assert!(renders(visual) > before, "a shell change must reach Home");
}

#[test]
fn both_sidebar_sizes_list_home_tasks_sessions_and_bots_in_that_order() {
    let cx = &mut TestAppContext::new();
    let mut store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
    super::super::home::fixtures::seed_capture(&mut store, "/work/vorkspace");
    let window = cx.add_window(|_, cx| {
        Shell::new(
            Arc::new(Mutex::new(store)),
            Vec::new(),
            "/work/vorkspace".into(),
            None,
            cx,
        )
    });
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    visual.run_until_parked();
    let bot = window
        .update(visual, |shell, _, cx| {
            shell.bots.as_ref().unwrap().read(cx).roster.bots[0]
                .id
                .clone()
        })
        .unwrap();
    let ordered = |visual: &mut VisualTestContext, rows: [String; 4]| {
        let tops = rows.map(|row| {
            bounds(visual, row.clone())
                .unwrap_or_else(|| panic!("{row}"))
                .top()
        });
        assert!(tops.is_sorted(), "{tops:?}");
    };
    let expanded = ["rail-home", "rail-board", "rail-tasks"].map(String::from);
    let [home, tasks, sessions] = expanded;
    ordered(visual, [home, tasks, sessions, "sidebar-bot-button".into()]);
    // The logo shows status and does nothing else.
    let open = visual.debug_bounds("status-mark").unwrap();
    let places = |visual: &mut VisualTestContext| {
        [
            "rail-home",
            "rail-board",
            "rail-tasks",
            "rail-analytics",
            "classic-rail-settings",
        ]
        .map(|id| {
            let row = visual.debug_bounds(id).unwrap();
            (row.left(), row.top(), row.size.height)
        })
    };
    let before = places(visual);
    window
        .update(visual, |shell, w, cx| shell.show_board(None, w, cx))
        .unwrap();
    visual.run_until_parked();
    visual.simulate_click(open.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| assert!(!shell.showing_home()))
        .unwrap();
    window
        .update(visual, |shell, _, cx| shell.toggle_project_rail(cx))
        .unwrap();
    visual.run_until_parked();
    let closed = visual.debug_bounds("status-mark").unwrap();
    assert!(
        closed.size.width < open.size.width / 3.,
        "vorkspace_ closes to v_"
    );
    // Closing it only takes the words away. Nothing left behind moves.
    assert_eq!(closed.origin, open.origin);
    assert_eq!(closed.size.height, open.size.height);
    assert_eq!(places(visual), before);
    let compact = ["rail-home", "rail-board", "rail-tasks"];
    let [home, tasks, sessions] = compact.map(String::from);
    ordered(
        visual,
        [home, tasks, sessions, format!("classic-compact-bot-{bot}")],
    );
}

fn finish(window: WindowHandle<Shell>, id: i64, failed: bool, cx: &mut TestAppContext) {
    busy(window, id, true, cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&id].update(cx, |view, cx| {
                if failed {
                    view.fail_turn_for_test();
                } else {
                    view.set_turn_state_for_test(TurnState::Settled(TurnOutcome::Completed));
                }
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn home_lists_unread_sessions_failures_first_and_opening_one_clears_it() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    window
        .update(visual, |shell, w, cx| {
            shell.close_title_tabs(&[a, b], None, w, cx);
            shell.show_home(w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-unread").is_none());
    finish(window, a, false, visual);
    finish(window, b, true, visual);
    let failed = bounds(visual, format!("home-unread-{b}")).unwrap();
    let replied = bounds(visual, format!("home-unread-{a}")).unwrap();
    assert!(failed.top() < replied.top());
    super::super::home::tests::click(
        visual,
        Box::leak(format!("home-unread-{b}").into_boxed_str()),
    );
    window
        .update(visual, |shell, w, cx| {
            assert_eq!(shell.workspace.active, Some(b));
            assert_eq!(shell.unread_sessions(cx), [a]);
            shell.show_home(w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(bounds(visual, format!("home-unread-{b}")).is_none());
    assert!(bounds(visual, format!("home-unread-{a}")).is_some());
}

#[test]
fn next_waiting_steps_past_an_unanswered_request_to_failures_then_replies() {
    let cx = &mut TestAppContext::new();
    cx.update(bind_keys);
    let (window, a, b) = fixture(cx);
    let c = window
        .update(cx, |shell, w, cx| {
            let session = locked(&shell.store)
                .unwrap()
                .create("codex", "/work/vorkspace")
                .unwrap();
            let id = session.id;
            shell.directory.set(session, false);
            shell.directory.track(id);
            shell.ensure_session(id, cx);
            shell.close_title_tabs(&[a, b], None, w, cx);
            shell.show_home(w, cx);
            id
        })
        .unwrap();
    cx.run_until_parked();
    finish(window, a, false, cx);
    finish(window, b, true, cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&c].update(cx, |view, cx| {
                view.request_approval_for_test("run", "Run the tests");
                cx.emit(SessionChanged::Loaded);
            });
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    for expected in [c, b, a, c] {
        visual.simulate_keystrokes("cmd-j");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.active, Some(expected))
            })
            .unwrap();
    }
}

#[test]
fn the_failed_filter_and_done_filter_do_not_overlap() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.close_title_tabs(&[a, b], None, w, cx)
        })
        .unwrap();
    finish(window, a, false, cx);
    finish(window, b, true, cx);
    window
        .update(cx, |shell, _, cx| {
            for id in [a, b] {
                shell.sessions[&id].update(cx, |view, _| view.summary.has_messages = true);
            }
            shell.change_session_filter("failed", cx);
            assert_eq!(shell.sidebar_session_ids(cx), [b]);
            assert_eq!(shell.sidebar_activity(cx).result, Some(Completion::Failed));
            shell.change_session_filter("failed", cx);
            shell.change_session_filter("done", cx);
            assert_eq!(shell.sidebar_session_ids(cx), [a]);
            assert_eq!(shell.sidebar_activity(cx).result, Some(Completion::Done));
            shell
                .workspace
                .unread_outcomes
                .insert(a, Completion::Unconfirmed);
            assert!(shell.sidebar_session_ids(cx).is_empty());
            assert_eq!(shell.sidebar_activity(cx).unread, 0);
            shell.change_session_filter("done", cx);
            shell.change_session_filter("unconfirmed", cx);
            assert_eq!(shell.sidebar_session_ids(cx), [a]);
            assert_eq!(
                shell.sidebar_activity(cx).result,
                Some(Completion::Unconfirmed)
            );
        })
        .unwrap();
}

#[test]
fn unread_results_outlive_the_window_and_their_loaded_chats() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.close_title_tabs(&[a, b], None, w, cx)
        })
        .unwrap();
    finish(window, a, false, cx);
    finish(window, b, true, cx);
    window
        .update(cx, |shell, _, cx| {
            let saved = shell.latest_window_layout(cx);
            let sessions = [
                (a, "/work/vorkspace".to_owned()),
                (b, "/work/vorkspace".to_owned()),
            ];
            let state = Workspace::restore(Some(&saved), &sessions, "/work/vorkspace");
            assert_eq!(
                state.unread_outcomes,
                [(a, Completion::Done), (b, Completion::Failed)].into()
            );
            // A deleted session takes its result with it.
            let state = Workspace::restore(Some(&saved), &sessions[..1], "/work/vorkspace");
            assert_eq!(state.unread_outcomes, [(a, Completion::Done)].into());
            shell.sessions.clear();
            assert_eq!(shell.unread_sessions(cx), [b, a]);
            assert_eq!(shell.work_status(cx).1, "Vorkspace, session failed");
        })
        .unwrap();
}

#[test]
fn a_failed_chat_offers_a_way_on_until_there_is_a_draft() {
    let cx = &mut TestAppContext::new();
    let (window, _, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    let show = |visual: &mut VisualTestContext,
                edit: &dyn Fn(&mut Conversation, &mut Context<Conversation>)| {
        window
            .update(visual, |shell, w, cx| {
                shell.open(b, w, cx);
                shell.sessions[&b].update(cx, |view, cx| {
                    edit(view, cx);
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        visual.debug_bounds("continue-failed-turn").is_some()
    };
    assert!(!show(visual, &|_, _| {}));
    assert!(!show(visual, &|view, _| {
        view.summary.provider_id = Some("thread".into());
        view.fail_turn_for_test();
    }));
    // Only a prompt in this turn gives Continue something to resume.
    assert!(show(visual, &|view, cx| {
        view.transcript.update(cx, |transcript, cx| {
            transcript.patch(
                0,
                vec![vorkspace_core::transcript::Row {
                    role: "user".into(),
                    text: "Check the migrations".into(),
                    first: true,
                    sent_at: None,
                }],
                cx,
            );
        });
    }));
    window
        .update(visual, |shell, _, cx| {
            shell.sessions[&b].update(cx, |view, cx| {
                view.set_status_for_test("The model is not available on your plan.");
                cx.notify();
            })
        })
        .unwrap();
    visual.run_until_parked();
    // The reason is one click away, and never there unasked.
    assert!(visual.debug_bounds("failure-details").is_none());
    click(visual, "failed-turn-details");
    assert!(visual.debug_bounds("failure-details").is_some());
    click(visual, "failed-turn-details");
    assert!(visual.debug_bounds("failure-details").is_none());
    click(visual, "failed-turn-details");
    assert!(visual.debug_bounds("failure-details").is_some());
    click(visual, "rail-home");
    assert!(show(visual, &|_, _| {}));
    assert!(
        visual.debug_bounds("failure-details").is_none(),
        "reopening a warm chat must not reveal diagnostics"
    );
    click(visual, "failed-turn-details");
    assert!(!show(visual, &|view, cx| {
        view.input
            .update(cx, |input, cx| input.set_text("Something else".into(), cx));
    }));
    assert!(show(visual, &|view, cx| {
        view.input
            .update(cx, |input, cx| input.set_text("".into(), cx));
    }));
    assert!(
        visual.debug_bounds("failure-details").is_none(),
        "clearing a new draft must not reopen details"
    );
}

#[test]
fn a_failed_turn_is_never_announced_as_finished() {
    let cx = &mut TestAppContext::new();
    let (window, a, b) = fixture(cx);
    finish(window, a, false, cx);
    finish(window, b, true, cx);
    window
        .update(cx, |shell, _, cx| {
            let title = |id: i64| shell.sessions[&id].read(cx).summary.title.clone();
            let expected = [
                format!("{} finished", title(a)),
                format!("{} failed", title(b)),
            ];
            assert_eq!(shell.notification_state.spoken, expected);
        })
        .unwrap();
}

#[test]
fn a_failed_prompt_returns_to_the_composer_without_being_sent() {
    let cx = &mut TestAppContext::new();
    let (window, _, b) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(820.)));
    window
        .update(visual, |shell, w, cx| shell.open(b, w, cx))
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            shell.sessions[&b].update(cx, |view, cx| {
                view.transcript.update(cx, |view, cx| {
                    let prompt = vorkspace_core::transcript::Row {
                        role: "user".into(),
                        text: "Tidy the parser".into(),
                        first: true,
                        sent_at: None,
                    };
                    view.patch(0, vec![prompt], cx);
                });
                // It failed before the provider had a thread to continue.
                view.summary.provider_id = None;
                view.fail_turn_for_test();
                cx.notify();
            });
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("continue-failed-turn").is_none());
    let edit = visual.debug_bounds("edit-failed-prompt").unwrap();
    visual.simulate_click(edit.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            let view = shell.sessions[&b].read(cx);
            assert_eq!(view.input.read(cx).content, "Tidy the parser");
            assert!(view.turn_failed(), "nothing was sent");
        })
        .unwrap();
    assert!(visual.debug_bounds("failed-turn-notice").is_none());
}
