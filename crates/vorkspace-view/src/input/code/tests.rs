use super::*;
use vorkui::{WindowBounds, WindowOptions};
#[test]
fn wrapped_editor_keeps_unicode_selection_visual_navigation_and_resize_in_sync() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        bind(cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(400.), px(240.)),
                ))),
                ..Default::default()
            },
            |_, cx| cx.new_entity(Input::viewer),
        )
        .unwrap()
    });
    let text = format!("{}🙂漢字\nsecond line\n", "word ".repeat(30));
    window
        .update(cx, |i, w, cx| {
            w.focus(&i.focus, cx);
            i.set_text(text.clone(), cx);
            i.move_to(0, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    let height = window
        .update(cx, |i, _, _| {
            let geometry = &i.code.as_ref().unwrap().geometry;
            assert!(geometry.tops[1] - geometry.tops[0] > i.line_height * 2.);
            for (at, _) in text
                .char_indices()
                .take_while(|(at, _)| *at < text.find('\n').unwrap())
            {
                assert_eq!(i.code_index(i.code_position(at)), at, "UTF-8 offset {at}");
            }
            geometry.total()
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "down");
    window
        .update(cx, |i, _, _| {
            assert_eq!(
                i.cursor_location().0,
                1,
                "Down moves within a wrapped logical line"
            );
            assert!(i.cursor() > 0);
            assert_eq!(
                i.code_position(i.cursor()).y,
                px(TOP_PADDING + i.line_height)
            );
        })
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(260.), px(240.)));
    cx.refresh().unwrap();
    window
        .update(cx, |i, _, cx| {
            assert!(i.code.as_ref().unwrap().geometry.total() > height);
            i.set_word_wrap(false, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    window
        .update(cx, |i, _, _| {
            assert_eq!(i.content.as_str(), text);
            assert_eq!(
                i.code.as_ref().unwrap().geometry.tops[1] - TOP_PADDING,
                i.line_height
            );
        })
        .unwrap();
}

#[test]
fn dragging_the_scrollbar_keeps_the_selection_and_does_not_edit() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        bind(cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(400.), px(240.)),
                ))),
                ..Default::default()
            },
            |_, cx| cx.new_entity(Input::viewer),
        )
        .unwrap()
    });
    let text: String = (0..200).map(|n| format!("line {n}\n")).collect();
    window
        .update(cx, |input, w, cx| {
            w.focus(&input.focus, cx);
            input.reload_file(text.clone().into(), false, cx);
            input.select_range(2..4, cx);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let rail = window
        .update(visual, |input, _, _| {
            input.code.as_ref().unwrap().rail.unwrap()
        })
        .unwrap();
    let from = point(rail.left() + px(8.), rail.top() + px(4.));
    let to = point(from.x, rail.bottom() - px(1.));
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    visual.run_until_parked();
    window
        .update(visual, |input, _, _| {
            assert_eq!(input.content.as_str(), text);
            assert_eq!(input.selection_range(), 2..4);
            assert!(input.scroll_y > px(3500.));
            assert!(input.code.as_ref().unwrap().drag_offset.is_none());
            assert!(!input.dragging);
        })
        .unwrap();
}
#[test]
fn viewer_ignores_editing_and_keeps_its_viewport_bounded() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        bind(cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(400.), px(240.)),
                ))),
                ..Default::default()
            },
            |_, cx| cx.new_entity(Input::viewer),
        )
        .unwrap()
    });
    window
        .update(cx, |input, w, cx| {
            w.focus(&input.focus, cx);
            input.set_text((0..10_000).map(|n| format!("line {n}: 🙂\n")).collect(), cx);
            input.move_to(0, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    window
        .update(cx, |input, _, _| {
            assert!(input.code.as_ref().unwrap().visible.len() < 20);
            assert_eq!(input.cursor_location(), (1, 1));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "alt-delete");
    window
        .update(cx, |input, _, cx| {
            assert_eq!(input.selection, 0..0);
            input.select_range(0..6, cx);
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-c");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("line 0")
    );
    cx.simulate_keystrokes(window.into(), "x enter backspace cmd-z cmd-shift-z");
    window
        .update(cx, |input, w, cx| {
            let source = input.content.clone();
            input.replace_and_mark_text_in_range(None, "漢", None, w, cx);
            input.replace_text_in_range(None, "漢字", w, cx);
            assert_eq!(input.content, source);
            assert!(input.content.starts_with("line 0: 🙂"));
            input.move_to(input.content.len(), cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    window
        .update(cx, |i, _, cx| {
            assert!(i.scroll_y > px(100_000.));
            let code = i.code.as_mut().unwrap();
            assert!(code.visible.len() < 20);
            i.scroll_y = px(0.);
            code.reveal = false;
            cx.notify();
        })
        .unwrap();
    cx.refresh().unwrap();
    window
        .update(cx, |input, _, _| {
            assert_eq!(
                input.scroll_y,
                px(0.),
                "navigation and scrolling stay independent"
            );
        })
        .unwrap();
}
