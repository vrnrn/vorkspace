use super::*;
use crate::{
    setup::{Asked, TestClis},
    shell::home::tests::click,
};
use std::sync::atomic::Ordering;
use vorkspace_core::{
    accounts::CliStatus::{self, Missing, SignedIn, SignedOut, Unknown},
    agent::AccessMode,
    bot::Roster,
    store::{SetupStep, Store},
};
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

type Clis = async_channel::Receiver<Asked>;

fn store() -> Database {
    Arc::new(Mutex::new(
        Store::test(std::path::Path::new(":memory:")).unwrap(),
    ))
}

/// Launch the way the app does, with a CLI check the test answers.
fn launch(cx: &mut TestAppContext, store: &Database) -> (WindowHandle<Shell>, Clis) {
    let (send, clis) = async_channel::unbounded();
    cx.update(|cx| {
        crate::input::bind(cx);
        crate::popover::bind(cx);
        bind_keys(cx);
        cx.set_global(TestClis(send));
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let (workspace, sessions) = {
                    let db = locked(store).unwrap();
                    db.initialize_main_bot(None).unwrap();
                    let (saved, sessions) = (db.ui_state().unwrap(), db.sessions().unwrap());
                    let mut workspace =
                        Workspace::restore_sessions(saved.as_deref(), &sessions, "").unwrap();
                    workspace.apply_filesystem(&db.filesystem_roots().unwrap());
                    (workspace, sessions)
                };
                Shell::restored(store.clone(), sessions, workspace, cx)
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    (window, clis)
}

fn quit(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

fn answer(clis: &Clis, visual: &mut VisualTestContext, statuses: [CliStatus; 3]) {
    for (kind, status) in Kind::ALL.into_iter().zip(statuses) {
        let ask = clis.try_recv().unwrap();
        assert_eq!(ask.kind, kind);
        ask.reply.try_send(status).unwrap();
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
}

fn saved(store: &Database) -> Workspace {
    let raw = locked(store).unwrap().ui_state().unwrap().unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn press(visual: &mut VisualTestContext, keys: &str) {
    visual.simulate_keystrokes(keys);
    visual.run_until_parked();
}

fn step(window: WindowHandle<Shell>, visual: &mut VisualTestContext) -> Option<SetupStep> {
    window
        .update(visual, |shell, _, cx| {
            shell.visible_setup().map(|setup| setup.read(cx).step)
        })
        .unwrap()
}

#[test]
fn only_a_new_workspace_opens_setup_and_it_starts_nothing() {
    let cx = &mut TestAppContext::new();
    let new = store();
    let (window, _clis) = launch(cx, &new);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("setup-name").is_some());
    assert!(visual.debug_bounds("workspace-home").is_none());
    window
        .update(visual, |shell, window, cx| {
            let setup = shell.visible_setup().unwrap();
            assert!(setup.focus_handle(cx).is_focused(window));
            assert!(shell.workspace.active.is_none());
        })
        .unwrap();
    assert!(locked(&new).unwrap().sessions().unwrap().is_empty());

    let with_settings = store();
    locked(&with_settings)
        .unwrap()
        .save_ui_state(r#"{"preferences":{"sounds":false}}"#)
        .unwrap();
    let with_session = store();
    locked(&with_session)
        .unwrap()
        .create("codex", "/repo")
        .unwrap();
    for existing in [with_settings, with_session] {
        let (window, clis) = launch(cx, &existing);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds("setup").is_none());
        assert!(visual.debug_bounds("workspace-home").is_some());
        assert!(clis.is_empty(), "no CLI is asked outside setup");
    }
}

#[test]
fn every_cli_state_is_shown_as_itself() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    for id in ["claude", "codex", "omp"] {
        let row = format!("setup-{id}-checking");
        assert!(visual.debug_bounds(row.leak()).is_some());
    }
    answer(
        &clis,
        visual,
        [SignedIn, SignedOut, Unknown("No answer.".into())],
    );
    assert!(visual.debug_bounds("setup-claude-signed-in").is_some());
    assert!(visual.debug_bounds("setup-codex-signed-out").is_some());
    assert!(visual.debug_bounds("setup-omp-unknown").is_some());
    click(visual, "setup-copy-codex");
    visual.update(|_, cx| {
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("codex login"));
    });
    click(visual, "setup-check");
    answer(&clis, visual, [Missing, SignedIn, SignedOut]);
    assert!(visual.debug_bounds("setup-claude-missing").is_some());
    assert!(visual.debug_bounds("setup-codex-signed-in").is_some());
    // The signed-in CLI is the one offered, not the first in the list.
    press(visual, "enter");
    assert!(visual.debug_bounds("settings-setup-cli-claude").is_none());
    click(visual, "setup-next");
    window
        .update(visual, |shell, _, _| {
            let prefs = &shell.workspace.preferences;
            assert_eq!(prefs.default_provider.as_deref(), Some("codex"));
        })
        .unwrap();
}

#[test]
fn checking_again_cancels_the_old_check_and_drops_its_late_answer() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    let old = [(); 3].map(|()| clis.try_recv().unwrap());
    window
        .update(visual, |shell, _, cx| {
            let setup = shell.visible_setup().unwrap().clone();
            setup.update(cx, |setup, cx| setup.check(cx));
        })
        .unwrap();
    visual.run_until_parked();
    let new = [(); 3].map(|()| clis.try_recv().unwrap());
    assert!(old.iter().all(|ask| ask.cancel.load(Ordering::Relaxed)));
    assert!(new.iter().all(|ask| !ask.cancel.load(Ordering::Relaxed)));
    new[0].reply.try_send(SignedOut).unwrap();
    visual.run_until_parked();
    for ask in &old {
        let _ = ask.reply.try_send(SignedIn);
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("setup-claude-signed-out").is_some());
    assert!(visual.debug_bounds("setup-codex-checking").is_some());
    // Leaving setup stops what is still running.
    click(visual, "setup-skip");
    assert!(new.iter().all(|ask| ask.cancel.load(Ordering::Relaxed)));
}

#[test]
fn quitting_midway_resumes_at_the_same_step_with_the_choices_made() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, _clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "cmd-a backspace");
    visual.simulate_input("  Robin ");
    press(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
    quit(window, cx);
    let between = saved(&store);
    assert_eq!(between.setup, Some(SetupStep::Clis));
    assert_eq!(between.preferences.profile_name, "Robin");
    {
        // Chief is whole at every point, just not talking yet.
        let db = locked(&store).unwrap();
        let roster = Roster::load(&db).unwrap();
        assert_eq!(roster.bots.len(), 1);
        assert!(roster.bots[0].session_id.is_none());
        assert!(db.sessions().unwrap().is_empty());
    }

    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    press(visual, "enter");
    click(visual, "settings-setup-cli-codex");
    click(visual, "settings-setup-access-supervised");
    quit(window, cx);

    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    click(visual, "setup-next");
    let done = saved(&store);
    assert_eq!(done.setup, None);
    assert_eq!(done.preferences.default_provider.as_deref(), Some("codex"));
    assert_eq!(
        done.preferences.default_access.as_deref(),
        Some("supervised")
    );
    quit(window, cx);
    let (window, _clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(step(window, visual), None);
}

#[test]
fn finishing_saves_the_marker_last_and_opens_chief_ready_to_type() {
    let cx = &mut TestAppContext::new();
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().canonicalize().unwrap();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter enter");
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    click(visual, "settings-setup-cli-codex");
    click(visual, "settings-setup-access-supervised");
    window
        .update(visual, |shell, _, cx| {
            // The folder is still being saved when setup is finished.
            shell.change_folders(vec![folder.clone()], None, cx);
            shell.finish_setup(true, cx);
            assert_eq!(saved(&store).setup, Some(SetupStep::Chief));
            assert!(
                locked(&store)
                    .unwrap()
                    .filesystem_roots()
                    .unwrap()
                    .is_empty()
            );
        })
        .unwrap();
    visual.run_until_parked();
    let project = folder.to_string_lossy().into_owned();
    let done = saved(&store);
    assert_eq!(done.setup, None);
    assert_eq!(done.preferences.profile_name, "Sam");
    assert_eq!(
        locked(&store).unwrap().filesystem_roots().unwrap(),
        std::slice::from_ref(&project)
    );
    window
        .update(visual, |shell, window, cx| {
            let chat = shell.bot_manager().read(cx).chat().expect("Chief's chat");
            let chat = chat.read(cx);
            assert!(chat.input.focus_handle(cx).is_focused(window));
            assert_eq!(chat.summary.provider, "codex");
            assert!(!chat.summary.has_messages && !chat.turn_in_flight());
            assert_eq!(chat.settings.access, AccessMode::Supervised);
            let chief = chat.settings.bot.as_ref().unwrap();
            assert!(chief.main_bot);
            assert_eq!(chief.user_name, "Sam");
            assert_eq!(chief.projects, [project]);
            // A name changed later in Settings reaches the open chat too.
            shell.edit_preferences(None, cx, |prefs| prefs.profile_name = "Robin".into());
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            let chief = chat.read(cx).settings.bot.clone().unwrap();
            assert_eq!(chief.user_name, "Robin");
        })
        .unwrap();
}

#[test]
fn skipping_goes_home_for_good_and_setup_can_be_opened_again() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, _clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "escape");
    assert!(visual.debug_bounds("workspace-home").is_some());
    let skipped = saved(&store);
    assert_eq!(skipped.setup, None);
    assert_eq!(
        skipped.preferences.profile_name, "",
        "a suggestion is not a name"
    );
    quit(window, cx);

    let (window, _clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(step(window, visual), None);
    click(visual, "home-setup");
    assert_eq!(step(window, visual), Some(SetupStep::Name));
    press(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
    assert_eq!(
        saved(&store).setup,
        None,
        "a second visit is never unfinished"
    );
    click(visual, "setup-skip");
    assert!(visual.debug_bounds("workspace-home").is_some());
    press(visual, "cmd-,");
    click(visual, "settings-open-setup");
    assert_eq!(step(window, visual), Some(SetupStep::Name));
}

#[test]
fn setup_can_be_finished_with_no_cli() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter enter");
    press(visual, "enter");
    assert_eq!(
        step(window, visual),
        Some(SetupStep::Chief),
        "nothing is known yet"
    );
    answer(&clis, visual, [Missing, Missing, Missing]);
    assert!(visual.debug_bounds("setup-no-cli").is_some());
    assert!(visual.debug_bounds("setup-model").is_none());
    press(visual, "enter");
    let done = saved(&store);
    assert_eq!(done.setup, None);
    assert_eq!(done.preferences.default_provider, None);
    window
        .update(visual, |shell, _, _| assert!(shell.showing_home()))
        .unwrap();
    // Chief's chat waits until there is a CLI to start it with.
    assert!(locked(&store).unwrap().sessions().unwrap().is_empty());
}

#[test]
fn picking_a_model_saves_it_for_its_cli_and_default_clears_it() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    for (option, model) in [("model-option-2", Some("opus")), ("model-option-0", None)] {
        click(visual, "setup-model");
        visual.refresh().unwrap();
        click(visual, option);
        let prefs = saved(&store).preferences;
        assert_eq!(prefs.default_provider.as_deref(), Some("claude"));
        let saved = prefs.default_models.get("claude");
        assert_eq!(saved.map(String::as_str), model);
        assert!(visual.debug_bounds(option).is_none(), "the menu closes");
    }
    // Return still continues after the menu gives focus back.
    press(visual, "enter");
    assert_eq!(step(window, visual), None);
}

#[test]
fn keys_move_through_setup_and_other_pages_leave_it_waiting() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, Missing, Missing]);
    press(visual, "escape");
    assert_eq!(step(window, visual), Some(SetupStep::Name));
    press(visual, "enter");
    // Settings covers setup, and closing it returns there.
    press(visual, "cmd-,");
    assert_eq!(step(window, visual), None);
    press(visual, "escape");
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
    // Tab reaches the buttons, and Return presses the focused one only.
    press(visual, "tab");
    crate::controls::press_key(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
    assert_eq!(clis.len(), 3, "Return pressed Check again");
    answer(&clis, visual, [SignedIn, Missing, Missing]);
    press(visual, "shift-tab");
    window
        .update(visual, |shell, window, cx| shell.focus_active(window, cx))
        .unwrap();
    press(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    click(visual, "setup-model");
    press(visual, "escape");
    assert_eq!(
        step(window, visual),
        Some(SetupStep::Chief),
        "the menu closes first"
    );
    press(visual, "escape");
    assert_eq!(step(window, visual), Some(SetupStep::Clis));
}

#[test]
fn the_greeting_moves_once_and_holds_still_with_reduced_motion() {
    for reduced in [false, true] {
        let cx = &mut TestAppContext::new();
        cx.update(|cx| cx.set_reduce_motion(reduced));
        let (window, _clis) = launch(cx, &store());
        let frames = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                let ran = window.simulate_next_frame(cx);
                window.draw(cx);
                ran
            })
            .unwrap()
        };
        assert_eq!(frames(cx) > 0, !reduced);
        cx.advance_clock(std::time::Duration::from_secs(1));
        frames(cx);
        assert_eq!(frames(cx), 0);
    }
}

/// Draws every step and state for review.
#[test]
#[ignore = "Requires Metal and VORKSPACE_UI_PARITY_DIR"]
fn setup_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_UI_PARITY_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let folders = tempfile::tempdir().unwrap();
    let folders = ["vorkspace", "website"].map(|name| {
        let path = folders.path().canonicalize().unwrap().join(name);
        std::fs::create_dir(&path).unwrap();
        path
    });
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    let omp = || Unknown("Installed, but omp can’t report whether it’s signed in.".into());
    let mixed = || [SignedIn, SignedOut, omp()];
    type Scene<'a> = (
        &'a str,
        SetupStep,
        Option<[CliStatus; 3]>,
        usize,
        (f32, f32),
    );
    let wide = (1400., 900.);
    let small = (820., 520.);
    use SetupStep::{Chief, Clis, Name};
    let scenes: Vec<Scene> = vec![
        ("1-asleep", Name, None, 0, wide),
        ("1-name", Name, None, 0, wide),
        ("1-name-small", Name, None, 0, small),
        ("2-checking", Clis, None, 0, wide),
        ("2-clis", Clis, Some(mixed()), 0, wide),
        (
            "2-clis-none",
            Clis,
            Some([Missing, Missing, Missing]),
            0,
            wide,
        ),
        ("2-clis-small", Clis, Some(mixed()), 0, small),
        ("3-chief", Chief, Some(mixed()), 0, wide),
        ("3-chief-folders", Chief, Some(mixed()), 2, wide),
        (
            "3-chief-none",
            Chief,
            Some([Missing, Missing, Missing]),
            0,
            wide,
        ),
        (
            "3-chief-omp",
            Chief,
            Some([Missing, Missing, omp()]),
            0,
            wide,
        ),
        ("3-chief-small", Chief, Some(mixed()), 2, small),
        ("3-model-menu", Chief, Some(mixed()), 0, wide),
        ("4-chat", Chief, Some(mixed()), 1, wide),
        ("5-skipped", Name, None, 0, wide),
        ("6-settings", Name, None, 0, wide),
        ("6-again", Chief, Some(mixed()), 1, wide),
        ("7-color-picker", Chief, Some(mixed()), 1, wide),
    ];
    for (name, at, statuses, shared, size) in scenes {
        let store = store();
        {
            let db = locked(&store).unwrap();
            db.initialize_main_bot(None).unwrap();
            let state = db.ui_state().unwrap().unwrap();
            let mut state: serde_json::Value = serde_json::from_str(&state).unwrap();
            state["setup"] = serde_json::json!(at);
            db.save_ui_state(&state.to_string()).unwrap();
        }
        let (window, clis) = launch(&mut cx, &store);
        let (width, height) = size;
        window
            .update(&mut cx, |shell, window, cx| {
                window.resize(vorkui::size(px(width), px(height)));
                let add = folders[..shared].to_vec();
                if !add.is_empty() {
                    shell.change_folders(add, None, cx);
                }
            })
            .unwrap();
        cx.run_until_parked();
        for status in statuses.into_iter().flatten() {
            clis.try_recv().unwrap().reply.try_send(status).unwrap();
        }
        cx.run_until_parked();
        let mut act = |step: fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            window.update(&mut cx, step).unwrap();
            cx.run_until_parked();
        };
        match name {
            "4-chat" => act(|shell, _, cx| shell.finish_setup(true, cx)),
            "5-skipped" => act(|shell, _, cx| shell.finish_setup(false, cx)),
            "6-settings" => act(|shell, window, cx| {
                shell.open_settings(crate::settings::Section::General, window, cx)
            }),
            "6-again" => {
                act(|shell, _, cx| shell.finish_setup(true, cx));
                act(|shell, window, cx| shell.open_setup(window, cx));
                act(|shell, _, cx| {
                    let setup = shell.visible_setup().unwrap().clone();
                    setup.update(cx, |setup, cx| setup.step_for_capture(Chief, cx));
                });
                for status in mixed() {
                    clis.try_recv().unwrap().reply.try_send(status).unwrap();
                }
                cx.run_until_parked();
            }
            "7-color-picker" => {
                act(|shell, _, cx| shell.finish_setup(true, cx));
                act(|shell, window, cx| {
                    shell
                        .bot_manager()
                        .update(cx, |bots, cx| bots.open_look_for_capture(window, cx))
                });
            }
            "3-model-menu" => {
                let visual = &mut VisualTestContext::from_window(window.into(), &mut cx);
                visual.refresh().unwrap();
                click(visual, "setup-model");
            }
            _ => {}
        }
        if name != "1-asleep" {
            vorkspace_ui::clock::settle_animations(window, &mut cx);
        }
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
    let window = cx
        .open_window(vorkui::size(px(760.), px(290.)), |_, cx| {
            cx.new_entity(|_| LookSheet)
        })
        .unwrap();
    cx.run_until_parked();
    cx.capture_screenshot(window.into())
        .unwrap()
        .save(output.join("7-sizes.png"))
        .unwrap();
}

/// Chief at every size the app draws, above a blue Bot for comparison.
struct LookSheet;
impl Render for LookSheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use vorkspace_core::bot::{Bot, COLOR_CHIEF, COLORS_BOT};
        let row = |shape: &str, color: u32, status: Option<&'static str>| {
            let bot = Bot {
                shape: shape.into(),
                color,
                ..Bot::default()
            };
            let sizes = [14., 15., 16., 17., 18., 20., 22., 26., 56.];
            div()
                .flex()
                .items_center()
                .gap_4()
                .children(sizes.map(|side| match status {
                    Some(status) => crate::avatar::bot_avatar(&bot, status, side),
                    None => crate::avatar::waking_avatar(&bot, 0., side),
                }))
        };
        let looks = [("hex", COLOR_CHIEF), ("squircle", COLORS_BOT[0])];
        div()
            .size_full()
            .bg(floating_fill())
            .p_4()
            .flex()
            .gap_6()
            .children(looks.map(|(shape, color)| {
                div().flex().flex_col().gap_1().children(
                    [Some("idle"), Some("working"), Some("needs-you"), None]
                        .map(|status| row(shape, color, status)),
                )
            }))
    }
}
