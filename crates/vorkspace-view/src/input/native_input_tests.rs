use super::*;
use vorkui::{TestAppContext, WindowBounds, WindowHandle, WindowOptions};

#[test]
fn translucency_changes_preserve_field_ink_and_draft_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        let mut preferences = vorkspace_ui::preferences::Preferences::default();
        vorkspace_ui::theme::configure(&preferences);
        let field = cx.new_entity(|cx| {
            Input::field(
                "Search",
                "Search models",
                vorkspace_ui::theme::content(0.35),
                cx,
            )
        });
        let composer = cx.new_entity(Input::new);
        let original_ink = field
            .read(cx)
            .text_color(true, vorkspace_ui::theme::content(1.));
        field.update(cx, |input, cx| {
            input.set_text("unfinished 🙂 draft".into(), cx);
            input.selection = 0..10;
        });
        for body_glass in [false, true] {
            preferences.body_glass = body_glass;
            vorkspace_ui::theme::configure(&preferences);
            let input = field.read(cx);
            assert_eq!(
                input.text_color(true, vorkspace_ui::theme::content(1.)),
                vorkspace_ui::theme::content(0.35)
            );
            assert_eq!(
                input.text_color(false, vorkspace_ui::theme::content(1.)),
                vorkspace_ui::theme::content(1.)
            );
            assert_eq!(
                composer
                    .read(cx)
                    .text_color(true, vorkspace_ui::theme::content(1.)),
                vorkspace_ui::theme::content(0.4)
            );
            assert_eq!(input.content, "unfinished 🙂 draft");
            assert_eq!(input.selection, 0..10);
            assert_eq!(
                input.text_color(true, vorkspace_ui::theme::content(1.)),
                original_ink,
            );
        }
        vorkspace_ui::theme::configure(&Default::default());
    });
}

fn field(cx: &mut TestAppContext, single_line: bool) -> WindowHandle<Input> {
    let window = cx.update(|cx| {
        bind(cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(260.), px(100.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new_entity(if single_line {
                    Input::search
                } else {
                    Input::new
                })
            },
        )
        .unwrap()
    });
    window
        .update(cx, |input, w, cx| w.focus(&input.focus, cx))
        .unwrap();
    cx.refresh().unwrap();
    window
}
#[test]
fn bounded_textarea_wheel_scroll_survives_repaint_and_typing_reveals_caret() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    window
        .update(cx, |input, _, cx| {
            input.height = 60.;
            input.min_height = 60.;
            input.max_height = 60.;
            input.set_text("Read each line of these instructions.\n".repeat(30), cx);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let (before, position) = window
        .update(visual, |input, _, _| {
            (input.scroll_y, input.bounds.unwrap().center())
        })
        .unwrap();
    assert!(before > px(80.));
    visual.simulate_event(vorkui::ScrollWheelEvent {
        position,
        delta: vorkui::ScrollDelta::Pixels(point(px(0.), px(80.))),
        modifiers: Default::default(),
    });
    visual.run_until_parked();
    let scrolled = window
        .update(visual, |input, _, _| {
            assert!(input.manual_scroll);
            input.scroll_y
        })
        .unwrap();
    assert!(scrolled < before);
    window.update(visual, |_, _, cx| cx.notify()).unwrap();
    visual.run_until_parked();
    assert_eq!(
        window.update(visual, |input, _, _| input.scroll_y).unwrap(),
        scrolled
    );
    visual.simulate_input("Additional instruction");
    visual.run_until_parked();
    window
        .update(visual, |input, _, _| {
            assert!(!input.manual_scroll);
            assert!(input.scroll_y > scrolled);
        })
        .unwrap();
}
#[test]
fn field_limits_and_disabled_editing_preserve_text() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, true);
    window
        .update(cx, |input, _, _| input.set_max_chars(48))
        .unwrap();
    replace(window, &format!("{}🙂🙂", "a".repeat(45)), cx);
    window
        .update(cx, |input, _, _| {
            assert_eq!(input.content.encode_utf16().count(), 47);
            input.set_read_only(true);
        })
        .unwrap();
    replace(window, "must not replace while signing in", cx);
    window
        .update(cx, |input, _, _| {
            assert_eq!(input.content.encode_utf16().count(), 47)
        })
        .unwrap();
}
fn replace(window: WindowHandle<Input>, text: &str, cx: &mut TestAppContext) {
    window
        .update(cx, |input, w, cx| {
            input.select_all(&SelectAll, w, cx);
            input.replace_text_in_range(None, text, w, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
}
fn selected(input: &Entity<Input>, cx: &TestAppContext) -> String {
    input.read_with(cx, |i, _| i.content[i.selection.clone()].to_string())
}

#[test]
fn prompt_suggestion_is_only_a_hint_until_accepted_and_edits_retire_it() {
    let cx = &mut TestAppContext::new();
    let window = field(cx, false);
    let hint = "Test the café index 🙂";
    let offer = |cx: &mut TestAppContext| {
        window
            .update(cx, |input, _, cx| {
                input.bot_composer("Mira", cx);
                input.suggest_prompt(hint.into(), cx);
            })
            .unwrap();
        cx.run_until_parked();
    };
    let check = |cx: &mut TestAppContext, expected: &str, display: &str| {
        cx.run_until_parked();
        window
            .update(cx, |input, _, _| {
                assert_eq!(input.content, expected);
                assert_eq!(input.display_text().0, display);
                assert_eq!(input.selection, expected.len()..expected.len());
            })
            .unwrap();
    };
    for key in ["tab", "right"] {
        offer(cx);
        check(cx, "", hint);
        cx.simulate_keystrokes(window.into(), key);
        check(cx, hint, hint);
        cx.simulate_keystrokes(window.into(), "cmd-z");
        check(cx, "", "Message Mira");
    }
    offer(cx);
    cx.simulate_keystrokes(window.into(), "escape");
    check(cx, "", "Message Mira");
    offer(cx);
    cx.simulate_keystrokes(window.into(), "a");
    offer(cx);
    check(cx, "a", "a");
    cx.simulate_keystrokes(window.into(), "backspace");
    check(cx, "", "Message Mira");
}

#[test]
fn the_accessibility_tree_describes_a_prompt_suggestion_without_changing_the_value() {
    let cx = &mut TestAppContext::new();
    let window = field(cx, false);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.activate_accessibility();
    let field_aria = |visual: &mut vorkui::VisualTestContext| {
        visual.run_until_parked();
        visual.update(|w, _| {
            let tree: serde_json::Value =
                serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .find(|node| node["aria"]["role"] == "MultilineTextInput")
                .unwrap()["aria"]
                .clone()
        })
    };
    for key in ["escape", "tab"] {
        window
            .update(visual, |input, _, cx| {
                input.suggest_prompt("Run tests".into(), cx)
            })
            .unwrap();
        let aria = field_aria(visual);
        assert!(aria["value"].is_null());
        let hint = aria["description"].as_str().unwrap();
        for word in ["Run tests", "Tab", "Right Arrow", "Escape"] {
            assert!(hint.contains(word), "{hint}");
        }
        visual.simulate_keystrokes(key);
        let aria = field_aria(visual);
        assert!(aria["description"].is_null());
        assert_eq!(
            aria["value"].as_str(),
            (key == "tab").then_some("Run tests")
        );
    }
}

#[test]
fn inline_commands_preserve_text_geometry_wrapping_and_clipboard() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    let input = window.root(cx).unwrap();
    window
        .update(cx, |i, _, cx| i.enable_inline_commands(cx))
        .unwrap();
    let (name, icon) = ("plan", "ai-idea");
    let text = format!(
        "/{name} café 🙂\nA long prompt that wraps across several visual lines and keeps the full input width."
    );
    replace(window, &text, cx);
    input.read_with(cx, |i, _| {
        let layout = i.command_layout().unwrap();
        assert_eq!(layout.mode.icon(), icon);
        assert!(i.position(1).x >= px(14.));
        assert_eq!(i.position(name.len() + 2).y, px(0.));
        assert!(i.has_message_text());
        for (at, _) in text.char_indices().skip(1) {
            assert_eq!(i.index(i.position(at)), at, "{name}: offset {at}");
        }
        let next_line = text.find('\n').unwrap() + 1;
        assert_eq!(i.position(next_line).x, px(0.));
        assert!(!i.lines[1].wrap_boundaries().is_empty());
    });
    cx.simulate_keystrokes(window.into(), "cmd-a cmd-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(text.as_str())
    );
    replace(window, "/plan ", cx);
    assert!(!input.read_with(cx, |i, _| i.has_message_text()));
    replace(window, "/ plan", cx);
    assert!(input.read_with(cx, |i, _| i.command_layout().is_none()
        && i.has_message_text()));
}

#[test]
fn retained_inline_mode_keeps_placeholder_caret_and_ime_in_sync() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    let input = window.root(cx).unwrap();
    window
        .update(cx, |i, _, cx| {
            i.enable_inline_commands(cx);
            i.selected_command(Some(Command::Plan), cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    input.read_with(cx, |i, _| {
        assert!(i.content.is_empty());
        assert!(i.position(0).x > px(14.));
        assert_eq!(i.index(i.position(0)), 0);
        assert!(!i.has_message_text());
    });
    window
        .update(cx, |i, w, cx| {
            i.replace_and_mark_text_in_range(None, "日本", Some(2..2), w, cx);
        })
        .unwrap();
    cx.refresh().unwrap();
    input.read_with(cx, |i, _| {
        assert!(i.is_composing());
        assert_eq!(i.index(i.position("日本".len())), "日本".len());
    });
    window
        .update(cx, |i, w, cx| {
            i.replace_text_in_range(None, "日本語", w, cx);
            assert_eq!(i.content.as_str(), "日本語");
            assert_eq!(i.take(cx).as_deref(), Some("日本語"));
        })
        .unwrap();
}

#[test]
fn keyboard_selection_dispatches_in_search_and_composer() {
    let cx = &mut vorkui::TestAppContext::new();
    let modifier = "cmd";
    let word_modifier = "alt";
    let start = "cmd-left";
    let end = "cmd-right";
    let select_start = "cmd-shift-left";
    let select_end = "cmd-shift-right";
    for single_line in [true, false] {
        let window = field(cx, single_line);
        let input = window.root(cx).unwrap();
        replace(window, "alpha café omega", cx);
        cx.simulate_keystrokes(window.into(), select_start);
        assert_eq!(selected(&input, cx), "alpha café omega");
        assert!(input.read_with(cx, |i, _| i.reversed));
        cx.simulate_keystrokes(
            window.into(),
            &format!("right {word_modifier}-shift-left {modifier}-c"),
        );
        assert_eq!(selected(&input, cx), "omega");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("omega")
        );
        cx.simulate_keystrokes(
            window.into(),
            &format!("{start} shift-right shift-left {select_end}"),
        );
        assert_eq!(selected(&input, cx), "alpha café omega");
        assert!(!input.read_with(cx, |i, _| i.reversed));
        cx.simulate_keystrokes(window.into(), &format!("{end} {word_modifier}-backspace"));
        assert_eq!(
            input.read_with(cx, |i, _| i.content.to_string()),
            "alpha café "
        );
        replace(window, "café e\u{301}🙂", cx);
        cx.simulate_keystrokes(window.into(), "shift-left shift-left");
        assert_eq!(selected(&input, cx), "e\u{301}🙂");
        cx.simulate_input(window.into(), "X");
        assert_eq!(input.read_with(cx, |i, _| i.content.to_string()), "café X");
    }
}

#[test]
fn multiline_line_and_document_selection_preserve_the_anchor() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    let input = window.root(cx).unwrap();
    replace(window, "first line\nsecond word\nlast line", cx);
    let (start, end, select_start, select_end, doc_start, doc_end) = (
        "cmd-left",
        "cmd-right",
        "cmd-shift-left",
        "cmd-shift-right",
        "cmd-up",
        "cmd-shift-down",
    );
    cx.simulate_keystrokes(window.into(), &format!("{start} up {end} {select_start}"));
    assert_eq!(selected(&input, cx), "second word");
    cx.simulate_keystrokes(window.into(), &format!("left {select_end}"));
    assert_eq!(selected(&input, cx), "second word");
    cx.simulate_keystrokes(window.into(), "left shift-down");
    assert_eq!(selected(&input, cx), "second word\n");
    cx.simulate_keystrokes(window.into(), &format!("{doc_start} {doc_end}"));
    assert_eq!(selected(&input, cx), "first line\nsecond word\nlast line");
    replace(
        window,
        "A long composer line that wraps around the field width several times to check visual line selection.",
        cx,
    );
    assert!(input.read_with(cx, |i, _| !i.lines[0].wrap_boundaries().is_empty()));
    cx.simulate_keystrokes(window.into(), select_start);
    let last_visual_line = selected(&input, cx);
    assert!(
        last_visual_line.ends_with("selection.")
            && last_visual_line.len() < input.read_with(cx, |i, _| i.content.len())
    );
}

#[test]
fn replacing_a_scrolled_single_line_or_widening_it_reveals_the_whole_value() {
    let cx = &mut TestAppContext::new();
    let window = field(cx, true);
    let input = window.root(cx).unwrap();
    let long = "A long search query with several words and a surname".repeat(2);
    replace(window, &long, cx);
    assert!(input.read_with(cx, |i, _| i.scroll_x) > px(0.));
    replace(window, "Jamie", cx);
    input.read_with(cx, |i, _| {
        assert_eq!(i.scroll_x, px(0.));
        assert_eq!(i.content, "Jamie");
    });
    replace(window, &long, cx);
    assert!(input.read_with(cx, |i, _| i.scroll_x) > px(0.));
    let v = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    v.simulate_resize(size(px(1300.), px(100.)));
    v.run_until_parked();
    assert_eq!(input.read_with(v, |i, _| i.scroll_x), px(0.));
}

#[test]
fn search_repaints_keep_placeholder_still_and_long_queries_scroll_horizontally() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, true);
    let input = window.root(cx).unwrap();
    let bounds = input.read_with(cx, |i, _| i.bounds.unwrap());
    for _ in 0..12 {
        cx.refresh().unwrap();
        input.read_with(cx, |i, _| {
            assert_eq!(
                i.scroll_y,
                px(0.),
                "placeholder must stay on the same baseline"
            );
            assert_eq!(i.bounds.unwrap(), bounds);
        });
    }
    replace(window, &"a long search query 🙂 ".repeat(20), cx);
    input.read_with(cx, |i, _| {
        assert_eq!(i.scroll_y, px(0.));
        assert!(i.scroll_x > px(0.));
        assert_eq!(i.lines.len(), 1);
        assert!(i.lines[0].wrap_boundaries().is_empty());
        let caret = i.position(i.cursor()).x - i.scroll_x;
        assert!(caret >= px(0.) && caret < bounds.size.width);
        let click = bounds.origin + point(px(30.), px(10.));
        let at = i.mouse_index(click);
        assert!(at > 0 && i.content.is_char_boundary(at));
    });
    cx.simulate_keystrokes(window.into(), "cmd-left");
    cx.refresh().unwrap();
    assert_eq!(input.read_with(cx, |i, _| i.scroll_x), px(0.));
    replace(window, "first\nsecond\r\nthird", cx);
    assert_eq!(
        input.read_with(cx, |i, _| i.content.to_string()),
        "first second third"
    );
    replace(window, "", cx);
    for _ in 0..6 {
        cx.refresh().unwrap();
        assert_eq!(
            input.read_with(cx, |i, _| (i.scroll_x, i.scroll_y)),
            (px(0.), px(0.))
        );
    }
}

#[test]
fn ime_replacement_and_grapheme_deletion() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| cx.new_entity(Input::new))
            .unwrap()
    });
    window
        .update(cx, |input, w, cx| {
            input.replace_text_in_range(None, "a🙂", w, cx);
            input.replace_and_mark_text_in_range(None, "に", Some(1..1), w, cx);
            assert!(input.is_composing());
            assert_eq!(input.content.as_str(), "a🙂に");
            assert!(
                input.take(cx).is_none(),
                "Enter during composition must not submit"
            );
            input.replace_and_mark_text_in_range(None, "日本", Some(2..2), w, cx);
            assert_eq!(input.content.as_str(), "a🙂日本");
            assert_eq!(input.selected_text_range(false, w, cx).unwrap().range, 5..5);
            input.replace_text_in_range(None, "日本語", w, cx);
            assert!(!input.is_composing());
            assert_eq!(input.content.as_str(), "a🙂日本語");
            input.select_all(&SelectAll, w, cx);
            input.replace_text_in_range(None, "e\u{301}🙂", w, cx);
            input.backspace(&Backspace, w, cx);
            assert_eq!(input.content.as_str(), "e\u{301}");
            input.backspace(&Backspace, w, cx);
            assert!(input.content.is_empty());
            input.set_text("🇨🇦e\u{301}👩‍💻".into(), cx);
            input.select_range("🇨".len().."🇨".len(), cx);
            input.right(&Right, w, cx);
            assert_eq!(input.cursor(), "🇨🇦".len());
            input.right(&Right, w, cx);
            assert_eq!(input.cursor(), "🇨🇦e\u{301}".len());
            input.delete(&Delete, w, cx);
            assert_eq!(input.content.as_str(), "🇨🇦e\u{301}");
            input.select_all(&SelectAll, w, cx);
            input.replace_text_in_range(None, "line one\nline two", w, cx);
            assert_eq!(input.take(cx).as_deref(), Some("line one\nline two"));
        })
        .unwrap();
}

#[test]
fn hover_cursor_composer_empty_filled_and_repaint() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    let cx = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    for (bot, text) in [
        (false, ""),
        (false, "unfinished 🙂 draft"),
        (true, ""),
        (true, "Bot draft"),
    ] {
        window
            .update(cx, |i, _, cx| {
                if bot {
                    i.bot_composer("Fixture", cx);
                }
                i.set_text(text.into(), cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        let bounds = window.update(cx, |i, _, _| i.bounds.unwrap()).unwrap();
        cx.simulate_mouse_move(bounds.center(), None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.cursor_style(), CursorStyle::IBeam);
        cx.refresh().unwrap();
        assert_eq!(cx.cursor_style(), CursorStyle::IBeam);
        cx.simulate_mouse_move(point(px(1000.), px(1000.)), None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.cursor_style(), CursorStyle::Arrow);
    }
}

#[test]
fn hover_cursor_file_editor_text_gutter_rail_and_background() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| cx.new_entity(Input::viewer))
            .unwrap()
    });
    window
        .update(cx, |i, _, cx| i.set_text("fn main() {}\n".repeat(80), cx))
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|w, _| w.activate_window());
    visual.run_until_parked();
    for scale in [1., 1.5, 1.] {
        visual.update(|w, cx| w.set_ui_scale(scale, cx));
        visual.simulate_resize(size(px(700.), px(500.)));
        visual.run_until_parked();
        let bounds = window.update(visual, |i, _, _| i.bounds.unwrap()).unwrap();
        for (position, expected) in [
            (bounds.center(), CursorStyle::IBeam),
            (
                point(bounds.left() - px(25.), bounds.top() + px(10.)),
                CursorStyle::Arrow,
            ),
            (
                point(bounds.right() + px(8.), bounds.top() + px(10.)),
                CursorStyle::Arrow,
            ),
            (bounds.center(), CursorStyle::IBeam),
            (point(px(1000.), px(1000.)), CursorStyle::Arrow),
        ] {
            visual.simulate_mouse_move(
                point(position.x * scale, position.y * scale),
                None,
                Default::default(),
            );
            visual.run_until_parked();
            assert_eq!(
                visual.cursor_style(),
                expected,
                "scale={scale}, position={position:?}"
            );
            visual.refresh().unwrap();
            assert_eq!(visual.cursor_style(), expected);
        }
    }
}

struct CachedCursorFixture {
    input: Entity<Input>,
    show: bool,
}
impl Render for CachedCursorFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().when(self.show, |d| {
            d.child(
                self.input
                    .clone()
                    .cached(vorkui::StyleRefinement::default().w_full().h(px(18.))),
            )
        })
    }
}

#[test]
fn hover_cursor_stationary_cached_composer_replacement() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            let input = cx.new_entity(Input::new);
            cx.new_entity(|_| CachedCursorFixture { input, show: false })
        })
        .unwrap()
    });
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|w, _| w.activate_window());
    visual.simulate_mouse_move(point(px(10.), px(10.)), None, Default::default());
    for show in [true, true, false, true, false] {
        window
            .update(visual, |fixture, _, cx| {
                fixture.show = show;
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(
            visual.cursor_style(),
            if show {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            }
        );
    }
    visual.deactivate_window();
    window
        .update(visual, |fixture, _, cx| {
            fixture.show = true;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(
        visual.cursor_style(),
        CursorStyle::Arrow,
        "inactive repaint cannot take cursor ownership"
    );
    visual.update(|w, _| w.activate_window());
    visual.run_until_parked();
    assert_eq!(visual.cursor_style(), CursorStyle::IBeam);
}

#[test]
fn synthetic_paste_reaches_focused_input_without_moving_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, true);
    window
        .update(cx, |input, window, cx| {
            assert!(input.focus.is_focused(window));
            cx.write_to_clipboard(ClipboardItem::new_string(
                "synthetic insertion fixture".into(),
            ));
            input.paste(&Paste, window, cx);
            assert_eq!(input.content.as_str(), "synthetic insertion fixture");
            assert!(input.focus.is_focused(window));
        })
        .unwrap();
}

#[test]
fn draft_undo_groups_typing_restores_selections_and_stops_at_send() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = field(cx, false);
    window
        .update(cx, |input, w, cx| {
            input.set_text("check 🍎".into(), cx);
            input.replace_text_in_range(None, " ", w, cx);
            input.replace_text_in_range(None, "n", w, cx);
            input.replace_text_in_range(None, "o", w, cx);
            input.replace_text_in_range(None, "w", w, cx);
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-z");
    window
        .update(cx, |input, _, _| assert_eq!(&*input.content, "check 🍎"))
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-shift-z");
    window
        .update(cx, |input, w, cx| {
            assert_eq!(&*input.content, "check 🍎 now");
            input.select_utf16(6..8, cx);
            input.replace_and_mark_text_in_range(None, "あ", None, w, cx);
            input.replace_text_in_range(None, "青", w, cx);
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-z");
    window
        .update(cx, |input, _, _| {
            assert_eq!(&*input.content, "check 🍎 now");
            assert_eq!(input.selection_utf16(), 6..8);
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "a p p l e");
    window
        .update(cx, |input, _, _| {
            assert_eq!(&*input.content, "check apple now")
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-z");
    window
        .update(cx, |input, _, cx| {
            assert_eq!(input.selection_utf16(), 6..8);
            assert_eq!(input.take(cx).as_deref(), Some("check 🍎 now"));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-z cmd-shift-z");
    window
        .update(cx, |input, _, _| assert!(input.content.is_empty()))
        .unwrap();
}
