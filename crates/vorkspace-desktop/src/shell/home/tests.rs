use super::*;
use crate::shell::tests::{window, window_with_scale};
use vorkspace_core::agent::Decision;
use vorkspace_ui::clock::{settle_animations, use_test_clock};
use vorkui::{TestAppContext, VisualTestContext};

pub(in crate::shell) fn click(visual: &mut VisualTestContext, selector: &str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    let center = visual.update(|window, _| window.logical_to_platform_bounds(bounds).center());
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
}

#[test]
fn home_is_not_a_tab_and_preserves_the_draft_and_split_across_restore() {
    let cx = &mut TestAppContext::new();
    cx.update(bind_keys);
    let (win, a, b) = window_with_scale(cx, 80);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    win.update(visual, |shell, w, cx| {
        shell.workspace.place(a, b, Edge::Right);
        shell.open(b, w, cx);
        shell.sessions[&b]
            .read(cx)
            .input
            .clone()
            .update(cx, |input, cx| {
                input.set_text("Unfinished review".into(), cx)
            });
    })
    .unwrap();
    visual.run_until_parked();
    click(visual, "rail-home");
    assert!(visual.debug_bounds("workspace-home").is_some());
    win.update(visual, |shell, _, cx| {
        assert_eq!(shell.workspace.active, None);
        assert_eq!(shell.workspace.tabs.len(), 1);
        assert_eq!(shell.workspace.layout(b).leaf_ids(), vec![b, a]);
        assert!(shell.shown_panes(cx).is_empty());
        let saved = serde_json::to_string(&shell.workspace).unwrap();
        let reopened = Workspace::restore(
            Some(&saved),
            &[
                (a, "/work/another-project".into()),
                (b, "/work/vorkspace".into()),
            ],
            "/work/vorkspace",
        );
        assert_eq!(reopened.active, None);
        assert_eq!(reopened.layout(b).leaf_ids(), vec![b, a]);
        assert_eq!(reopened.tab_focus(b), b);
        assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), 2);
    })
    .unwrap();
    visual.simulate_keystrokes("cmd-1");
    visual.run_until_parked();
    win.update(visual, |shell, _, cx| {
        assert_eq!(shell.workspace.active, Some(b));
        assert_eq!(
            shell.sessions[&b].read(cx).input.read(cx).content,
            "Unfinished review"
        );
    })
    .unwrap();
    visual.simulate_keystrokes("cmd-shift-h");
    visual.run_until_parked();
    assert!(visual.debug_bounds("workspace-home").is_some());
    visual.simulate_keystrokes("cmd-alt-w");
    visual.run_until_parked();
    win.update(visual, |shell, _, _| {
        assert!(shell.workspace.tabs.is_empty());
        assert_eq!(shell.workspace.active, None);
        assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), 2);
    })
    .unwrap();
    assert!(visual.debug_bounds("home-clear").is_some());
}

#[test]
fn final_blank_closes_to_home_and_an_older_creation_cannot_steal_focus() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = window(cx);
    win.update(cx, |shell, w, cx| {
        shell.close(a, w, cx);
        shell.close(b, w, cx);
        assert!(shell.workspace.tabs.is_empty());
        shell.create_session(Kind::Codex, true, cx);
        shell.show_home(w, cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |shell, _, _| {
        assert!(shell.workspace.tabs.is_empty());
        assert_eq!(shell.workspace.active, None);
    })
    .unwrap();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "home-activity");
    click(visual, "home-new-task");
    win.update(visual, |shell, w, cx| {
        let opened = shell.workspace.active.unwrap();
        assert_eq!(shell.workspace.tabs.len(), 1);
        shell.close(opened, w, cx);
        assert!(shell.workspace.active.is_none());
        assert!(!shell.pages.home.show_activity);
        assert!(!shell.pages.home.work.visible);
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-new-task").is_none());
    assert!(visual.debug_bounds("home-activity").is_some());
}

#[test]
fn a_single_row_reopens_the_live_session_with_its_current_controls_and_draft() {
    let cx = &mut TestAppContext::new();
    use_test_clock(cx);
    let (win, a, b) = window_with_scale(cx, 80);
    let rx = win
        .update(cx, |shell, w, cx| {
            let rx = shell.sessions[&b].update(cx, |chat, cx| chat.inbox_fixture(cx));
            shell.close_title_tabs(&[a, b], None, w, cx);
            rx
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let key = format!("home-attention-{b}");
    for selector in [
        "question-answer",
        "approval-allow",
        "approval-deny",
        "home-hold",
    ] {
        assert!(visual.debug_bounds(selector).is_none(), "{selector}");
    }
    click(visual, &key);
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, Some(b));
        assert_eq!(shell.pending_home_count(), 2);
    })
    .unwrap();
    assert!(rx.try_recv().is_err());
    click(visual, "question-option-0-1");
    click(visual, "rail-home");
    assert!(visual.debug_bounds("question-answer").is_none());
    click(visual, &key);
    assert!(visual.update(|w, _| w.debug_focused("question-option-0-1")));
    // Returning to a conversation respects the active request, even
    // if the user switched away from a partially answered question.
    click(visual, "provider-approvals");
    click(visual, "rail-home");
    click(visual, &key);
    settle_animations(win, visual);
    assert!(visual.update(|w, _| w.debug_focused("approval-request")));
    assert!(visual.debug_bounds("question-answer").is_none());
    assert!(rx.try_recv().is_err());
    click(visual, "provider-questions");
    click(visual, "question-answer");
    let answer = rx.try_recv().unwrap();
    assert_eq!(answer.id, "coverage");
    assert!(matches!(answer.decision, Decision::Answer(a) if a == vec![vec!["Last two releases"]]));
    click(visual, "rail-home");
    click(visual, &key);
    settle_animations(win, visual);
    assert!(rx.try_recv().is_err());
    assert!(visual.update(|w, _| w.debug_focused("approval-request")));
    click(visual, "approval-allow");
    let approval = rx.try_recv().unwrap();
    assert_eq!(approval.id, "run");
    assert!(matches!(approval.decision, Decision::Allow));
    assert!(rx.try_recv().is_err());
    click(visual, "rail-home");
    assert!(visual.debug_bounds("home-clear").is_some());
}

#[test]
fn same_ids_in_two_folders_keep_independent_timers_and_drafts() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = window_with_scale(cx, 80);
    let deadline = Some(vorkspace_core::time::now_ms() + 120_000);
    let [rx_a, rx_b] = win
        .update(cx, |shell, w, cx| {
            let rx = [a, b].map(|session| {
                shell.sessions[&session]
                    .update(cx, |chat, cx| chat.inbox_with_deadline(deadline, cx))
            });
            shell.show_home(w, cx);
            rx
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    assert!(visual.debug_bounds("home-hold").is_none());
    assert!(visual.debug_bounds("question-pause").is_none());
    click(visual, &format!("home-attention-{a}"));
    win.update(visual, |s, _, _| assert_eq!(s.workspace.active, Some(a)))
        .unwrap();
    assert!(rx_a.try_recv().is_err() && rx_b.try_recv().is_err());
    let option = visual.debug_bounds("question-option-0-1").unwrap();
    click(visual, "question-pause");
    let paused = rx_a.try_recv().unwrap();
    assert_eq!(paused.id, "coverage");
    assert!(matches!(paused.decision, Decision::KeepOpen));
    assert!(rx_a.try_recv().is_err() && rx_b.try_recv().is_err());
    assert!(visual.debug_bounds("question-pause").is_none());
    assert_eq!(visual.debug_bounds("question-option-0-1"), Some(option));
    click(visual, "question-option-0-1");
    click(visual, "rail-home");
    click(visual, &format!("home-attention-{b}"));
    win.update(visual, |s, _, _| assert_eq!(s.workspace.active, Some(b)))
        .unwrap();
    assert!(rx_a.try_recv().is_err() && rx_b.try_recv().is_err());
    assert!(visual.debug_bounds("question-pause").is_some());
    click(visual, "question-option-0-0");
    assert!(matches!(
        rx_b.try_recv().unwrap().decision,
        Decision::KeepOpen
    ));
    click(visual, "question-answer");
    assert!(rx_a.try_recv().is_err());
    assert!(
        matches!(rx_b.try_recv().unwrap().decision, Decision::Answer(answers) if answers == vec![vec!["Current release"]])
    );
    click(visual, "rail-home");
    click(visual, &format!("home-attention-{a}"));
    click(visual, "question-answer");
    assert!(
        matches!(rx_a.try_recv().unwrap().decision, Decision::Answer(answers) if answers == vec![vec!["Last two releases"]])
    );
    assert!(rx_a.try_recv().is_err() && rx_b.try_recv().is_err());
    win.update(visual, |s, _, _| assert_eq!(s.pending_home_count(), 2))
        .unwrap();
}

#[test]
fn opening_a_request_reveals_the_chat_beside_its_existing_file() {
    use crate::file_tools::file_pane::{FilePaneEvent, FileTab};
    let cx = &mut TestAppContext::new();
    use_test_clock(cx);
    let (win, _, id) = window_with_scale(cx, 80);
    let (chat, rx) = win
        .update(cx, |shell, w, cx| {
            shell.open_file(
                FileTab {
                    cwd: "/work/vorkspace".into(),
                    path: "/work/vorkspace/README.md".into(),
                },
                w,
                cx,
            );
            let chat = shell.sessions[&id].clone();
            let rx = chat.update(cx, |chat, cx| chat.inbox_fixture(cx));
            shell.files.mounted[&id].update(cx, |pane, cx| {
                pane.state.chat_hidden = true;
                cx.emit(FilePaneEvent::Changed);
            });
            (chat, rx)
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    for restored in [false, true] {
        click(visual, "rail-home");
        win.update(visual, |shell, _, _| {
            assert!(shell.workspace.file_panes[&id].chat_hidden);
            if restored {
                shell.files.mounted.remove(&id);
            }
        })
        .unwrap();
        click(visual, &format!("home-attention-{id}"));
        settle_animations(win, visual);
        win.update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(id));
            assert_eq!(shell.sessions[&id].entity_id(), chat.entity_id());
            assert!(!shell.files.focused);
            assert!(!shell.workspace.file_panes[&id].chat_hidden);
            let state = &shell.files.mounted[&id].read(cx).state;
            assert!(!state.chat_hidden);
            assert_eq!(state.tabs.len(), 1);
            assert_eq!(state.tabs[0].path, "/work/vorkspace/README.md");
        })
        .unwrap();
        assert!(visual.debug_bounds("question-answer").is_some());
        assert!(rx.try_recv().is_err());
        if !restored {
            win.update(visual, |shell, _, cx| {
                shell.files.mounted[&id].update(cx, |pane, cx| {
                    pane.state.chat_hidden = true;
                    cx.emit(FilePaneEvent::Changed);
                });
            })
            .unwrap();
            visual.run_until_parked();
        }
    }
    click(visual, "question-option-0-1");
    click(visual, "question-answer");
    assert!(
        matches!(rx.try_recv().unwrap().decision, Decision::Answer(a) if a == vec![vec!["Last two releases"]])
    );
}

#[test]
fn grouped_questions_open_home_without_answering_or_approving() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = window_with_scale(cx, 80);
    let controls = win
        .update(cx, |s, w, cx| {
            s.open_settings(crate::settings::Section::General, w, cx);
            [a, b].map(|id| s.sessions[&id].update(cx, |chat, cx| chat.inbox_fixture(cx)))
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "questions-home");
    win.update(visual, |shell, _, _| {
        assert!(shell.workspace.active.is_none());
        assert!(shell.pages.settings.is_none());
        assert_eq!(shell.pending_home_count(), 4);
    })
    .unwrap();
    assert!(visual.debug_bounds("questions-home").is_none());
    assert!(visual.debug_bounds("home-inbox").is_some());
    assert!(controls.iter().all(|rx| rx.try_recv().is_err()));
}

#[test]
fn stale_row_cannot_open_a_replacement_turn_even_when_request_ids_match() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = window(cx);
    let [old, other] = win
        .update(cx, |shell, w, cx| {
            let rx =
                [a, b].map(|id| shell.sessions[&id].update(cx, |chat, cx| chat.inbox_fixture(cx)));
            shell.show_home(w, cx);
            rx
        })
        .unwrap();
    cx.run_until_parked();
    let new = win
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.pending_home_count(), 4);
            let previous = shell.attention(a, cx).unwrap();
            let new = shell.sessions[&a].update(cx, |chat, cx| chat.inbox_fixture(cx));
            shell.open_attention(&previous, w, cx);
            assert!(shell.pages.home.feedback.is_some());
            assert_eq!(shell.workspace.active, None);
            new
        })
        .unwrap();
    cx.run_until_parked();
    assert!([old, new, other].iter().all(|rx| rx.try_recv().is_err()));
}

#[test]
fn a_worker_row_opens_the_exact_session_instead_of_the_bot_primary_chat() {
    let cx = &mut TestAppContext::new();
    let (win, source, worker) = work_window(cx, 1);
    let rx = win
        .update(cx, |shell, w, cx| {
            shell.open(worker, w, cx);
            let rx = shell.sessions[&worker].update(cx, |chat, cx| chat.inbox_fixture(cx));
            shell.show_home(w, cx);
            rx
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    assert!(
        visual
            .debug_bounds(&format!("home-attention-{source}"))
            .is_none()
    );
    click(visual, &format!("home-attention-{worker}"));
    win.update(visual, |s, _, _| {
        assert_eq!(s.workspace.active, Some(worker))
    })
    .unwrap();
    assert!(visual.update(|w, _| w.debug_focused("question-option-0-0")));
    assert!(rx.try_recv().is_err());
}

pub(super) fn work_window(
    cx: &mut TestAppContext,
    count: usize,
) -> (vorkui::WindowHandle<Shell>, i64, i64) {
    let mut store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
    let folder = store
        .database_path()
        .parent()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let (source, worker) = fixtures::seed(&mut store, &folder, count);
    let summaries = store.sessions().unwrap();
    let mut workspace = Workspace::default();
    workspace.add_project(&folder);
    workspace.project = folder.clone();
    workspace.preferences.ui_scale = 80;
    let saved = serde_json::to_string(&workspace).unwrap();
    let win = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    Arc::new(Mutex::new(store)),
                    summaries,
                    folder,
                    Some(saved),
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    (win, source, worker)
}

#[test]
fn home_work_has_bounded_pages_and_cold_bot_evidence_opens_exactly_once() {
    let cx = &mut TestAppContext::new();
    let (win, source, _) = work_window(cx, 7);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    assert!(visual.debug_bounds("home-requests").is_none());
    assert!(visual.debug_bounds("home-team-history").is_none());
    win.update(visual, |shell, _, _| {
        assert!(!shell.pages.home.work.visible)
    })
    .unwrap();
    click(visual, "home-activity");
    assert!(visual.debug_bounds("work-next").is_some());
    let key = format!("home-request-{source}-release-6");
    assert!(visual.debug_bounds(&key).is_some());
    assert!(
        visual
            .debug_bounds(&format!("home-request-{source}-release-0"))
            .is_none()
    );
    click(visual, "work-next");
    assert!(visual.debug_bounds(&key).is_none());
    assert!(
        visual
            .debug_bounds(&format!("home-request-{source}-release-0"))
            .is_some()
    );
    click(visual, "work-back");
    click(visual, &key);
    win.update(visual, |shell, _, cx| {
        assert!(
            shell.sessions.is_empty(),
            "Reading history must not mount any conversations"
        );
        assert!(shell.notification_chat(source, cx).is_none());
    })
    .unwrap();
    click(visual, "home-original");
    win.update(visual, |shell, _, cx| {
        assert!(shell.bot_active());
        assert!(!shell.sessions.contains_key(&source));
        let chat = shell.notification_chat(source, cx).unwrap();
        assert_eq!(
            chat.read(cx).transcript.read(cx).search_match_row(),
            Some(6)
        );
        assert!(shell.error.is_none(), "{:?}", shell.error);
    })
    .unwrap();
}

#[test]
fn result_links_jump_to_the_saved_task_with_no_follow_up_submission() {
    let cx = &mut TestAppContext::new();
    let (win, source, worker) = work_window(cx, 1);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "home-activity");
    click(visual, &format!("home-request-{source}-release-0"));
    click(visual, &format!("home-work-task-{worker}-check-0"));
    click(visual, "home-open-evidence");
    win.update(visual, |shell, _, cx| {
        assert_eq!(shell.workspace.active, Some(worker));
        let task = shell.sessions[&worker].read(cx);
        assert!(!task.responding());
        assert_eq!(task.transcript.read(cx).search_match_row(), Some(1));
        assert_eq!(
            locked(&shell.store)
                .unwrap()
                .local_submissions(worker)
                .unwrap()
                .len(),
            1
        );
    })
    .unwrap();
}

#[test]
fn keyboard_navigation_focuses_the_request_and_never_chooses_an_approval() {
    let cx = &mut TestAppContext::new();
    use_test_clock(cx);
    cx.update(|cx| {
        crate::input::bind(cx);
        bind_keys(cx);
    });
    let (win, a, b) = window_with_scale(cx, 80);
    let rx = win
        .update(cx, |shell, w, cx| {
            w.resize(vorkui::size(px(860.), px(320.)));
            shell.sidebar.selected_sessions.extend([a, b]);
            shell.sidebar.selection_anchor = Some(a);
            shell.sidebar.context_selection = true;
            shell.sessions[&b].update(cx, |chat, cx| chat.inbox_fixture(cx))
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let key = crate::controls::press_key;
    let focused = |v: &mut VisualTestContext, selector: &str| {
        assert!(
            v.update(|w, _| w.debug_focused(selector)),
            "expected focus on {selector}"
        );
    };
    key(visual, "cmd-shift-h");
    win.update(visual, |shell, _, _| {
        assert!(shell.sidebar.selected_sessions.is_empty());
        assert!(shell.sidebar.selection_anchor.is_none() && !shell.sidebar.context_selection);
    })
    .unwrap();
    focused(visual, "home-inbox");
    key(visual, "tab");
    let key_id = format!("home-attention-{b}");
    focused(visual, &key_id);
    key(visual, "enter");
    assert!(rx.try_recv().is_err());
    focused(visual, "question-option-0-0");
    key(visual, "right");
    key(visual, "space");
    focused(visual, "question-option-0-1");
    for _ in 0..4 {
        key(visual, "tab");
        if visual.update(|w, _| w.debug_focused("question-answer")) {
            break;
        }
    }
    focused(visual, "question-answer");
    key(visual, "enter");
    let first = rx.try_recv().unwrap();
    assert_eq!(first.id, "coverage");
    assert!(matches!(first.decision, Decision::Answer(a) if a == vec![vec!["Last two releases"]]));
    assert!(rx.try_recv().is_err());

    key(visual, "cmd-shift-h");
    focused(visual, "home-inbox");
    key(visual, "tab");
    focused(visual, &key_id);
    key(visual, "space");
    settle_animations(win, visual);
    focused(visual, "approval-request");
    assert!(rx.try_recv().is_err());
    key(visual, "tab");
    focused(visual, "approval-deny");
    key(visual, "enter");
    let second = rx.try_recv().unwrap();
    assert_eq!(second.id, "run");
    assert!(matches!(second.decision, Decision::Deny));
    assert!(rx.try_recv().is_err());
    key(visual, "cmd-shift-h");
    assert!(visual.debug_bounds("home-clear").is_some());
}

#[test]
fn a_replaced_result_cannot_open_an_unrelated_message_from_an_old_preview() {
    let cx = &mut TestAppContext::new();
    let (win, source, worker) = work_window(cx, 1);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "home-activity");
    click(visual, &format!("home-request-{source}-release-0"));
    click(visual, &format!("home-work-task-{worker}-check-0"));
    win.update(visual, |shell, _, _| {
        locked(&shell.store)
            .unwrap()
            .write_rows(
                worker,
                1,
                &[vorkspace_core::transcript::Row {
                    role: "assistant".into(),
                    text: "An unrelated edited reply".into(),
                    first: true,
                    sent_at: None,
                }],
            )
            .unwrap();
    })
    .unwrap();
    let save = format!("home-skill-task-{worker}-check-0");
    assert!(visual.debug_bounds(&save).is_some());
    click(visual, "home-open-evidence");
    assert!(visual.debug_bounds("home-evidence-unavailable").is_some());
    assert!(
        visual.debug_bounds(&save).is_none(),
        "edited evidence cannot become a skill"
    );
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, None);
        assert!(shell.pages.home.feedback.is_some());
        assert!(shell.sessions.is_empty());
    })
    .unwrap();
}

#[test]
fn navigating_home_cancels_a_late_link_on_the_same_page() {
    let cx = &mut TestAppContext::new();
    let (win, source, _) = work_window(cx, 1);
    click(
        &mut VisualTestContext::from_window(win.into(), cx),
        "home-activity",
    );
    win.update(cx, |shell, w, cx| {
        shell.resolve_home_link(
            source,
            move |db| {
                locked(db)?.bot_request_prompt(
                    &vorkspace_core::bot::RequestOrigin {
                        session: source,
                        message_id: "release-0".into(),
                    },
                    1,
                )
            },
            cx,
        );
        shell.show_home(w, cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |shell, _, cx| {
        assert_eq!(shell.workspace.active, None);
        assert!(shell.notification_chat(source, cx).is_none());
    })
    .unwrap();
}

#[test]
fn fresh_home_offers_real_setup_actions_without_starting_work() {
    let cx = &mut TestAppContext::new();
    let store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
    let win = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    Arc::new(Mutex::new(store)),
                    Vec::new(),
                    String::new(),
                    None,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    assert!(visual.debug_bounds("home-start").is_some());
    assert!(visual.debug_bounds("home-new-goal").is_none());
    assert!(visual.debug_bounds("home-new-task").is_some());
    click(visual, "home-providers");
    win.update(visual, |shell, w, cx| {
        assert_eq!(
            shell.pages.settings.as_ref().unwrap().read(cx).section,
            crate::settings::Section::Providers
        );
        shell.close_settings(w, cx);
    })
    .unwrap();
    visual.run_until_parked();
    click(visual, "home-new-bot");
    win.update(visual, |shell, _, cx| {
        assert!(shell.bot_manager().read(cx).creation_surface().is_some());
        assert!(shell.workspace.tabs.is_empty());
        assert!(locked(&shell.store).unwrap().sessions().unwrap().is_empty());
    })
    .unwrap();
}

#[test]
fn a_temporarily_unavailable_saved_bot_opens_home_and_keeps_its_tab() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = window_with_scale(cx, 80);
    win.update(cx, |shell, w, cx| {
        shell.close_title_tabs(&[a, b], None, w, cx);
        let saved = shell
            .workspace
            .app_pane(crate::workspace::AppPane::Bot("disconnected".into()))
            .unwrap();
        shell.workspace.open(saved);
        shell
            .bot_manager()
            .update(cx, |bots, _| bots.roster_loaded = false);
        shell.navigation_revision = 0;
        shell.restore_initial_navigation(cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |shell, _, cx| {
        assert!(shell.visible_tabs(cx).is_empty());
        assert_eq!(shell.workspace.tabs.len(), 1);
        assert_eq!(shell.workspace.active, None);
    })
    .unwrap();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    assert!(visual.debug_bounds("workspace-home").is_some());
}

#[test]
fn reconnecting_session_is_unavailable_until_the_runner_confirms_its_requests() {
    use vorkspace_runtime::runtime::{TurnTransition, Update};

    let cx = &mut TestAppContext::new();
    use_test_clock(cx);
    let (win, a, _) = window(cx);
    let (chat, rx) = win
        .update(cx, |shell, w, cx| {
            let chat = shell.sessions[&a].clone();
            let rx = chat.update(cx, |chat, cx| chat.inbox_fixture(cx));
            shell.show_home(w, cx);
            (chat, rx)
        })
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let key = format!("home-attention-{a}");
    assert!(visual.debug_bounds(&key).is_some());
    let previous = win
        .update(visual, |s, _, cx| s.attention(a, cx).unwrap())
        .unwrap();
    chat.update(visual, |c, cx| {
        c.project_inbox_update(
            Update {
                transition: TurnTransition::Reconnecting,
                ..Default::default()
            },
            cx,
        )
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-reconnecting").is_some());
    assert!(visual.debug_bounds("approval-allow").is_none());
    assert!(visual.debug_bounds(&key).is_none());

    chat.update(visual, |c, cx| {
        c.project_inbox_update(
            Update {
                reconnected: true,
                turn_ready: true,
                approvals: vec![vorkspace_core::agent::Approval {
                    id: "run".into(),
                    title: "Run the regression suite".into(),
                    detail: "cargo nextest run --cargo-profile verify -p vorkspace-desktop".into(),
                    can_remember: false,
                }],
                ..Default::default()
            },
            cx,
        )
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-reconnecting").is_none());
    assert!(visual.debug_bounds(&key).is_some());
    assert!(visual.debug_bounds("approval-allow").is_none());
    win.update(visual, |s, w, cx| {
        assert_eq!(s.pending_home_count(), 1);
        s.open_attention(&previous, w, cx);
        assert_eq!(s.workspace.active, None);
    })
    .unwrap();
    assert!(rx.try_recv().is_err());
    visual.run_until_parked();
    click(visual, &key);
    win.update(visual, |s, _, _| assert_eq!(s.workspace.active, Some(a)))
        .unwrap();
    settle_animations(win, visual);
    click(visual, "approval-deny");
    assert!(matches!(rx.try_recv().unwrap().decision, Decision::Deny));
    assert!(rx.try_recv().is_err());
}
