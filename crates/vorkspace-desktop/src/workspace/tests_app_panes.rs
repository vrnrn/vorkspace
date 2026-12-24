use super::*;

#[test]
fn app_and_file_panes_share_negative_ids_and_keep_resource_identity() {
    let mut workspace = Workspace::default();
    workspace.file_owners.insert(-1, 17);
    let search = workspace.app_pane(AppPane::Search).unwrap();
    assert_eq!(search, -2);
    let document = AppPane::BotDocument {
        bot: "bot-a".into(),
        document: "doc-a".into(),
    };
    let document_id = workspace.app_pane(document.clone()).unwrap();
    assert_eq!(workspace.app_pane(document), Some(document_id));
    assert_ne!(
        workspace.app_pane(AppPane::BotDocument {
            bot: "bot-a".into(),
            document: "doc-b".into(),
        },),
        Some(document_id)
    );
    let file_pane = workspace.fresh_pane_id().unwrap();
    assert!(file_pane < *workspace.app_panes.keys().min().unwrap());
    workspace.file_owners.insert(file_pane, 17);
    assert!(workspace.fresh_pane_id().unwrap() < file_pane);
}

#[test]
fn mixed_session_search_bot_and_document_layout_survives_restore() {
    let mut workspace = Workspace {
        project: "/work".into(),
        ..Default::default()
    };
    workspace.open(17);
    let search = workspace.app_pane(AppPane::Search).unwrap();
    let bot = workspace.app_pane(AppPane::Bot("bot-a".into())).unwrap();
    let document = workspace
        .app_pane(AppPane::BotDocument {
            bot: "bot-a".into(),
            document: "doc-a".into(),
        })
        .unwrap();
    workspace.split(search, SplitDir::Right);
    workspace.split(bot, SplitDir::Down);
    workspace.split(document, SplitDir::Down);
    let leaves = workspace.layout(17).leaf_ids();
    assert_eq!(leaves.len(), 4);
    assert!(leaves.contains(&17));
    assert!(leaves.contains(&search));
    assert!(leaves.contains(&bot));
    assert!(leaves.contains(&document));
    workspace.scope_focus.insert("/work".into(), 17);
    workspace.scope_focus.insert("stale".into(), -999);
    workspace.split(-790, SplitDir::Down);
    workspace.open(document);
    let saved = serde_json::to_string(&workspace).unwrap();
    let mut restored = Workspace::restore(Some(&saved), &[(17, "/work".into())], "/work");
    assert_eq!(restored.tabs, [17]);
    assert_eq!(restored.layout(17).leaf_ids(), leaves);
    assert_eq!(restored.active, Some(document));
    assert_eq!(restored.tab_focus(17), document);
    assert_eq!(restored.scope_focus["/work"], 17);
    assert!(!restored.scope_focus.contains_key("stale"));
    assert!(!restored.app_panes.contains_key(&-790));
    assert!(restored.session_for_pane(search).is_none());
    assert_eq!(restored.session_for_pane(17), Some(17));

    assert!(restored.close_pane(search));
    restored.detach(bot, 0);
    assert_eq!(restored.tab_of(bot), Some(bot));
    assert_eq!(restored.tab_of(document), Some(17));
    assert_eq!(restored.active, Some(bot));
    restored.tabs.swap(0, 1);
    assert_eq!(restored.tabs, [17, bot]);
    let saved = serde_json::to_string(&restored).unwrap();
    let mut reopened = Workspace::restore(Some(&saved), &[(17, "/work".into())], "/work");
    assert_eq!(reopened.tabs, [17, bot]);
    assert_eq!(reopened.active, Some(bot));
    assert_eq!(reopened.tab_of(document), Some(17));
    assert_eq!(reopened.tab_of(search), None);
    reopened.close(bot);
    assert_eq!(reopened.active, Some(document));
    assert!(reopened.app_panes.contains_key(&bot));
}

#[test]
fn file_panes_from_two_bots_and_an_unowned_file_have_distinct_ids() {
    let mut workspace = Workspace::default();
    let mut bot_files = |bot: &str| {
        workspace
            .app_pane(AppPane::Files {
                project: "/work".into(),
                bot: Some(bot.into()),
            })
            .unwrap()
    };
    let first = bot_files("first");
    let second = bot_files("second");
    assert_ne!(first, second);
    assert_eq!(bot_files("first"), first);
    let unowned = workspace
        .app_pane(AppPane::Files {
            project: "/work".into(),
            bot: None,
        })
        .unwrap();
    assert_ne!(unowned, first);
    assert_ne!(unowned, second);
    assert_eq!(workspace.app_panes[&unowned].file_bot(), None);
}

#[test]
fn missing_panes_are_pruned_from_saved_tabs_and_splits() {
    let mut state = Workspace::default();
    state.add_project("/work");
    state.project = "/work".into();
    let search = state.app_pane(AppPane::Search).unwrap();
    let split = -8;
    let standalone = -9;
    state.open(split);
    state.split(12, SplitDir::Right);
    state.split(search, SplitDir::Down);
    state.open(standalone);
    state.open(split);
    state.scope_focus.insert("/work".into(), split);

    let saved = serde_json::to_string(&state).unwrap();
    let restored = Workspace::restore(Some(&saved), &[(12, "/work".into())], "/work");
    assert_eq!(restored.tabs, [12]);
    assert_eq!(restored.layout(12).leaf_ids(), [12, search]);
    assert_eq!(restored.scope_focus["/work"], 12);
    assert_eq!(restored.active, Some(12));
}
