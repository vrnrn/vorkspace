use super::*;
use vorkui::{TestAppContext, WindowHandle};
fn window(cx: &mut TestAppContext) -> WindowHandle<Completion> {
    window_in(cx, "/not-a-real-project")
}
fn window_in(cx: &mut TestAppContext, cwd: &str) -> WindowHandle<Completion> {
    let window = cx.update(|cx| {
        input::bind(cx);
        bind(cx);
        crate::popover::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let input = cx.new_entity(input::Input::new);
                let db =
                    vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
                let session = db.create("codex", cwd).unwrap();
                Completion::new(
                    input,
                    session.cwd,
                    (Arc::new(std::sync::Mutex::new(db)), session.id),
                    cx,
                )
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
fn project_skill_publication_refreshes_only_its_provider_without_provider_discovery() {
    let cx = &mut TestAppContext::new();
    let win = window(cx);
    let command = vorkspace_core::project_skills::command(&vorkspace_core::project_skills::Draft {
        project: "/project".into(),
        provider: Kind::Codex,
        name: "build-check".into(),
        description: "Check a build".into(),
        body: "Run tests".into(),
    })
    .unwrap();
    win.update(cx, |completion, _, cx| {
        assert!(!completion.native_loading && completion.native_checked.is_none());
        completion.set_project_skill("build-check", Some(command.clone()), cx);
        assert!(completion.known.contains("$build-check"));
        assert!(!completion.native_loading && completion.native_checked.is_none());
        let mut builtin = command.clone();
        builtin.origin = Some("builtin".into());
        builtin.skill_path = None;
        builtin.description = "Provider control".into();
        completion.set_native_commands(vec![builtin.clone()], cx);
        assert_eq!(
            completion.native_commands,
            vec![builtin.clone()],
            "provider inventory wins a name collision"
        );
        completion.set_project_skill("build-check", None, cx);
        assert_eq!(
            completion.native_commands,
            vec![builtin],
            "Undo never removes a provider builtin"
        );
        completion.set_project_skill("build-check", Some(command.clone()), cx);
        completion.set_native_commands(Vec::new(), cx);
        assert!(
            !completion.known.contains("$build-check"),
            "an authoritative empty inventory expires the publication overlay"
        );
        let mut discovered = command.clone();
        discovered.origin = Some("skill".into());
        completion.set_native_commands(vec![discovered], cx);
        completion.set_project_skill("build-check", None, cx);
        assert!(
            !completion
                .native_commands
                .iter()
                .any(|command| command.name == "build-check")
        );
        completion.set_provider("claude", cx);
        completion.set_project_skill("build-check", Some(command), cx);
        assert!(completion.native_commands.is_empty());
        assert!(completion.project_commands.is_empty());
    })
    .unwrap();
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

fn fixture_command(source: Kind, name: &str) -> NativeCommand {
    NativeCommand {
        name: name.into(),
        invocation: vorkspace_core::provider::native_invocation(source, name),
        description: "Check the changes".into(),
        source,
        origin: Some("skill".into()),
        skill_path: (source == Kind::Codex).then(|| format!("skill://project/{name}")),
        aliases: Vec::new(),
        input_hint: None,
        subcommands: Vec::new(),
    }
}

fn type_draft(window: WindowHandle<Completion>, text: &str, cx: &mut TestAppContext) {
    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text(text.into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn codex_slash_and_dollar_select_exact_skills_across_draft_edits() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.set_native_commands(
                vec![
                    fixture_command(Kind::Codex, "git:review"),
                    fixture_command(Kind::Codex, "test_suite"),
                    fixture_command(Kind::Claude, "wrong"),
                ],
                cx,
            );
        })
        .unwrap();
    type_draft(window, "/rev", cx);
    window
        .read_with(cx, |view, _| {
            assert_eq!(view.choices[0].insertion, "/review");
            assert_eq!(view.choices[1].insertion, "$git:review");
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "down tab");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            let text = &view.input.read(cx).content;
            assert_eq!(text, "$git:review ");
            assert_eq!(
                view.codex_skills(text),
                [("git:review".into(), "skill://project/git:review".into())]
            );
            assert!(view.codex_skills("$git:review-longer").is_empty());
            assert!(view.codex_skills("> $git:review").is_empty());
        })
        .unwrap();
    type_draft(window, "Use $git:review then $test_suite", cx);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            let text = &view.input.read(cx).content;
            assert_eq!(text, "Use $git:review then $test_suite ");
            assert_eq!(view.codex_skills(text).len(), 2);
        })
        .unwrap();
    type_draft(window, "$test_suite $test_suite ", cx);
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.selected_skills.len(), 1);
            let mut modified = fixture_command(Kind::Codex, "test_suite");
            modified.skill_path = Some("/different/path".into());
            view.set_native_commands(vec![modified], cx);
            assert!(view.selected_skills.is_empty());
            assert!(view.codex_skills("$test_suite ").is_empty());
        })
        .unwrap();
    type_draft(window, "/test_suite", cx);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.input.read(cx).content, "$test_suite ");
            assert_eq!(view.selected_skills[0].1, "/different/path");
            view.set_provider("claude", cx);
            assert!(view.selected_skills.is_empty());
            assert!(!view.known.contains("$test_suite"));
        })
        .unwrap();
    type_draft(window, "Try $test", cx);
    window
        .read_with(cx, |view, _| assert!(view.token.is_none()))
        .unwrap();
}

#[test]
fn codex_project_shortcuts_keep_a_same_named_skill_available() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.set_native_commands(vec![fixture_command(Kind::Codex, "review")], cx);
        })
        .unwrap();
    type_draft(window, "/", cx);
    window
        .read_with(cx, |view, _| {
            assert!(view.choices.len() > VISIBLE_ROWS);
            assert_eq!(view.choices[0].insertion, "/skills");
        })
        .unwrap();
    for (typed, expected) in [
        ("/review", "/review "),
        ("$review", "$review "),
        ("/mention", "@"),
    ] {
        type_draft(window, typed, cx);
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        window
            .read_with(cx, |view, cx| {
                assert_eq!(view.input.read(cx).content, expected);
                assert_eq!(view.has_selected_skills(), expected.starts_with('$'));
                if expected == "@" {
                    assert_eq!(view.trigger(), Some(Trigger::Mention));
                }
            })
            .unwrap();
    }
}

#[test]
fn skills_picker_preserves_the_rest_of_a_prompt_after_the_caret() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.set_native_commands(vec![fixture_command(Kind::Codex, "check")], cx);
            view.input.update(cx, |i, cx| {
                i.set_text("/skills pending changes".into(), cx);
                i.select_range(7..7, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "$ pending changes");
            assert_eq!(view.trigger(), Some(Trigger::Skill));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "$check pending changes");
        })
        .unwrap();
}

#[test]
fn claude_suggests_namespaced_skills_and_aliases_only_in_command_position() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.set_provider("claude", cx);
            let mut review = fixture_command(Kind::Claude, "project:review");
            review.aliases.push("audit".into());
            review.input_hint = Some("[file]".into());
            view.set_native_commands(vec![review, fixture_command(Kind::Claude, "plan")], cx);
            view.set_native_commands(vec![fixture_command(Kind::Codex, "obsolete")], cx);
        })
        .unwrap();
    type_draft(window, "in prose /aud", cx);
    window
        .read_with(cx, |view, _| assert!(view.token.is_none()))
        .unwrap();
    type_draft(window, "/aud", cx);
    window
        .read_with(cx, |view, _| {
            assert_eq!(view.choices.len(), 1);
            assert_eq!(view.choices[0].label, "/project:review");
            assert!(view.choices[0].detail.contains("[file]"));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "/project:review ")
        })
        .unwrap();
    type_draft(window, "/plan", cx);
    window
        .read_with(cx, |view, _| {
            assert_eq!(view.choices[0].insertion, "/plan");
            assert_eq!(view.choices[1].insertion, "/claude:plan");
        })
        .unwrap();
}

#[test]
fn bot_composer_offers_skills_without_indexing_its_home_and_protects_ordinary_mentions() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            let bot = vorkspace_core::bot::Bot::default()
                .launch_context("/test".into(), "/unused".into());
            view.for_bot(&bot, cx);
            view.set_native_commands(vec![fixture_command(Kind::Codex, "review")], cx);
        })
        .unwrap();
    type_draft(window, "/", cx);
    window
        .read_with(cx, |view, _| {
            assert!(view.choices.iter().any(|row| row.insertion == "$review"));
            assert!(
                !view
                    .choices
                    .iter()
                    .any(|row| matches!(row.insertion.as_str(), "/review" | "/mention"))
            );
            assert!(view.shortcut("/mention").is_none());
        })
        .unwrap();
    type_draft(window, "@notes", cx);
    window
        .read_with(cx, |view, _| {
            assert!(view.token.is_none());
            assert!(!view.loading && view.files.is_none() && view.error.is_none());
        })
        .unwrap();
    type_draft(window, "/skills", cx);
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "$");
            assert_eq!(view.choices.len(), 1);
            assert_eq!(view.choices[0].insertion, "$review");
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert!(view.token.is_none());
            assert_eq!(view.input.read(cx).content, "$");
            assert!(view.selected_skills.is_empty());
        })
        .unwrap();
    window
        .update(cx, |view, _, cx| {
            let mut bot = vorkspace_core::bot::Bot::default()
                .launch_context("/test".into(), "/unused".into());
            view.for_bot(&bot, cx);
            assert_eq!(view.native_commands.len(), 1);
            bot.projects.push("/new-project".into());
            view.for_bot(&bot, cx);
            assert!(view.native_commands.is_empty());
            assert!(view.native_checked.is_none());
        })
        .unwrap();
}

#[test]
fn slow_probes_are_cancelled_and_only_the_current_catalog_is_shown() {
    use std::os::unix::fs::PermissionsExt;
    let cx = &mut TestAppContext::new();
    let project = tempfile::tempdir().unwrap();
    let window = window_in(cx, project.path().to_str().unwrap());
    let binary = project.path().join("fixture");
    std::fs::write(&binary, r#"#!/bin/sh
set -eu
printf 'started\n' >>calls
IFS= read -r line
printf '%s\n' '{"type":"control_response","response":{"request_id":"native-init","subtype":"success","response":{"commands":[{"name":"workspace-command","source":"user"}]}}}'
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    type_draft(window, "/", cx);
    window
        .update(cx, |view, _, cx| {
            view.load_native(|_| panic!("superseded before starting"), cx);
            assert!(view.native_loading);
            view.set_provider("claude", cx);
            let path = binary.clone();
            view.load_native(move |_| Some(path), cx);
            view.load_native(|_| panic!("duplicate probe"), cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.error, None);
            assert!(!view.native_loading);
            assert!(
                view.choices
                    .iter()
                    .any(|c| c.insertion == "/workspace-command")
            );
            view.load_native(|_| panic!("should use the cached result"), cx);
            assert!(!view.native_loading);
            view.native_checked = Some(Instant::now() - Duration::from_secs(31));
            view.load_native(|_| panic!("the running session takes precedence"), cx);
            view.set_native_commands(vec![fixture_command(Kind::Claude, "live")], cx);
            assert!(!view.native_loading);
        })
        .unwrap();
    cx.advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(project.path().join("calls")).unwrap(),
        "started\n"
    );
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.native_commands[0].name, "live");
            view.set_provider("codex", cx);
            view.load_native(|_| None, cx);
        })
        .unwrap();
    cx.advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    window
        .read_with(cx, |view, _| {
            assert!(!view.native_loading);
            assert!(view.error.as_deref().unwrap().contains("Codex"));
            assert!(view.choices.iter().any(|c| c.insertion == "/model"));
            assert!(!view.choices.iter().any(|c| c.insertion == "/live"));
        })
        .unwrap();
}

#[test]
fn large_skill_lists_wrap_and_filter_without_losing_the_last_item() {
    let cx = &mut TestAppContext::new();
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            // In a real chat this anchor comes from the full composer at the
            // bottom of the pane. The bare input test window starts at y=0.
            view.composer_anchor.set(Some(vorkui::Bounds::new(
                vorkui::point(px(20.), px(520.)),
                vorkui::size(px(420.), px(48.)),
            )));
            view.set_native_commands(
                (0..1000)
                    .map(|n| fixture_command(Kind::Codex, &format!("sample-{n:04}")))
                    .collect(),
                cx,
            );
        })
        .unwrap();
    type_draft(window, "$", cx);
    window
        .read_with(cx, |view, _| {
            assert!(view.scroll.viewport_bounds().size.height > px(0.));
            assert!(view.scroll.bounds_for_item(0).is_some());
            assert!(view.scroll.bounds_for_item(999).is_none());
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "up");
    cx.run_until_parked();
    window
        .read_with(cx, |view, _| {
            assert_eq!(view.active, 999);
            assert_eq!(view.scroll.item_count(), 1_000);
            assert!(view.scroll.bounds_for_item(999).is_some());
            assert!(view.scroll.bounds_for_item(0).is_none());
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .read_with(cx, |view, cx| {
            assert_eq!(view.input.read(cx).content, "$sample-0999 ")
        })
        .unwrap();
    type_draft(window, "$sample-0998", cx);
    let first = window
        .read_with(cx, |view, _| {
            assert_eq!(view.choices[0].insertion, "$sample-0998");
            view.scroll.bounds_for_item(0).unwrap()
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let hitbox = visual.debug_bounds("completion-row-0").unwrap();
    assert_eq!(
        hitbox, first,
        "the whole row should be clickable, even with short text"
    );
    visual.simulate_click(first.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |view, cx| {
            assert_eq!(view.input.read(cx).content, "$sample-0998 ");
            assert_eq!(view.selected_skills.len(), 1);
            assert_eq!(view.selected_skills[0].0, "sample-0998");
        })
        .unwrap();
}

#[test]
fn a_saved_skill_deleted_externally_is_removed_by_the_next_provider_inventory() {
    let project = tempfile::tempdir().unwrap();
    let draft = vorkspace_core::project_skills::Draft {
        project: project
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        provider: Kind::Codex,
        name: "build-check".into(),
        description: "Check builds".into(),
        body: "Run project tests".into(),
    };
    let saved = vorkspace_core::project_skills::save(draft, &[]).unwrap();
    let command = vorkspace_core::project_skills::command(&saved.draft).unwrap();
    let cx = &mut TestAppContext::new();
    let win = window(cx);
    win.update(cx, |completion, _, cx| {
        completion.set_project_skill("build-check", Some(command), cx);
        assert!(completion.known.contains("$build-check"));
        std::fs::remove_file(&saved.path).unwrap();
        completion.set_native_commands(Vec::new(), cx);
        assert!(!completion.known.contains("$build-check"));
        assert!(completion.project_commands.is_empty());
        assert!(!completion.native_loading);
    })
    .unwrap();
}

fn pending_discovery(completion: &mut Completion) -> (usize, Kind, Arc<AtomicBool>) {
    completion.native_loading = true;
    completion.cancel = Arc::new(AtomicBool::new(false));
    (
        completion.generation,
        completion.provider,
        completion.cancel.clone(),
    )
}

fn project_skill_draft(
    provider: Kind,
) -> (tempfile::TempDir, vorkspace_core::project_skills::Draft) {
    let project = tempfile::tempdir().unwrap();
    let draft = vorkspace_core::project_skills::Draft {
        project: project
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        provider,
        name: "build-check".into(),
        description: "Check builds".into(),
        body: "Run project tests".into(),
    };
    (project, draft)
}

#[test]
fn save_retires_older_discovery_and_fresh_inventory_still_observes_external_removal() {
    for provider in [Kind::Codex, Kind::Claude] {
        let (_project, draft) = project_skill_draft(provider);
        let cx = &mut TestAppContext::new();
        let win = window(cx);
        win.update(cx, |completion, _, cx| {
            completion.set_provider(provider.id(), cx);
            let (generation, source, old) = pending_discovery(completion);
            let saved = vorkspace_core::project_skills::save(draft, &[]).unwrap();
            let command = vorkspace_core::project_skills::command(&saved.draft).unwrap();
            let token = invocation(&command);
            completion.set_project_skill(&command.name, Some(command.clone()), cx);
            assert!(old.load(Ordering::Relaxed));
            assert!(!completion.native_loading);
            completion.apply_native_discovery(generation, source, &old, Ok(Vec::new()), cx);
            assert!(
                completion.known.contains(&token),
                "a pre-save empty catalog is stale"
            );
            assert_eq!(completion.project_commands.len(), 1);

            let (generation, source, fresh) = pending_discovery(completion);
            completion.apply_native_discovery(generation, source, &fresh, Ok(vec![command]), cx);
            assert!(completion.known.contains(&token));
            assert!(completion.project_commands.is_empty());
            std::fs::remove_file(&saved.path).unwrap();
            let (generation, source, fresh) = pending_discovery(completion);
            completion.apply_native_discovery(generation, source, &fresh, Ok(Vec::new()), cx);
            assert!(
                !completion.known.contains(&token),
                "a fresh inventory can remove the skill"
            );
            assert!(completion.error.is_none());
        })
        .unwrap();
    }
}

#[test]
fn undo_retires_older_discovery_without_blocking_a_later_resaved_skill() {
    for provider in [Kind::Codex, Kind::Claude] {
        let (_project, draft) = project_skill_draft(provider);
        let saved = vorkspace_core::project_skills::save(draft.clone(), &[]).unwrap();
        let command = vorkspace_core::project_skills::command(&saved.draft).unwrap();
        let token = invocation(&command);
        let cx = &mut TestAppContext::new();
        let win = window(cx);
        win.update(cx, |completion, _, cx| {
            completion.set_provider(provider.id(), cx);
            completion.set_native_commands(vec![command.clone()], cx);
            let (generation, source, old) = pending_discovery(completion);
            vorkspace_core::project_skills::undo(&saved).unwrap();
            completion.set_project_skill(&command.name, None, cx);
            assert!(!saved.path.exists());
            assert!(old.load(Ordering::Relaxed));
            completion.apply_native_discovery(
                generation,
                source,
                &old,
                Ok(vec![command.clone()]),
                cx,
            );
            assert!(
                !completion.known.contains(&token),
                "a pre-Undo catalog cannot restore the deleted path"
            );
            assert!(!completion.native_loading);

            let resaved = vorkspace_core::project_skills::save(draft, &[]).unwrap();
            let (generation, source, fresh) = pending_discovery(completion);
            completion.apply_native_discovery(generation, source, &fresh, Ok(vec![command]), cx);
            assert!(resaved.path.exists());
            assert!(
                completion.known.contains(&token),
                "later discovery remains authoritative"
            );
            assert!(completion.error.is_none());
        })
        .unwrap();
    }
}

#[test]
fn discovery_rechecks_the_current_folder_before_resolving_a_cli_or_indexing_files() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap();
    let cwd = path.to_str().unwrap();
    let db = vorkspace_core::store::Store::test(&path.join("db.sqlite")).unwrap();
    db.initialize_main_bot(None).unwrap();
    let session = db.create("codex", cwd).unwrap();
    let source = (Arc::new(std::sync::Mutex::new(db)), session.id);
    assert!(Completion::discovery_settings(&source, cwd, None).is_err());
    locked(&source.0)
        .unwrap()
        .update_filesystem(vec![path.clone()], None)
        .unwrap();
    let settings = Completion::discovery_settings(&source, cwd, None).unwrap();
    assert_eq!(settings.access, AccessMode::ReadOnly);
    assert_eq!(settings.filesystem_roots.unwrap(), [cwd]);
    assert!(Completion::discovery_settings(&source, "/stale", None).is_err());
    locked(&source.0)
        .unwrap()
        .update_filesystem(vec![], Some(cwd.into()))
        .unwrap();
    assert!(Completion::discovery_settings(&source, cwd, None).is_err());
}
