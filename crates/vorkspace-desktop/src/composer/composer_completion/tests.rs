use super::*;
use vorkui::{TestAppContext, WindowHandle};
fn window(cx: &mut TestAppContext) -> WindowHandle<Completion> {
    let window = cx.update(|cx| {
        input::bind(cx);
        bind(cx);
        crate::popover::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let input = cx.new_entity(input::Input::new);
                Completion::new(input, "/not-a-real-project".into(), cx)
            })
        })
        .unwrap()
    });
    window
        .update(cx, |v, w, cx| w.focus(&v.input.focus_handle(cx), cx))
        .unwrap();
    cx.run_until_parked();
    window
}
#[test]
fn slash_tab_accept_keeps_input_focus_and_does_not_submit() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = window(cx);
    let submitted = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = submitted.clone();
    let _submission = window
        .update(cx, |v, _, cx| {
            cx.subscribe(&v.input, move |_, _, _: &input::Submitted, _| {
                count.set(count.get() + 1)
            })
        })
        .unwrap();
    window
        .update(cx, |v, _, cx| {
            v.input.update(cx, |i, cx| i.set_text("/pla".into(), cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .update(cx, |v, w, cx| {
            assert_eq!(v.input.read(cx).content, "/plan ");
            assert!(v.token.is_none());
            assert!(v.input.focus_handle(cx).is_focused(w));
        })
        .unwrap();
    assert_eq!(submitted.get(), 0);
}
#[test]
fn enter_submits_literal_slash_commands_unless_a_suggestion_matches_or_was_selected() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    let submitted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = submitted.clone();
    let command = |invocation: &str| vorkspace_core::provider::NativeCommand {
        name: invocation.into(),
        description: String::new(),
        invocation: invocation.into(),
        source: vorkspace_core::provider::Kind::Codex,
        origin: None,
        skill_path: None,
        aliases: Vec::new(),
        input_hint: None,
        subcommands: Vec::new(),
    };
    let _subscription = window
        .update(cx, |view, _, cx| {
            let subscription =
                cx.subscribe(&view.input, move |_, input, _: &input::Submitted, cx| {
                    observed
                        .borrow_mut()
                        .push(input.read(cx).content.to_string());
                });
            view.set_native_commands(vec![command("verify-native-command")], cx);
            view.input
                .update(cx, |input, cx| input.set_text("/native-command".into(), cx));
            subscription
        })
        .unwrap();
    cx.run_until_parked();
    window
        .read_with(cx, |view, _| {
            assert_eq!(view.choices.len(), 1);
            assert_eq!(view.choices[0].insertion, "/verify-native-command");
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(&*submitted.borrow(), &["/native-command"]);

    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("/pla".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    assert_eq!(&*submitted.borrow(), &["/native-command", "/pla"]);

    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("/native-c".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "down");
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            // A late catalog update moves the chosen row below a better match.
            view.set_native_commands(
                vec![command("verify-native-command"), command("native-check")],
                cx,
            );
            assert_eq!(view.choices[0].insertion, "/native-check");
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "/verify-native-command ");
        })
        .unwrap();
    assert_eq!(submitted.borrow().len(), 2);
}

#[test]
fn compact_completion_inserts_a_local_command_without_mode_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("/compact".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.input.read(cx).content, "/compact ")
        })
        .unwrap();
}
#[test]
fn ime_composition_does_not_open_a_picker_or_send() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::EntityInputHandler;
    let window = window(cx);
    window
        .update(cx, |v, w, cx| {
            v.input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "/pla", None, w, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert!(v.input.read(cx).is_composing());
            assert!(v.token.is_none());
            assert_eq!(v.input.read(cx).content, "/pla");
        })
        .unwrap();
}
#[test]
fn mention_accept_replaces_only_the_caret_token_and_escape_dismisses() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |v, _, cx| {
            v.files = Some(Arc::new(vec![ProjectFile {
                name: "my file.rs".into(),
                relative: "src/my file.rs".into(),
                path: "/repo/src/my file.rs".into(),
            }]));
            v.input.update(cx, |i, cx| {
                i.set_text("Use @my trailing".into(), cx);
                i.select_range(7..7, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert_eq!(v.input.read(cx).content, "Use @\"src/my file.rs\" trailing");
            v.input.update(cx, |i, cx| i.set_text("@my".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert_eq!(v.input.read(cx).content, "@my");
            assert!(v.token.is_none());
        })
        .unwrap();
}
