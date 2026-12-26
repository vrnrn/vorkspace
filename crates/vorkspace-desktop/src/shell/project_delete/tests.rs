use super::*;
use vorkspace_core::store::Store;
#[test]
fn dropping_delete_lease_releases_admission() {
    let store = std::sync::Arc::new(std::sync::Mutex::new(
        Store::test(std::path::Path::new(":memory:")).unwrap(),
    ));
    locked(&store)
        .unwrap()
        .begin_project_deletion("/project")
        .unwrap();
    let lease = ProjectDeleteLease {
        store: store.clone(),
        path: "/project".into(),
    };
    assert!(locked(&store).unwrap().create("codex", "/project").is_err());
    drop(lease);
    assert!(locked(&store).unwrap().create("codex", "/project").is_ok());
}

#[test]
fn delete_exact_sessions_preserves_folder_and_other_projects() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let file = project.join("important.txt");
    std::fs::write(&file, "keep").unwrap();
    let path = project.to_str().unwrap();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let a = store.create("codex", path).unwrap();
    let other = store.create("codex", "/other").unwrap();
    store.delete_project(path, &[a.id], "updated").unwrap();
    assert_eq!(store.ui_state().unwrap().as_deref(), Some("updated"));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
    assert_eq!(
        store
            .sessions()
            .unwrap()
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        vec![other.id]
    );
}
#[test]
fn changed_conversation_set_refuses_deletion() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let a = store.create("codex", "/project").unwrap();
    let b = store.create("codex", "/project").unwrap();
    assert!(
        store
            .delete_project("/project", &[a.id], "updated")
            .unwrap_err()
            .contains("changed")
    );
    assert_eq!(store.sessions().unwrap().len(), 2);
    assert!(store.sessions().unwrap().iter().any(|s| s.id == b.id));
}
#[test]
fn bot_folders_and_conversation_owners_block_project_deletion() {
    let mut roster = vorkspace_core::bot::Roster::default();
    let mut bot = vorkspace_core::bot::Bot::default();
    bot.projects.push("/project".into());
    bot.session_id = Some(7);
    roster.bots.push(bot);
    assert!(check_bots(&roster, "/other", &[3]).is_ok());
    assert!(check_bots(&roster, "/project", &[3]).is_err());
    assert!(check_bots(&roster, "/other", &[7]).is_err());
}
#[test]
fn symlink_alias_to_project_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&project, &alias).unwrap();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    store.create("codex", alias.to_str().unwrap()).unwrap();
    assert!(
        store
            .delete_project(project.to_str().unwrap(), &[], "updated")
            .is_err()
    );
}
#[test]
fn delete_requires_confirmation_and_cancel_keeps_project() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.workspace.add_project("/tmp/delete-empty-fixture");
            shell.confirm_delete_project("/tmp/delete-empty-fixture".into(), w, cx);
        })
        .unwrap();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert!(
                shell
                    .workspace
                    .projects
                    .iter()
                    .any(|p| p == "/tmp/delete-empty-fixture")
            )
        })
        .unwrap();
}
#[test]
fn confirmed_empty_project_removal_survives_workspace_restore() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().to_string_lossy().to_string();
    let (window, _, _) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.workspace.add_project(&project);
            shell.confirm_delete_project(project.clone(), w, cx);
        })
        .unwrap();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert!(
                !shell.workspace.projects.iter().any(|p| p == &project),
                "{:?}",
                shell.error
            );
            let saved = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let restored = Workspace::restore(Some(&saved), &[], "/work/vorkspace");
            assert!(!restored.projects.iter().any(|p| p == &project));
        })
        .unwrap();
}
#[test]
fn failed_project_delete_does_not_close_a_split() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = crate::shell::tests::window(cx);
    let project = "/work/another-project";
    let bot = window
        .update(cx, |shell, w, cx| {
            shell.workspace.add_project(project);
            shell.workspace.add_project("/work/vorkspace");
            shell.workspace.open(a);
            let bot = shell
                .workspace
                .app_pane(crate::workspace::AppPane::Bot("review".into()))
                .unwrap();
            shell
                .workspace
                .split(bot, vorkspace_model::pane_layout::SplitDir::Right);
            shell.workspace.active = Some(b);
            shell.confirm_delete_project(project.into(), w, cx);
            // Simulate a second owner adding a conversation behind the prompt.
            locked(&shell.store)
                .unwrap()
                .create("codex", project)
                .unwrap();
            bot
        })
        .unwrap();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert!(
                shell
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("changed")),
                "{:?}",
                shell.error
            );
            assert_eq!(shell.workspace.active, Some(b));
            assert!(shell.workspace.tab_of(a).is_some());
            assert_eq!(shell.workspace.tab_of(bot), shell.workspace.tab_of(a));
            assert!(shell.workspace.has_project(project));
        })
        .unwrap();
}

#[test]
fn removing_project_preserves_an_unrelated_split_leaf() {
    let mut state = Workspace::default();
    state.add_project("/a");
    state.add_project("/b");
    state.project = "/a".into();
    state.open(11);
    let pane = state
        .app_pane(crate::workspace::AppPane::Bot("review".into()))
        .unwrap();
    state.split(pane, vorkspace_model::pane_layout::SplitDir::Right);
    state.remove_project("/a", &[11]);
    assert_eq!(state.project, "/b");
    assert_eq!(state.tabs, [pane]);
    assert_eq!(state.active, Some(pane));
    assert!(!state.layout(pane).is_split());
}

#[test]
fn nested_projects_are_kept_separate() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let nested = store.create("codex", "/project/sub").unwrap();
    assert!(session_ids("/project", &[nested]).is_err());
}

#[test]
fn a_project_taken_off_the_list_keeps_its_conversations_until_it_is_opened_again() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, w, cx| {
            let project = shell.session_metadata(a, cx).summary.cwd.clone();
            shell.workspace.add_project("/work/another-project");
            shell.open(a, w, cx);
            shell.remove_project(project.clone(), w, cx);
            assert_eq!(shell.error, None);
            assert!(!shell.workspace.has_project(&project));
            assert_ne!(shell.workspace.project, project);
            assert!(shell.workspace.tab_of(a).is_none());
            assert!(shell.has_session(a, cx));
            assert!(
                locked(&shell.store)
                    .unwrap()
                    .sessions()
                    .unwrap()
                    .iter()
                    .any(|session| session.id == a)
            );
            shell.workspace.restore_project(&project);
            shell.open_project_from_user(project.clone(), w, cx);
            assert!(shell.workspace.has_project(&project));
        })
        .unwrap();
    assert!(
        !cx.has_pending_prompt(),
        "nothing is lost, so nothing is asked"
    );
}
