use super::*;

#[test]
fn unread_outcomes_round_trip_independently_of_window_flags() {
    use vorkspace_ui::session_mark::Completion;

    let sessions = [(41, "/work".to_owned()), (42, "/work".to_owned())];
    let saved = serde_json::json!({
        "project": "/work", "tabs": [41, 42], "active": 42,
        "preferences": { "profile_name": "Riley" },
        "unseen_finished": { "41": true, "42": false }
    });
    let mut state = Workspace::restore(Some(&saved.to_string()), &sessions, "/work");
    assert_eq!(state.tabs, [41, 42]);
    assert_eq!(state.active, Some(42));
    assert_eq!(state.preferences.profile_name, "Riley");
    assert!(state.unread_outcomes.is_empty());

    state.unread_outcomes.insert(41, Completion::Unconfirmed);
    let saved = serde_json::to_string(&state).unwrap();
    let mut restored = Workspace::restore(Some(&saved), &sessions, "/work");
    assert_eq!(restored.unread_outcomes, state.unread_outcomes);
    restored.unread_outcomes.remove(&41);
    let read = serde_json::to_value(restored).unwrap();
    assert!(read.get("unread_outcomes").is_none());
}

#[test]
fn file_explorer_visibility_is_local_to_the_open_window() {
    let mut state = Workspace::restore(None, &[], "/work");
    assert!(!state.sidebar_visible);
    assert!(state.project_rail_open);
    assert!(state.task_panel_open);

    state.sidebar_visible = true;
    state.project_rail_open = false;
    state.task_panel_open = false;
    state.right_panel_width = 340.;
    let mut saved = serde_json::to_value(&state).unwrap();
    assert!(saved.get("sidebar_visible").is_none());
    saved["sidebar_visible"] = true.into();
    let restored = Workspace::restore(Some(&saved.to_string()), &[], "/work");
    assert!(!restored.sidebar_visible);
    assert!(!restored.project_rail_open);
    assert!(!restored.task_panel_open);
    assert_eq!(restored.right_panel_width, 340.);
}

#[test]
fn navigation_prunes_closed_tabs_and_a_new_visit_discards_forward() {
    let mut h = VisitHistory::default();
    h.record(1);
    h.record(2);
    h.record(3);
    assert_eq!(h.step(-1), Some(2));
    h.prune(&[1, 3], Some(3));
    assert_eq!(h.step(-1), Some(1));
    assert_eq!(h.step(1), Some(3));
    h.step(-1);
    h.record(4);
    assert_eq!(h.step(1), None);
    for id in 5..100 {
        h.record(id);
    }
    for id in (49..99).rev() {
        assert_eq!(h.step(-1), Some(id));
    }
    assert_eq!(h.step(-1), None);
}
#[test]
fn close_and_reopen_keep_session_identity() {
    let mut s = Workspace::default();
    s.open(1);
    s.open(2);
    s.open(3);
    s.open(2);
    assert_eq!(s.tabs, vec![1, 2, 3]);
    s.close(1);
    assert_eq!(s.active, Some(2));
    s.close(2);
    assert_eq!(s.active, Some(3));
    s.open(2);
    s.open(3);
    assert_eq!(s.active, Some(3));
    s.close(3);
    s.close(2);
    assert_eq!(s.active, None);
    s.open(1);
    assert_eq!(s.tabs, vec![1]);
}
#[test]
fn split_tabs_place_detach_and_close_panes_without_losing_sessions() {
    let mut s = Workspace::default();
    s.open(1);
    s.open(2);
    s.open(1);
    s.split(3, SplitDir::Right);
    assert_eq!(s.tabs, [1, 2]);
    assert_eq!(s.layout(1).leaf_ids(), [1, 3]);
    assert_eq!((s.active, s.active_tab()), (Some(3), Some(1)));
    // Another tab's session joins this one; its old tab closes.
    s.place(2, 1, Edge::Bottom);
    assert_eq!(s.tabs, [1]);
    assert_eq!(s.layout(1).leaf_ids(), [1, 2, 3]);
    assert_eq!(s.open_sessions(), [1, 2, 3]);
    // Closing the key pane rekeys the tab and keeps its place.
    s.open(4);
    s.open(1);
    assert!(s.close_pane(1));
    assert_eq!(s.tabs, [2, 4]);
    assert_eq!(s.active, Some(2));
    assert_eq!(s.tab_focus(2), 2);
    s.open(3);
    s.open(s.tab_focus(4));
    assert_eq!(s.active, Some(4));
    s.open(s.tab_focus(2));
    assert_eq!(s.active, Some(3));
    // A pane dragged to the strip becomes a tab where it was dropped.
    s.detach(3, 0);
    assert_eq!(s.tabs, [3, 2, 4]);
    assert!(!s.layouts.contains_key(&2));
    assert!(!s.close_pane(3));
    // A whole tab dropped on a pane moves in intact.
    s.split(5, SplitDir::Down);
    s.place_tab(3, 4, Edge::Left);
    assert_eq!(s.tabs, [2, 4]);
    assert_eq!(s.layout(4).leaf_ids(), [3, 5, 4]);
    assert_eq!(s.active, Some(5));
    s.close(5);
    assert_eq!(s.tabs, [2]);
    assert_eq!(s.active, Some(2));
}
#[test]
fn restore_keeps_split_tabs_and_prunes_their_missing_panes() {
    let mut s = Workspace::default();
    s.open(1);
    s.split(2, SplitDir::Right);
    s.split(3, SplitDir::Down);
    s.open(9);
    s.open(2);
    let json = serde_json::to_string(&s).unwrap();
    let sessions: Vec<_> = [2, 3].iter().map(|id| (*id, "/w".into())).collect();
    let s = Workspace::restore(Some(&json), &sessions, "/w");
    assert_eq!(s.tabs, [2]);
    assert_eq!(s.layout(2).leaf_ids(), [2, 3]);
    assert_eq!(s.active, Some(2));
    assert_eq!(s.tab_focus(2), 2);

    // The focused pane is gone but its split survives alongside another tab.
    let sessions: Vec<_> = [1, 3, 9].iter().map(|id| (*id, "/w".into())).collect();
    let restored = Workspace::restore(Some(&json), &sessions, "/w");
    assert_eq!(restored.tabs, [1, 9]);
    assert_eq!(restored.active, Some(1));
    assert_eq!(restored.layout(1).leaf_ids(), [1, 3]);
}
#[test]
fn restore_keeps_project_selection_and_prunes_stale_project_focus() {
    let sessions = vec![(3, "/b".into()), (2, "/a".into()), (1, "/a".into())];
    let mut state = Workspace::default();
    state.add_project("/a");
    state.add_project("/b");
    for id in [1, 2, 3] {
        state.open(id);
    }
    state.project = "/a".into();
    state.active = Some(99);
    state.project_focus.insert("/a".into(), 1);
    state.project_focus.insert("/b".into(), 99);
    let json = serde_json::to_string(&state).unwrap();
    let restored = Workspace::restore(Some(&json), &sessions, "/b");
    assert_eq!(restored.active, Some(1));
    assert_eq!(restored.project, "/a");
    assert!(!restored.project_focus.contains_key("/b"));
    state.active = Some(3);
    let json = serde_json::to_string(&state).unwrap();
    let restored = Workspace::restore(Some(&json), &sessions, "/a");
    assert_eq!(restored.projects, ["/a", "/b"]);
    assert_eq!(restored.tabs, [1, 2, 3]);
    assert_eq!(restored.active, Some(3));
    assert_eq!(restored.project, "/b");
    let fresh = Workspace::restore(None, &sessions, "/a");
    assert_eq!(fresh.active, Some(2));
    assert_eq!(fresh.project, "/a");
}
#[test]
fn restore_prunes_stale_tabs_and_preserves_an_intentionally_empty_workspace() {
    let mut s = Workspace::default();
    s.open(1);
    s.open(8);
    s.tabs.push(1);
    let json = serde_json::to_string(&s).unwrap();
    let s = Workspace::restore(Some(&json), &[(1, "/work/a".into())], "/work/b");
    assert_eq!(s.tabs, vec![1]);
    assert_eq!(s.active, None);
    assert_eq!(s.project, "/work/b");
    assert!(s.projects.is_empty(), "a working folder is not a grant");
    let s = Workspace::restore(Some("{}"), &[(1, "/work/a".into())], "/work/a");
    assert!(s.tabs.is_empty());
}

#[test]
fn withdrawing_a_folder_keeps_session_history_and_only_closes_its_own_files() {
    use crate::file_tools::file_pane::{FilePaneState, FileTab};
    let mut workspace = Workspace::default();
    workspace.apply_filesystem(&["/first".into(), "/second".into()]);
    workspace.open(10);
    let standalone = workspace
        .app_pane(AppPane::Files {
            project: "/first".into(),
            bot: None,
        })
        .unwrap();
    workspace.split(standalone, SplitDir::Right);
    let file = |cwd: &str, path: &str| FileTab {
        cwd: cwd.into(),
        path: path.into(),
    };
    workspace.file_panes.insert(
        standalone,
        FilePaneState {
            tabs: vec![
                file("/first", "a"),
                file("/second", "b"),
                file("/second", "c"),
            ],
            active: 2,
            ..Default::default()
        },
    );
    workspace.file_panes.insert(
        10,
        FilePaneState {
            tabs: vec![file("/first", "private")],
            ..Default::default()
        },
    );
    assert!(workspace.apply_filesystem(&["/second".into()]));
    assert_eq!(workspace.project, "/second");
    assert!(!workspace.shared_folder("/second-old"));
    assert!(!workspace.shared_folder("/second/../first"));
    assert!(!workspace.file_panes.contains_key(&10));
    let kept = &workspace.file_panes[&standalone];
    assert_eq!(kept.tabs, [file("/second", "b"), file("/second", "c")]);
    assert_eq!(kept.active, 1);
    assert_eq!(
        workspace.app_panes[&standalone].layout_project(),
        Some("/second")
    );
    assert_eq!(workspace.layout(10).leaf_ids(), [10, standalone]);
    assert!(workspace.apply_filesystem(&[]));
    assert!(workspace.file_panes.is_empty());
    assert!(!workspace.app_panes.contains_key(&standalone));
    assert_eq!(workspace.tabs, [10]);
    assert!(!workspace.shared_folder("/first"));
}
