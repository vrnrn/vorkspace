use super::*;
use std::{sync::Mutex, time::Duration};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    provider_chat(cx, "codex")
}

fn provider_chat(cx: &mut TestAppContext, provider: &str) -> WindowHandle<Conversation> {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store.create(provider, "/tmp").unwrap();
    cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                view.loaded = true;
                view.summary.has_messages = true;
                view.set_running_for_test(true);
                view
            })
        })
        .unwrap()
    })
}

fn pending_question(id: &str) -> vorkspace_core::agent::Question {
    use vorkspace_core::agent::{Question, QuestionItem, QuestionOption};
    Question {
        id: id.to_owned(),
        title: "Compatibility".into(),
        auto_resolve_at: None,
        items: vec![QuestionItem {
            id: "releases".into(),
            prompt: "Which releases should the import support?".into(),
            multiple: false,
            allow_custom: true,
            options: ["Current", "Last two"]
                .into_iter()
                .map(|label| QuestionOption {
                    id: label.into(),
                    label: label.into(),
                    description: String::new(),
                })
                .collect(),
        }],
    }
}

fn click(visual: &mut VisualTestContext, window: WindowHandle<Conversation>, id: &str) {
    vorkspace_ui::clock::settle_animations(window, visual);
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("Missing {id}"));
    let center = visual.update(|w, _| {
        let viewport = w.viewport_size();
        assert!(
            bounds.top() >= px(0.) && bounds.bottom() <= viewport.height,
            "{id} outside {viewport:?}: {bounds:?}"
        );
        w.logical_to_platform_bounds(bounds).center()
    });
    visual.simulate_click(center, Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
}

#[test]
fn short_split_keeps_the_whole_request_reachable_in_both_kinds_of_chat() {
    use vorkui::{ScrollDelta, ScrollWheelEvent, point, size};
    for bot in [false, true] {
        let cx = &mut TestAppContext::new();
        vorkspace_ui::clock::use_test_clock(cx);
        let win = conversation(cx);
        let rx = win
            .update(cx, |view, w, cx| {
                w.set_ui_scale(0.8, cx);
                if bot {
                    view.configure_bot(
                        &vorkspace_core::bot::Bot {
                            name: "Chief".into(),
                            ..Default::default()
                        },
                        "/tmp".into(),
                        cx,
                    );
                }
                let rx = view.inbox_fixture(cx);
                view.approvals.front_mut().unwrap().detail = "A long command argument\n".repeat(12);
                view.reveal_decision(w, cx);
                rx
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        visual.simulate_resize(size(px(500.), px(144.)));
        visual.run_until_parked();
        let reach = |visual: &mut VisualTestContext, selector: &str| {
            for _ in 0..7 {
                vorkspace_ui::clock::settle_animations(win, visual);
                let target = visual.debug_bounds(selector).unwrap();
                let viewport = visual.update(|w, _| w.viewport_size());
                if target.top() >= px(0.) && target.bottom() <= viewport.height {
                    break;
                }
                let delta = if target.top() < px(0.) { 60. } else { -60. };
                visual.simulate_event(ScrollWheelEvent {
                    position: point(px(3.), px(60.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                    modifiers: Default::default(),
                });
                visual.run_until_parked();
            }
            click(visual, win, selector);
        };
        reach(visual, "question-option-0-1");
        reach(visual, "question-answer");
        assert!(
            matches!(rx.try_recv().unwrap().decision, Decision::Answer(a) if a == vec![vec!["Last two releases"]])
        );
        reach(visual, "approval-deny");
        assert!(matches!(rx.try_recv().unwrap().decision, Decision::Deny));
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn chief_teammates_working_and_ordinary_chats_answer_live_questions_and_permissions_in_place() {
    use vorkspace_core::bot::Bot;
    use vorkspace_runtime::runtime::Update;
    for (source, provider) in [
        ("Chief", "codex"),
        ("River", "claude"),
        ("Working", "codex"),
        ("Standalone", "claude"),
    ] {
        let cx = &mut TestAppContext::new();
        let win = provider_chat(cx, provider);
        let (tx, rx) = std::sync::mpsc::channel();
        win.update(cx, |view, w, cx| {
            w.set_ui_scale(0.8, cx);
            match source {
                "Chief" | "River" => {
                    let bot = Bot {
                        name: source.into(),
                        ..Default::default()
                    };
                    view.configure_bot(&bot, "/tmp".into(), cx);
                    view.set_main_bot((source == "Chief").then_some(bot.id.as_str()));
                    assert_eq!(
                        view.settings.bot.as_ref().unwrap().main_bot,
                        source == "Chief"
                    );
                }
                "Working" => {
                    view.assignment = Some(Assignment {
                        owner: "Chief".into(),
                        ticket: None,
                        state: crate::conversation::AssignmentState::Running,
                    });
                    // A provider can ask before the first saved transcript row.
                    view.summary.has_messages = false;
                }
                _ => {}
            }
            view.turn.connect_for_test(tx);
            let files = Approval {
                id: "files".into(),
                title: "Allow file changes?".into(),
                detail: "/tmp/example.txt".into(),
                can_remember: false,
            };
            let network = Approval {
                id: "network".into(),
                title: "Allow a connection?".into(),
                detail: "Connect to index.crates.io over HTTPS".into(),
                can_remember: false,
            };
            view.project_inbox_update(
                Update {
                    turn_ready: true,
                    approvals: vec![files, network],
                    questions: vec![
                        pending_question("compatibility"),
                        pending_question("secondary"),
                    ],
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.pending_notification_inputs(cx).len(), 4);
        })
        .unwrap();
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        visual.simulate_resize(vorkui::size(px(590.), px(460.)));
        visual.run_until_parked();
        click(visual, win, "question-option-0-1");
        click(visual, win, "provider-next");
        click(visual, win, "question-option-0-0");
        click(visual, win, "provider-approvals");
        click(visual, win, "provider-next");
        assert!(
            rx.try_recv().is_err(),
            "{source} switching requests sent a reply"
        );
        assert!(visual.debug_bounds("approval-session").is_none());
        click(visual, win, "approval-deny");
        let denied = rx.try_recv().unwrap();
        assert_eq!(denied.id, "network");
        assert!(matches!(denied.decision, Decision::Deny));
        click(visual, win, "provider-questions");
        click(visual, win, "question-answer");
        let second = rx.try_recv().unwrap();
        assert_eq!(second.id, "secondary");
        assert!(matches!(second.decision,Decision::Answer(a) if a == vec![vec!["Current"]]));
        click(visual, win, "question-answer");
        let first = rx.try_recv().unwrap();
        assert_eq!(first.id, "compatibility");
        assert!(matches!(first.decision,Decision::Answer(a) if a == vec![vec!["Last two"]]));
        click(visual, win, "approval-allow");
        let allowed = rx.try_recv().unwrap();
        assert_eq!(allowed.id, "files");
        assert!(matches!(allowed.decision, Decision::Allow));
        assert!(rx.try_recv().is_err());
        assert!(visual.debug_bounds("approval-shelf").is_none());
        assert!(visual.debug_bounds("question-answer").is_none());
        win.read_with(visual, |view, cx| {
            assert!(!view.needs_approval());
            assert!(view.pending_notification_inputs(cx).is_empty());
            assert!(view.responding());
            assert_eq!(view.assignment.is_some(), source == "Working");
        })
        .unwrap();
    }
}

fn request(id: &str, can_remember: bool) -> Approval {
    Approval {
        id: id.into(),
        title: "Run a command?".into(),
        detail: "git status --short".into(),
        can_remember,
    }
}

#[test]
fn opening_a_waiting_approval_focuses_its_group_and_keyboard_decides_only_explicitly() {
    let cx = &mut TestAppContext::new();
    let win = conversation(cx);
    let (tx, rx) = std::sync::mpsc::channel();
    win.update(cx, |view, window, cx| {
        view.turn.connect_for_test(tx);
        view.approvals.push_back(request("command", false));
        view.focus_pending_approval(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    vorkspace_ui::clock::settle_animations(win, visual);
    assert!(visual.update(|w, _| w.debug_focused("approval-request")));
    let key = crate::controls::press_key;
    key(visual, "enter");
    assert!(rx.try_recv().is_err());
    key(visual, "tab");
    assert!(visual.update(|w, _| w.debug_focused("approval-deny")));
    key(visual, "tab");
    assert!(visual.update(|w, _| w.debug_focused("approval-allow")));
    assert!(rx.try_recv().is_err());
    key(visual, "enter");
    let sent = rx.try_recv().unwrap();
    assert_eq!(sent.id, "command");
    assert!(matches!(sent.decision, Decision::Allow));
    assert!(rx.try_recv().is_err());
}

#[test]
fn reconnect_hides_the_old_controls_and_replaces_the_displayed_decision() {
    use vorkspace_runtime::runtime::{TurnTransition, Update};
    let cx = &mut TestAppContext::new();
    let win = conversation(cx);
    let (tx, rx) = std::sync::mpsc::channel();
    win.update(cx, |view, _, cx| {
        view.turn.connect_for_test(tx);
        view.project_inbox_update(
            Update {
                approvals: vec![request("cmd", false)],
                ..Default::default()
            },
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    vorkspace_ui::clock::settle_animations(win, visual);
    let previous = win
        .update(visual, |view, _, cx| {
            let previous = view.approval_ui.current.borrow().clone().unwrap();
            view.project_inbox_update(
                Update {
                    transition: TurnTransition::Reconnecting,
                    ..Default::default()
                },
                cx,
            );
            view.decide_displayed(&previous, Decision::Allow, cx);
            previous
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("approval-allow").is_none());
    assert!(rx.try_recv().is_err());
    win.update(visual, |view, _, cx| {
        view.project_inbox_update(
            Update {
                reconnected: true,
                turn_ready: true,
                approvals: vec![request("cmd", false)],
                ..Default::default()
            },
            cx,
        );
    })
    .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(win, visual);
    win.update(visual, |view, _, cx| {
        view.decide_displayed(&previous, Decision::Allow, cx);
        assert!(view.needs_approval());
    })
    .unwrap();
    assert!(rx.try_recv().is_err());
    click(visual, win, "approval-deny");
    let answer = rx.try_recv().unwrap();
    assert_eq!(answer.id, "cmd");
    assert!(matches!(answer.decision, Decision::Deny));
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_recycled_approval_id_does_not_authorize_changes_or_later_turns() {
    let cx = &mut TestAppContext::new();
    let win = conversation(cx);
    let (tx, rx) = std::sync::mpsc::channel();
    let (replacement_tx, replacement) = std::sync::mpsc::channel();
    win.update(cx, |view, _, cx| {
        view.turn.connect_for_test(tx);
        view.approvals.push_back(request("file", false));
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    vorkspace_ui::clock::settle_animations(win, visual);
    win.update(visual, |view, _, cx| {
        let shown = view.approval_ui.current.borrow().clone().unwrap();
        view.approvals[0].detail = "Update a different folder".into();
        view.decide_displayed(&shown, Decision::Allow, cx);
        assert!(rx.try_recv().is_err());
        assert_eq!(view.approvals.len(), 1);
        view.approvals[0] = shown.request.clone();
        view.turn.connect_for_test(replacement_tx);
        view.decide_displayed(&shown, Decision::Allow, cx);
        assert!(replacement.try_recv().is_err());
        assert_eq!(view.approvals.len(), 1);
        cx.notify();
    })
    .unwrap();
    visual.run_until_parked();
    click(visual, win, "approval-deny");
    let sent = replacement.try_recv().unwrap();
    assert_eq!(sent.id, "file");
    assert!(matches!(sent.decision, Decision::Deny));
    assert!(replacement.try_recv().is_err());
}

#[test]
fn approval_shelf_slides_up_without_moving_the_composer_or_replaying_on_redraw() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    let input = visual.debug_bounds("composer-box").unwrap();
    window
        .update(visual, |view, _, cx| {
            view.approvals.clear();
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    window
        .update(visual, |view, _, cx| {
            view.approvals.push_back(request("first", true));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let start = visual.debug_bounds("approval-shelf").unwrap();
    assert!((start.top() - input.top()).abs() < px(1.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

    window
        .update(visual, |view, _, cx| {
            view.approval_ui.elapsed(Duration::from_millis(40));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let middle = visual.debug_bounds("approval-shelf").unwrap();
    assert!(middle.top() < start.top() - px(5.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

    window
        .update(visual, |view, _, cx| {
            view.approval_ui.elapsed(Duration::from_secs(1));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let settled = visual.debug_bounds("approval-shelf").unwrap();
    assert!(settled.top() < middle.top() - px(5.));
    assert_eq!(settled.bottom(), input.top());
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
    window.update(visual, |_, _, cx| cx.notify()).unwrap();
    visual.refresh().unwrap();
    assert_eq!(visual.debug_bounds("approval-shelf").unwrap(), settled);
    vorkspace_ui::clock::use_test_clock(cx);
    window
        .update(visual, |view, _, cx| {
            view.approvals.clear();
            view.approvals.push_back(request("approval", true));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("approval-shelf").unwrap().size.height > px(60.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
}

#[test]
fn approval_shelf_buttons_resolve_each_request_with_the_selected_decision() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let (send, receive) = std::sync::mpsc::channel();
    window
        .update(cx, |view, _, cx| {
            view.turn.connect_for_test(send);
            view.approvals.extend([
                request("once", true),
                request("session", true),
                request("denied", false),
            ]);
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    for (button, id) in [
        ("approval-allow", "once"),
        ("approval-session", "session"),
        ("approval-deny", "denied"),
    ] {
        if id == "denied" {
            assert!(visual.debug_bounds("approval-session").is_none());
        }
        vorkspace_ui::clock::settle_animations(window, visual);
        let bounds = visual.debug_bounds(button).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        visual.refresh().unwrap();
        let control = receive.try_recv().unwrap();
        assert_eq!(control.id, id);
        assert!(matches!(
            (id, control.decision),
            ("once", Decision::Allow) | ("session", Decision::Session) | ("denied", Decision::Deny)
        ));
        assert!(receive.try_recv().is_err());
    }
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("approval-shelf").is_none());
    window
        .read_with(visual, |view, _| assert!(view.approvals.is_empty()))
        .unwrap();
}
