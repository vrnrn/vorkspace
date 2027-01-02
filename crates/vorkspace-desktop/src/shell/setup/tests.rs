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

fn unchecked() -> CliStatus {
    Unknown("Installed, but omp can’t report whether it’s signed in.".into())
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
fn every_cli_is_offered_and_none_is_picked() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    // Answered while the name is still on screen.
    answer(&clis, visual, [SignedOut, SignedIn, Missing]);
    assert!(visual.debug_bounds("setup-back").is_none());
    press(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    for cli in ["setup-use-claude", "setup-use-codex", "setup-use-omp"] {
        assert!(visual.debug_bounds(cli).is_some(), "{cli}");
    }
    assert!(visual.debug_bounds("setup-cli-list").is_none());
    let prefs = saved(&store).preferences;
    assert_eq!(prefs.default_provider, None);
    // What today's rules give, until a person picks.
    assert_eq!(prefs.default_access, None);
    click(visual, "setup-access-supervised");
    // The only CLI that works still waits for a person to pick it.
    window
        .update(visual, |shell, window, cx| shell.focus_active(window, cx))
        .unwrap();
    press(visual, "enter");
    click(visual, "setup-next");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    click(visual, "setup-use-codex");
    click(visual, "setup-next");
    assert_eq!(step(window, visual), None);
    let prefs = saved(&store).preferences;
    assert_eq!(prefs.default_provider.as_deref(), Some("codex"));
    assert_eq!(prefs.default_access.as_deref(), Some("supervised"));
    assert!(prefs.default_models.is_empty(), "the model stays the CLI's");
}

#[test]
fn picking_a_cli_says_what_it_needs_and_moves_nothing() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedOut, unchecked()]);
    let places = |visual: &mut VisualTestContext| {
        ["setup-eyes", "setup-use-claude", "setup-next"]
            .map(|name| visual.debug_bounds(name).unwrap())
    };
    let before = places(visual);
    let provider = || saved(&store).preferences.default_provider;
    // It isn't signed in, so it can't be used or become the default.
    click(visual, "setup-use-codex");
    assert_eq!(places(visual), before);
    assert_eq!(provider(), None);
    click(visual, "setup-next");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    // omp only asks first, so the other choice is there but can't be made.
    click(visual, "setup-use-omp");
    assert_eq!(places(visual), before);
    assert_eq!(provider().as_deref(), Some("omp"));
    click(visual, "setup-access-auto");
    assert_eq!(saved(&store).preferences.default_access, None);
    click(visual, "setup-use-claude");
    assert_eq!(places(visual), before);
    click(visual, "setup-access-auto");
    let access = saved(&store).preferences.default_access;
    assert_eq!(access.as_deref(), Some("auto"));
    // Signed in meanwhile, in a terminal.
    click(visual, "setup-use-codex");
    click(visual, "setup-recheck");
    answer(&clis, visual, [SignedIn, SignedIn, unchecked()]);
    assert!(visual.debug_bounds("setup-recheck").is_none());
    press(visual, "enter");
    assert_eq!(step(window, visual), None);
    assert_eq!(provider().as_deref(), Some("codex"));
}

#[test]
fn a_cli_can_be_picked_as_soon_as_it_answers() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    let asked = [(); 3].map(|()| clis.try_recv().unwrap());
    assert!(visual.debug_bounds("setup-checking").is_some());
    press(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    asked[1].reply.try_send(SignedIn).unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("setup-checking").is_none());
    // Claude Code hasn't answered, so it can be picked but not used.
    click(visual, "setup-use-claude");
    click(visual, "setup-next");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    asked[0].reply.try_send(SignedIn).unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    click(visual, "setup-next");
    assert_eq!(step(window, visual), None);
}

#[test]
fn signing_in_and_checking_again_brings_the_question() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [Missing, SignedOut, Missing]);
    assert!(visual.debug_bounds("setup-claude-missing").is_some());
    assert!(visual.debug_bounds("setup-codex-signed-out").is_some());
    assert!(visual.debug_bounds("setup-access-auto").is_none());
    click(visual, "setup-copy-codex");
    visual.update(|_, cx| {
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("codex login"));
    });
    press(visual, "enter");
    // The list stays while it is checked, without claiming anything.
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("setup-codex-checking").is_some());
    let first = [(); 3].map(|()| clis.try_recv().unwrap());
    press(visual, "enter");
    assert!(clis.is_empty(), "one check at a time");
    for (ask, status) in first.iter().zip([Missing, SignedIn, Missing]) {
        ask.reply.try_send(status).unwrap();
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("setup-cli-list").is_none());
    assert!(visual.debug_bounds("setup-use-codex").is_some());
    assert!(visual.debug_bounds("setup-access-auto").is_some());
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
    for ask in &old {
        let _ = ask.reply.try_send(SignedIn);
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("setup-checking").is_some());
    // Leaving setup stops what is still running.
    click(visual, "setup-skip");
    assert!(new.iter().all(|ask| ask.cancel.load(Ordering::Relaxed)));
}

#[test]
fn with_no_cli_the_way_out_is_home() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [Missing, Missing, Missing]);
    assert!(visual.debug_bounds("setup-cli-list").is_some());
    click(visual, "setup-check");
    answer(&clis, visual, [Missing, Missing, Missing]);
    press(visual, "enter");
    let done = saved(&store);
    assert_eq!(done.setup, None);
    assert!(done.setup_skipped, "Home still offers it");
    assert_eq!(done.preferences.default_provider, None);
    window
        .update(visual, |shell, _, _| assert!(shell.showing_home()))
        .unwrap();
    // Chief's chat waits until there is a CLI to start it with.
    assert!(locked(&store).unwrap().sessions().unwrap().is_empty());
}

#[test]
fn omp_asks_first_and_says_what_it_does_not_know() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [Missing, SignedOut, unchecked()]);
    click(visual, "setup-use-omp");
    assert!(visual.debug_bounds("setup-recheck").is_none());
    click(visual, "setup-next");
    window
        .update(visual, |shell, _, cx| {
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            let chat = chat.read(cx);
            assert_eq!(chat.summary.provider, "omp");
            assert_eq!(chat.settings.access, AccessMode::Supervised);
        })
        .unwrap();
}

#[test]
fn quitting_resumes_on_the_same_screen_with_the_choices_made() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, _clis) = launch(cx, &store);
    quit(window, cx);
    let (window, _clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(step(window, visual), Some(SetupStep::Name));
    press(visual, "cmd-a backspace");
    visual.simulate_input("  Robin ");
    press(visual, "enter");
    quit(window, cx);
    let between = saved(&store);
    assert_eq!(between.setup, Some(SetupStep::Chief));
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
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    click(visual, "setup-use-codex");
    click(visual, "setup-access-supervised");
    quit(window, cx);

    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    press(visual, "enter");
    let done = saved(&store);
    assert_eq!(done.setup, None);
    assert!(!done.setup_skipped);
    assert_eq!(done.preferences.default_provider.as_deref(), Some("codex"));
    let access = done.preferences.default_access;
    assert_eq!(access.as_deref(), Some("supervised"));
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
    press(visual, "enter");
    answer(&clis, visual, [Missing, SignedIn, Missing]);
    click(visual, "setup-use-codex");
    click(visual, "setup-access-supervised");
    window
        .update(visual, |shell, _, cx| {
            // A folder from Settings is still being saved when setup ends.
            shell.change_folders(vec![folder.clone()], None, cx);
            shell.finish_setup(true, cx);
            assert_eq!(saved(&store).setup, Some(SetupStep::Chief));
            let roots = locked(&store).unwrap().filesystem_roots().unwrap();
            assert!(roots.is_empty());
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
fn a_rejected_cli_never_becomes_the_default_or_opens_a_chat() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(
        &clis,
        visual,
        [
            SignedIn,
            Missing,
            CliStatus::Unavailable("Wrong program".into()),
        ],
    );
    click(visual, "setup-use-omp");
    assert!(visual.debug_bounds("setup-recheck").is_some());
    click(visual, "setup-next");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    assert_eq!(saved(&store).preferences.default_provider, None);
    assert!(locked(&store).unwrap().sessions().unwrap().is_empty());
}

#[test]
fn parked_setup_follows_settings_without_replacing_a_name_being_typed() {
    for editing in [false, true] {
        let cx = &mut TestAppContext::new();
        let store = store();
        let (window, clis) = launch(cx, &store);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        answer(&clis, visual, [SignedIn, SignedIn, Missing]);
        if editing {
            press(visual, "cmd-a");
            visual.simulate_input("Casey");
        }
        press(visual, "cmd-,");
        assert_eq!(step(window, visual), None);
        window
            .update(visual, |shell, w, cx| {
                shell.edit_preferences(Some(w), cx, |prefs| {
                    prefs.profile_name = "Robin".into();
                    prefs.default_provider = Some("codex".into());
                });
            })
            .unwrap();
        press(visual, "escape");
        press(visual, "enter");
        assert_eq!(step(window, visual), Some(SetupStep::Chief));
        assert_eq!(
            saved(&store).preferences.profile_name,
            if editing { "Casey" } else { "Robin" }
        );
        click(visual, "setup-next");
        assert_eq!(step(window, visual), None);
        window
            .update(visual, |shell, _, cx| {
                let chat = shell.bot_manager().read(cx).chat().unwrap();
                assert_eq!(chat.read(cx).summary.provider, "codex");
            })
            .unwrap();
    }
}

#[test]
fn finishing_setup_does_not_close_a_replacement_while_a_folder_write_finishes() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let folder = tempfile::tempdir().unwrap();
    let (window, _clis) = launch(cx, &store);
    let replacement = window
        .update(cx, |shell, window, cx| {
            shell.change_folders(vec![folder.path().canonicalize().unwrap()], None, cx);
            shell.finish_setup(false, cx);
            shell.open_setup(window, cx);
            shell.pages.setup.as_ref().unwrap().entity_id()
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.visible_setup().unwrap().entity_id(), replacement);
            assert_eq!(shell.workspace.setup, Some(SetupStep::Name));
            assert!(!shell.workspace.setup_skipped);
        })
        .unwrap();
    assert_eq!(saved(&store).setup, Some(SetupStep::Name));
    assert_eq!(locked(&store).unwrap().filesystem_roots().unwrap().len(), 1);
}

#[test]
fn skipping_either_screen_goes_home_which_offers_it_until_it_is_finished() {
    for screen in [SetupStep::Name, SetupStep::Chief] {
        let cx = &mut TestAppContext::new();
        let store = store();
        let (window, _clis) = launch(cx, &store);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        if screen == SetupStep::Chief {
            press(visual, "enter");
        }
        click(visual, "setup-skip");
        assert!(visual.debug_bounds("workspace-home").is_some());
        let skipped = saved(&store);
        assert_eq!(skipped.setup, None);
        let name = if screen == SetupStep::Chief {
            "Sam"
        } else {
            ""
        };
        assert_eq!(skipped.preferences.profile_name, name);
        assert_eq!(skipped.preferences.default_provider, None);
        quit(window, cx);
        let (window, clis) = launch(cx, &store);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert_eq!(step(window, visual), None);
        click(visual, "home-setup");
        assert_eq!(step(window, visual), Some(SetupStep::Name));
        press(visual, "enter");
        let again = saved(&store).setup;
        assert_eq!(again, None, "a second visit never comes back by itself");
        click(visual, "setup-skip");
        assert!(visual.debug_bounds("home-start").is_some());
        click(visual, "home-setup");
        press(visual, "enter");
        while clis.len() > 3 {
            clis.try_recv().unwrap();
        }
        answer(&clis, visual, [SignedIn, Missing, Missing]);
        click(visual, "setup-use-claude");
        click(visual, "setup-next");
        for _ in 0..2 {
            window
                .update(visual, |shell, window, cx| shell.show_home(window, cx))
                .unwrap();
            visual.run_until_parked();
            visual.refresh().unwrap();
            assert!(visual.debug_bounds("workspace-home").is_some());
            assert!(visual.debug_bounds("home-start").is_none());
            // Going through it again and leaving early doesn't undo it.
            window
                .update(visual, |shell, window, cx| shell.open_setup(window, cx))
                .unwrap();
            visual.run_until_parked();
            visual.refresh().unwrap();
            click(visual, "setup-skip");
            assert!(visual.debug_bounds("home-start").is_none());
        }
    }
}

#[test]
fn going_through_setup_again_keeps_the_chat_and_its_settings() {
    let cx = &mut TestAppContext::new();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    click(visual, "setup-use-claude");
    click(visual, "setup-next");
    let chat = |visual: &mut VisualTestContext| {
        window
            .update(visual, |shell, _, cx| {
                let chat = shell.bot_manager().read(cx).chat().unwrap();
                let chat = chat.read(cx);
                let provider = chat.summary.provider.clone();
                (chat.summary.id, provider, chat.settings.access)
            })
            .unwrap()
    };
    let before = chat(visual);
    assert_eq!(before.1, "claude");
    press(visual, "cmd-,");
    click(visual, "settings-open-setup");
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    assert!(visual.debug_bounds("setup-existing-chat").is_some());
    click(visual, "setup-use-codex");
    click(visual, "setup-access-supervised");
    click(visual, "setup-next");
    assert_eq!(chat(visual), before);
    let prefs = saved(&store).preferences;
    assert_eq!(prefs.default_provider.as_deref(), Some("codex"));
    assert_eq!(locked(&store).unwrap().sessions().unwrap().len(), 1);
}

#[test]
fn keys_move_through_setup_and_other_pages_leave_it_waiting() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedIn, Missing]);
    press(visual, "escape");
    assert_eq!(step(window, visual), Some(SetupStep::Name));
    press(visual, "enter");
    // Settings covers setup, and closing it returns there.
    press(visual, "cmd-,");
    assert_eq!(step(window, visual), None);
    visual.refresh().unwrap();
    window
        .update(visual, |shell, _, cx| {
            let setup = shell.pages.setup.as_ref().unwrap();
            assert!(!setup.read(cx).will_blink(), "a covered face sleeps");
        })
        .unwrap();
    press(visual, "escape");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    // Tab reaches Back, then the choices. Return presses the focused one only.
    press(visual, "tab tab");
    crate::controls::press_key(visual, "enter");
    assert_eq!(step(window, visual), Some(SetupStep::Chief));
    window
        .update(visual, |shell, window, cx| {
            let access = shell.workspace.preferences.default_access.as_deref();
            assert_eq!(access, Some("auto"), "it comes first");
            shell.focus_active(window, cx);
        })
        .unwrap();
    press(visual, "tab tab tab tab tab");
    crate::controls::press_key(visual, "enter");
    window
        .update(visual, |shell, window, cx| {
            let provider = shell.workspace.preferences.default_provider.as_deref();
            assert_eq!(provider, Some("codex"));
            shell.focus_active(window, cx);
        })
        .unwrap();
    press(visual, "enter");
    assert_eq!(step(window, visual), None, "Return continues afterwards");
}

#[test]
fn chief_offers_starters_that_fill_the_box_and_never_send() {
    let cx = &mut TestAppContext::new();
    let folder = tempfile::tempdir().unwrap();
    let store = store();
    let (window, clis) = launch(cx, &store);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, Missing, Missing]);
    click(visual, "setup-use-claude");
    click(visual, "setup-next");
    visual.refresh().unwrap();
    let chat = window
        .update(visual, |shell, _, cx| {
            shell.bot_manager().read(cx).chat().unwrap()
        })
        .unwrap();
    let text = |visual: &mut VisualTestContext| {
        chat.read_with(visual, |chat, cx| chat.input.read(cx).content.to_string())
    };
    // Cancelling the folder picker, as tests do, changes nothing.
    click(visual, "bot-starter-2");
    assert_eq!(text(visual), "");
    let share = |visual: &mut VisualTestContext| {
        window
            .update(visual, |shell, window, cx| {
                shell.bot_manager().update(cx, |bots, cx| {
                    let folders = vec![folder.path().to_owned()];
                    bots.start_in_folder(chat.downgrade(), folders, cx)
                });
                // The user moves focus while the folder save is still pending.
                window.focus(&shell.focus, cx);
            })
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, window, _| {
                assert!(shell.focus.is_focused(window), "the save took focus back");
            })
            .unwrap();
    };
    // A rejected share offers the folder picker again in the same chat.
    locked(&store)
        .unwrap()
        .fail_setting_for_test(Some(("bot-roster", "SQLite error /private/storage")));
    share(visual);
    assert!(
        locked(&store)
            .unwrap()
            .filesystem_roots()
            .unwrap()
            .is_empty()
    );
    assert_eq!(text(visual), "");
    assert!(visual.debug_bounds("bot-error").is_none());
    assert!(visual.debug_bounds("retry-starter-folder").is_some());
    locked(&store).unwrap().fail_setting_for_test(None);
    click(visual, "bot-starter-0");
    assert_eq!(text(visual), "Help me plan what to build next.");
    click(visual, "bot-starter-1");
    assert_eq!(
        text(visual),
        "Help me plan what to build next.",
        "typed text stays"
    );
    // Something was typed while the folder picker was open.
    share(visual);
    assert_eq!(text(visual), "Help me plan what to build next.");
    chat.update(visual, |chat, cx| {
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx))
    });
    share(visual);
    assert!(visual.debug_bounds("retry-starter-folder").is_none());
    let name = folder.path().file_name().unwrap().to_string_lossy();
    let about = format!("Look around {name} and tell me how it works.");
    assert_eq!(text(visual), about);
    assert_eq!(locked(&store).unwrap().filesystem_roots().unwrap().len(), 1);
    chat.update(visual, |chat, cx| {
        assert!(!chat.summary.has_messages && !chat.turn_in_flight());
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
    });
    visual.run_until_parked();
    visual.refresh().unwrap();
    // With a folder shared, the same starter needs no picker.
    click(visual, "bot-starter-2");
    assert_eq!(text(visual), about);
    window
        .update(visual, |_, window, cx| {
            assert!(chat.read(cx).input.focus_handle(cx).is_focused(window));
        })
        .unwrap();
    chat.update(visual, |chat, cx| {
        chat.summary.has_messages = true;
        cx.notify();
    });
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-starter-0").is_none());
}

/// Draw a frame and report whether the page asks for another.
fn frames(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> usize {
    cx.update_window(window.into(), |_, window, cx| {
        let ran = window.simulate_next_frame(cx);
        window.draw(cx);
        ran
    })
    .unwrap()
}

#[test]
fn the_face_moves_only_where_it_can_be_seen() {
    let second = std::time::Duration::from_secs(1);
    for (reduced, active, shown) in [
        (false, true, true),
        (true, true, true),
        (false, false, true),
        (false, true, false),
    ] {
        let cx = &mut TestAppContext::new();
        cx.update(|cx| cx.set_reduce_motion(reduced));
        let (window, _clis) = launch(cx, &store());
        cx.update_window(window.into(), |_, window, _| window.activate_window())
            .unwrap();
        if !active {
            VisualTestContext::from_window(window.into(), cx).deactivate_window();
        }
        if !shown {
            VisualTestContext::from_window(window.into(), cx).simulate_window_visibility(false);
        }
        cx.run_until_parked();
        let lively = active && shown && !reduced;
        frames(window, cx);
        assert_eq!(frames(window, cx) > 0, lively, "opening its eyes");
        cx.advance_clock(second);
        frames(window, cx);
        assert_eq!(frames(window, cx), 0, "then it holds still");
        let blinked = (0..60).any(|_| {
            cx.advance_clock(second / 10);
            cx.run_until_parked();
            frames(window, cx) > 0
        });
        assert_eq!(blinked, lively, "a blink");
        cx.advance_clock(second);
        frames(window, cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.simulate_mouse_move(vorkui::point(px(900.), px(500.)), None, Default::default());
        assert_eq!(frames(window, cx) > 0, lively, "a glance");
        cx.advance_clock(second);
        frames(window, cx);
        assert_eq!(frames(window, cx), 0);
    }
}

#[test]
fn both_screens_fit_the_smallest_window() {
    let cx = &mut TestAppContext::new();
    let (window, clis) = launch(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |_, window, _| {
            window.resize(vorkui::size(px(820.), px(520.)))
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let inside = |visual: &mut VisualTestContext, top: &'static str| {
        let eyes = visual.debug_bounds("setup-eyes").unwrap();
        let next = visual.debug_bounds("setup-next").unwrap();
        assert!(eyes.top() >= px(0.) && eyes.bottom() < next.top());
        assert!(next.bottom() <= px(512.), "{top}: {next:?}");
        assert!(visual.debug_bounds(top).is_some());
        // The corner button stays clear of everything in the middle.
        let skip = visual.debug_bounds("setup-skip").unwrap();
        assert!(skip.left() > next.right() && skip.bottom() <= px(520.));
        for name in ["setup-cli-list", "setup-cli-note", "setup-access-auto"] {
            let part = visual.debug_bounds(name);
            assert!(part.is_none_or(|part| !part.intersects(&skip)), "{name}");
        }
    };
    inside(visual, "setup-name");
    press(visual, "enter");
    answer(&clis, visual, [Missing, SignedOut, Missing]);
    inside(visual, "setup-cli-list");
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, SignedIn, unchecked()]);
    inside(visual, "setup-use-omp");
    click(visual, "setup-use-omp");
    inside(visual, "setup-cli-note");
}

/// Reach the last button in a window where the face may move.
fn about_to_arrive(cx: &mut TestAppContext, store: &Database) -> WindowHandle<Shell> {
    let (window, clis) = launch(cx, store);
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    answer(&clis, visual, [SignedIn, Missing, Missing]);
    click(visual, "setup-use-claude");
    window
        .update(visual, |shell, window, cx| shell.focus_active(window, cx))
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, cx);
    window
}

/// Let only the clock and the frames the window asks for run.
fn wait(window: WindowHandle<Shell>, cx: &mut TestAppContext, millis: u64) {
    for _ in 0..millis / 20 {
        cx.advance_clock(std::time::Duration::from_millis(20));
        cx.run_until_parked();
        frames(window, cx);
    }
}

fn arriving(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    window
        .update(cx, |shell, _, _| shell.pages.arrival.is_some())
        .unwrap()
}

/// The last part of finishing, without the writes that come before it.
fn open_chief(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let setup = shell.pages.setup.take().unwrap();
    shell.pages.setup_events = None;
    shell.workspace.setup = None;
    shell.arrive(&setup, cx);
    shell.ask_main_bot(window, cx);
}

#[test]
fn arriving_finishes_by_itself_once_the_chat_is_there() {
    let cx = &mut TestAppContext::new();
    let window = about_to_arrive(cx, &store());
    window
        .update(cx, |shell, _, cx| shell.finish_setup(true, cx))
        .unwrap();
    cx.run_until_parked();
    frames(window, cx);
    assert!(arriving(window, cx));
    wait(window, cx, 200);
    assert!(arriving(window, cx), "it takes about half a second");
    wait(window, cx, 400);
    assert!(!arriving(window, cx));
    assert_eq!(frames(window, cx), 0, "and then nothing moves");
}

#[test]
fn arriving_ends_at_once_when_the_chat_cannot_open() {
    let cx = &mut TestAppContext::new();
    let store = store();
    {
        // Chief points at a conversation that is gone.
        let db = locked(&store).unwrap();
        db.initialize_main_bot(None).unwrap();
        let mut roster = Roster::load(&db).unwrap();
        roster.bots[0].session_id = Some(9_999);
        roster.save(&db).unwrap();
    }
    let window = about_to_arrive(cx, &store);
    window
        .update(cx, |shell, _, cx| shell.finish_setup(true, cx))
        .unwrap();
    cx.run_until_parked();
    frames(window, cx);
    assert!(!arriving(window, cx));
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-error-close").is_some());
}

#[test]
fn a_chat_with_messages_simply_appears() {
    let cx = &mut TestAppContext::new();
    let window = about_to_arrive(cx, &store());
    window
        .update(cx, |shell, _, cx| shell.finish_setup(true, cx))
        .unwrap();
    cx.run_until_parked();
    wait(window, cx, 600);
    window
        .update(cx, |shell, window, cx| {
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            chat.update(cx, |chat, _| chat.summary.has_messages = true);
            shell.open_setup(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    frames(window, cx);
    window
        .update(cx, |shell, _, cx| shell.finish_setup(true, cx))
        .unwrap();
    cx.run_until_parked();
    frames(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let header = visual.debug_bounds("bot-chat-header").unwrap();
    assert_eq!(header.size.height, px(crate::bot_header::CHAT_HEIGHT));
    // Its small face is beside the name, not where the large one would be.
    assert!(!arriving(window, cx));
}

#[test]
fn arriving_gives_up_on_a_chat_that_never_answers() {
    let cx = &mut TestAppContext::new();
    let window = about_to_arrive(cx, &store());
    window
        .update(cx, |shell, window, cx| {
            let roster = shell.app_core.read(cx).bot_roster.clone();
            roster.update(cx, |roster, cx| roster.stall_writes(cx));
            open_chief(shell, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    wait(window, cx, 1_400);
    assert!(arriving(window, cx), "a slow chat is worth a moment");
    wait(window, cx, 200);
    assert!(!arriving(window, cx));
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("rail-home").is_some());
}

#[test]
fn typing_ends_the_arrival_and_keeps_the_text() {
    let cx = &mut TestAppContext::new();
    let window = about_to_arrive(cx, &store());
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    press(visual, "enter");
    visual.refresh().unwrap();
    visual.simulate_input("hello");
    press(visual, "backspace");
    assert!(!arriving(window, cx));
    window
        .update(cx, |shell, _, cx| {
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            assert_eq!(chat.read(cx).input.read(cx).content, "hell");
        })
        .unwrap();
}

#[test]
fn the_eyes_keep_their_size_and_the_choices_match() {
    for (width, height) in [(1400., 900.), (820., 520.), (570., 520.)] {
        let cx = &mut TestAppContext::new();
        let (window, clis) = launch(cx, &store());
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |_, window, _| {
                window.resize(vorkui::size(px(width), px(height)))
            })
            .unwrap();
        press(visual, "enter");
        visual.refresh().unwrap();
        let size = |visual: &mut VisualTestContext, name: &'static str| {
            visual.debug_bounds(name).unwrap().size
        };
        assert!(visual.debug_bounds("setup-checking").is_some());
        let eyes = size(visual, "setup-eyes");
        for (statuses, shows) in [
            ([Missing, Missing, SignedOut], "setup-cli-list"),
            ([Missing, Missing, unchecked()], "setup-use-omp"),
            ([SignedIn, Missing, Missing], "setup-access-auto"),
        ] {
            answer(&clis, visual, statuses);
            assert!(visual.debug_bounds(shows).is_some(), "{shows}");
            assert_eq!(size(visual, "setup-eyes"), eyes, "{shows}");
            window
                .update(visual, |shell, _, cx| {
                    let setup = shell.visible_setup().unwrap().clone();
                    setup.update(cx, |setup, cx| setup.check(cx));
                })
                .unwrap();
            visual.run_until_parked();
        }
        answer(&clis, visual, [SignedIn, Missing, Missing]);
        let cards = ["setup-access-supervised", "setup-access-auto"];
        let [first, second] = cards.map(|card| size(visual, card));
        assert_eq!(first, second);
        let detail = size(visual, "setup-access-auto-detail");
        assert!(detail.height <= px(40.), "{width}: {detail:?}");
    }
}

/// Draws both screens in every state for review.
#[test]
#[ignore = "Requires Metal and VORKSPACE_UI_PARITY_DIR"]
fn setup_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_UI_PARITY_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    use SetupStep::{Chief, Name};
    type Scene<'a> = (&'a str, SetupStep, Option<[CliStatus; 3]>, (f32, f32));
    let (usual, small, large) = ((1080., 720.), (820., 520.), (2400., 1400.));
    let ready = || Some([SignedIn, SignedIn, Missing]);
    let none = || Some([Missing, Missing, Missing]);
    let out = || Some([SignedOut, Missing, Missing]);
    let scenes: Vec<Scene> = vec![
        ("1-face", Name, None, usual),
        ("1-face-small", Name, None, small),
        ("1-face-large", Name, None, large),
        ("1-face-asleep", Name, None, usual),
        ("2-question", Chief, ready(), usual),
        ("2-question-small", Chief, ready(), small),
        ("2-question-large", Chief, ready(), large),
        ("2-question-focus", Chief, ready(), usual),
        ("2-codex", Chief, ready(), usual),
        (
            "2-pick-signed-out",
            Chief,
            Some([SignedOut, SignedIn, Missing]),
            usual,
        ),
        ("2-pick-missing-small", Chief, ready(), small),
        ("2-no-cli", Chief, none(), usual),
        ("2-no-cli-small", Chief, none(), small),
        ("2-signed-out", Chief, out(), usual),
        ("2-signed-out-small", Chief, out(), small),
        ("2-omp", Chief, Some([Missing, Missing, unchecked()]), usual),
        ("2-checking", Chief, None, usual),
        ("3-chat", Chief, ready(), usual),
        ("3-chat-small", Chief, ready(), small),
        ("3-arriving-1", Chief, ready(), usual),
        ("3-arriving-2", Chief, ready(), usual),
        ("3-arriving-3", Chief, ready(), usual),
        ("4-again", Chief, ready(), usual),
        ("5-home-skipped", Name, None, usual),
        ("5-home-finished", Chief, ready(), usual),
    ];
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    for (name, at, statuses, (width, height)) in scenes {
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
        cx.update_window(window.into(), |_, window, _| {
            window.activate_window();
            window.resize(vorkui::size(px(width), px(height)));
        })
        .unwrap();
        cx.run_until_parked();
        for status in statuses.clone().into_iter().flatten() {
            clis.try_recv().unwrap().reply.try_send(status).unwrap();
        }
        cx.run_until_parked();
        if name != "1-face-asleep" {
            vorkspace_ui::clock::settle_animations(window, &mut cx);
        }
        let mut finish = |open_chat: bool| {
            window
                .update(&mut cx, |shell, _, cx| shell.finish_setup(open_chat, cx))
                .unwrap();
            cx.run_until_parked();
        };
        match name {
            "2-codex" | "2-omp" | "2-pick-signed-out" | "2-pick-missing-small" => {
                let kind = match name {
                    "2-codex" => Kind::Codex,
                    "2-pick-signed-out" => Kind::Claude,
                    _ => Kind::Omp,
                };
                window
                    .update(&mut cx, |shell, _, cx| {
                        let setup = shell.visible_setup().unwrap().clone();
                        setup.update(cx, |setup, cx| setup.select_for_capture(kind, cx));
                    })
                    .unwrap()
            }
            "2-question-focus" => {
                let visual = &mut VisualTestContext::from_window(window.into(), &mut cx);
                press(visual, "tab tab tab tab");
            }
            "3-chat" | "3-chat-small" => {
                finish(true);
                vorkspace_ui::clock::settle_animations(window, &mut cx);
            }
            "3-arriving-1" | "3-arriving-2" | "3-arriving-3" => {
                finish(true);
                frames(window, &mut cx);
                let part = name.ends_with('1') as u64 * 60
                    + name.ends_with('2') as u64 * 140
                    + name.ends_with('3') as u64 * 250;
                cx.advance_clock(std::time::Duration::from_millis(part));
                frames(window, &mut cx);
            }
            "4-again" => {
                finish(true);
                window
                    .update(&mut cx, |shell, window, cx| shell.open_setup(window, cx))
                    .unwrap();
                cx.run_until_parked();
                for status in statuses.into_iter().flatten() {
                    clis.try_recv().unwrap().reply.try_send(status).unwrap();
                }
                let visual = &mut VisualTestContext::from_window(window.into(), &mut cx);
                press(visual, "enter");
                vorkspace_ui::clock::settle_animations(window, &mut cx);
            }
            "5-home-skipped" => finish(false),
            "5-home-finished" => {
                finish(true);
                window
                    .update(&mut cx, |shell, window, cx| shell.show_home(window, cx))
                    .unwrap();
            }
            _ => {}
        }
        cx.run_until_parked();
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
