use super::*;

#[test]
fn restoring_a_saved_layout_keeps_all_projects_and_follows_the_active_session() {
    let saved = serde_json::json!({
        "projects": ["/work/atlas", "/work/other"],
        "project": "/work/other",
        "tabs": [42, 45],
        "active": 42,
    });
    let sessions = [(42, "/work/atlas".into()), (45, "/work/other".into())];
    let restored = Workspace::restore(Some(&saved.to_string()), &sessions, "/work/other");
    assert_eq!(restored.projects, ["/work/atlas", "/work/other"]);
    assert_eq!(restored.active, Some(42));
    assert_eq!(restored.project, "/work/atlas");
    assert_eq!(restored.tabs, [42, 45]);
}

#[test]
fn archived_project_is_not_reopened_by_active_session() {
    let saved = serde_json::json!({
        "projects": ["/work/old", "/work/other"], "project": "/work/old", "active": 42,
        "tabs": [42], "project_archive": {"/work/old": true}
    })
    .to_string();
    let mut state = Workspace::restore(Some(&saved), &[(42, "/work/old".into())], "/work/old");
    assert_eq!(state.project, "/work/other");
    assert!(!state.projects.contains(&"/work/old".into()));
    assert!(state.tabs.contains(&42));
    state.add_project("/work/old/");
    let saved = serde_json::to_string(&state).unwrap();
    let state = Workspace::restore(Some(&saved), &[(42, "/work/old".into())], "/work/other");
    assert!(state.is_project_available("/work/old"));
    assert!(
        state
            .projects
            .iter()
            .any(|p| vorkspace_core::files::path_key(p) == "/work/old")
    );
}

#[test]
fn deleted_project_stays_hidden_until_explicit_reopen() {
    let mut state = Workspace::default();
    state.add_project("/keep");
    state.project = "/keep".into();
    state.deleted_projects.insert("/gone".into());
    state.add_project("/gone/");
    assert!(!state.projects.contains(&"/gone/".into()));
    let saved = serde_json::to_string(&state).unwrap();
    let mut state = Workspace::restore(Some(&saved), &[], "/keep");
    state.restore_project("/gone/");
    assert!(state.projects.contains(&"/gone/".into()));
    assert!(!state.deleted_projects.contains("/gone"));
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
    assert!(h.forward.is_empty());
    for id in 5..100 {
        h.record(id);
    }
    assert_eq!(h.back.len(), 50);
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
    assert_eq!(s.projects, vec!["/work/b"]);
    let s = Workspace::restore(Some("{}"), &[(1, "/work/a".into())], "/work/a");
    assert!(s.tabs.is_empty());
}
