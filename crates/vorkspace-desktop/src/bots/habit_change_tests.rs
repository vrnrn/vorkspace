use super::*;
use vorkspace_core::{bot::habits::FileChange, files::FileSnapshot};

fn show(s: &Setup, route: Route, habits: Vec<Habit>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        input::bind(cx);
        crate::popover::bind(cx);
    });
    s.window
        .update(cx, |shell, window, cx| {
            window.resize(vorkui::size(px(1100.), px(1100.)));
            shell.workspace.right_panel_width = 400.;
            s.manager.update(cx, |manager, cx| {
                manager.settings = Some(SettingsSection::Habits);
                manager.route = Some(route);
                manager.habits = habits;
                cx.notify();
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
}

fn click(visual: &mut vorkui::VisualTestContext, selector: &str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

#[test]
fn new_habit_file_condition_is_optional_and_invalid_paths_preserve_the_draft() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    show(&s, Route::NewHabit, Vec::new(), cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    assert!(visual.debug_bounds("bot-habit-project-picker").is_none());
    click(visual, "bot-habit-condition-toggle");
    assert!(visual.debug_bounds("bot-habit-project-picker").is_some());
    s.manager.update(visual, |manager, cx| {
        for (key, text) in [
            ("habit-name", "Build review"),
            ("habit-instructions", "Report changes to the build status."),
            ("habit-file", "../outside.txt"),
        ] {
            manager.fields[key].update(cx, |field, cx| field.set_text(text.into(), cx));
        }
        cx.notify();
    });
    visual.run_until_parked();
    click(visual, "bot-habit-save");
    assert!(habits::load(&s.root, &s.id).unwrap().is_empty());
    assert!(
        s.manager
            .read_with(visual, |manager, cx| manager.value("habit-name", cx)
                == "Build review")
    );
    assert!(
        s.manager
            .read_with(visual, |manager, _| manager.route == Some(Route::NewHabit))
    );
    s.manager.update(visual, |manager, cx| {
        manager.fields["habit-file"].update(cx, |field, cx| {
            field.set_text("build/status.txt".into(), cx)
        });
        cx.notify();
    });
    visual.run_until_parked();
    click(visual, "bot-habit-save");
    let saved = habits::load(&s.root, &s.id).unwrap();
    assert_eq!(saved.len(), 1);
    let condition = saved[0].only_when_changed.as_ref().unwrap();
    assert_eq!(condition.project, s.project);
    assert_eq!(condition.path, "build/status.txt");
    assert!(condition.baseline.is_none());
    assert!(
        s.manager
            .read_with(visual, |manager, _| manager.route.is_none())
    );
}

#[test]
fn existing_habit_condition_can_be_edited_and_removed_without_replacing_the_habit() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let mut habit = Habit::new(
        "Build review".into(),
        "Review builds".into(),
        habits::Schedule::default(),
        vorkspace_core::time::now_ms(),
    )
    .unwrap();
    habit.only_when_changed =
        Some(FileChange::new(s.project.clone(), "status.txt".into()).unwrap());
    habits::add(&s.root, &s.id, habit.clone()).unwrap();
    show(&s, Route::Habit(habit.id.clone()), vec![habit.clone()], cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    assert!(visual.debug_bounds("bot-habit-condition").is_some());
    click(visual, "bot-habit-condition-edit");
    assert!(
        s.manager
            .read_with(visual, |manager, cx| manager.value("habit-file", cx)
                == "status.txt")
    );
    s.manager.update(visual, |manager, cx| {
        manager.fields["habit-file"].update(cx, |field, cx| {
            field.set_text("build/new-status.txt".into(), cx)
        });
        cx.notify();
    });
    visual.run_until_parked();
    click(visual, "bot-habit-condition-save");
    let saved = habits::load(&s.root, &s.id).unwrap().remove(0);
    assert_eq!(saved.id, habit.id);
    assert_eq!(saved.instructions, habit.instructions);
    assert_eq!(saved.schedule, habit.schedule);
    assert_eq!(
        saved.only_when_changed.unwrap().path,
        "build/new-status.txt"
    );
    click(visual, "bot-habit-condition-edit");
    click(visual, "bot-habit-condition-toggle");
    assert!(visual.debug_bounds("bot-habit-project-picker").is_none());
    click(visual, "bot-habit-condition-save");
    assert!(
        habits::load(&s.root, &s.id).unwrap()[0]
            .only_when_changed
            .is_none()
    );
}

#[test]
fn a_blocked_change_keeps_manual_run_available_without_advancing_its_cursor() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let now = vorkspace_core::time::now_ms();
    let mut habit = Habit::new(
        "Build review".into(),
        "Review builds".into(),
        habits::Schedule::default(),
        now,
    )
    .unwrap();
    let mut condition = FileChange::new(s.project.clone(), "status.txt".into()).unwrap();
    let baseline = FileSnapshot {
        digest: "a".repeat(64),
        bytes: 1,
        observed_at: now - 1000,
    };
    condition.baseline = Some(baseline.clone());
    condition.pending = Some(FileSnapshot {
        digest: "b".repeat(64),
        bytes: 1,
        observed_at: now,
    });
    condition.blocked = Some("Provider completion was unconfirmed".into());
    habit.only_when_changed = Some(condition);
    habit.next_run_at = now - 1;
    habits::add(&s.root, &s.id, habit.clone()).unwrap();
    // Keep this interaction local: this test checks admission, never starts a provider.
    s.manager
        .update(cx, |manager, _| manager.scheduler.busy = true);
    show(&s, Route::Habit(habit.id.clone()), vec![habit], cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    assert!(visual.debug_bounds("bot-habit-change-retry").is_some());
    click(visual, "bot-habit-run");
    let saved = habits::load(&s.root, &s.id).unwrap().remove(0);
    assert!(
        saved.run_requested,
        "the blocked condition must not disable an explicit manual run"
    );
    let condition = saved.only_when_changed.unwrap();
    assert_eq!(condition.baseline, Some(baseline));
    assert!(condition.blocked.is_some());
    assert!(condition.in_flight.is_none());
}

#[test]
fn selected_project_file_uses_real_scheduled_baseline_skip_and_symlink_refusal() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let project = tempfile::tempdir().unwrap();
    let selected = project
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    std::fs::write(project.path().join("status.txt"), "Build passed").unwrap();
    s.window
        .update(cx, |shell, _, cx| shell.share(&selected, cx))
        .unwrap();
    s.manager
        .update(cx, |manager, _| manager.scheduler.busy = true);
    cx.run_until_parked();
    let sessions = locked(&s.store).unwrap().sessions().unwrap().len();
    show(&s, Route::NewHabit, Vec::new(), cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    click(visual, "bot-habit-condition-toggle");
    click(visual, "bot-habit-project-picker");
    click(visual, &format!("menu-action-{selected}"));
    s.manager.update(visual, |manager, cx| {
        assert_eq!(manager.value("habit-project", cx), selected);
        for (key, text) in [
            ("habit-name", "Build signal"),
            ("habit-instructions", "Review the current build status"),
            ("habit-file", "status.txt"),
        ] {
            manager.fields[key].update(cx, |field, cx| field.set_text(text.into(), cx));
        }
        cx.notify();
    });
    visual.run_until_parked();
    click(visual, "bot-habit-save");
    let habit = habits::load(&s.root, &s.id).unwrap().remove(0);
    assert_eq!(habit.only_when_changed.as_ref().unwrap().project, selected);
    let now = vorkspace_core::time::now_ms();
    let scan = |at| {
        habits::update(&s.root, &s.id, |all| {
            all[0].next_run_at = at;
            Ok(())
        })
        .unwrap();
        vorkspace_core::schedule::scan(&s.store, &s.root, vec![s.id.clone()], at)
    };
    assert!(scan(now).claim.is_none());
    let baseline = habits::load(&s.root, &s.id).unwrap()[0]
        .only_when_changed
        .as_ref()
        .unwrap()
        .baseline
        .clone();
    assert!(baseline.is_some());
    assert!(scan(now + 1000).claim.is_none());
    std::fs::remove_file(project.path().join("status.txt")).unwrap();
    assert!(scan(now + 2000).claim.is_none());
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("status.txt"),
        "Do not read this external signal",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("status.txt"),
        project.path().join("status.txt"),
    )
    .unwrap();
    assert!(scan(now + 3000).claim.is_none());
    s.manager.update(visual, |manager, cx| {
        manager.route = Some(Route::Habit(habit.id.clone()));
        manager.reload_files(&s.id, cx);
        cx.notify();
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(visual.debug_bounds("bot-habit-condition").is_some());
    s.manager.read_with(visual, |manager, _| {
        let condition = manager.habits[0].only_when_changed.as_ref().unwrap();
        assert_eq!(condition.checks, 4);
        assert_eq!(condition.skipped, 2);
        assert_eq!(condition.attempts, 0);
        assert_eq!(condition.baseline, baseline);
        assert!(condition.last_error.as_ref().unwrap().contains("symlink"));
    });
    assert_eq!(
        locked(&s.store).unwrap().sessions().unwrap().len(),
        sessions
    );
    assert_eq!(
        std::fs::read_to_string(outside.path().join("status.txt")).unwrap(),
        "Do not read this external signal"
    );
}

#[test]
fn a_slow_condition_file_read_does_not_hold_the_shared_store() {
    use std::{io::Write, os::unix::ffi::OsStrExt, sync::mpsc, time::Duration};
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    s.manager
        .update(cx, |manager, _| manager.scheduler.busy = true);
    let habit = Habit::new(
        "Review".into(),
        "Review changes".into(),
        habits::Schedule::default(),
        vorkspace_core::time::now_ms(),
    )
    .unwrap();
    habits::add(&s.root, &s.id, habit.clone()).unwrap();
    let path = s.root.join(&s.id).join("habits.json");
    let original = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: name is a live NUL-terminated path inside this owned fixture.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (opened, reading) = mpsc::sync_channel(0);
    let (release, wait) = mpsc::channel();
    let fifo = path.clone();
    let writer = std::thread::spawn(move || {
        let mut writer = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
        opened.send(()).unwrap();
        wait.recv().unwrap();
        writer.write_all(b"invalid fixture JSON").unwrap();
    });
    let store = s.store.clone();
    let root = s.root.clone();
    let bot = s.id.clone();
    let id = habit.id;
    let saving = std::thread::spawn(move || {
        super::super::habit_settings::save_file_condition(&store, &root, &bot, &id, None)
    });
    reading
        .recv_timeout(Duration::from_secs(3))
        .expect("condition save reached its file read");
    let store_available = s.store.try_lock().is_ok();
    release.send(()).unwrap();
    writer.join().unwrap();
    let saved = saving.join().unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, original).unwrap();
    assert!(
        store_available,
        "condition file IO must not retain the shared Store guard"
    );
    assert!(saved.unwrap_err().contains("Cannot read habits"));
}
