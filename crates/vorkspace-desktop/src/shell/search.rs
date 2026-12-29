use super::*;
use crate::search::{Event, SearchView, Sources};
use vorkspace_core::search::{Scope, Target};

pub(super) struct Open {
    project: String,
    cwd: String,
    bot: Option<String>,
    return_tab: Option<i64>,
    pub(super) view: Entity<SearchView>,
    _events: Subscription,
}

enum SearchRequest {
    Global,
    // Only an explicit workspace layout request places Search in a pane.
    Placed,
    Files { cwd: String, bot: Option<String> },
    Restore,
}

impl Shell {
    pub(super) fn leave_app_search(&mut self, cx: &mut Context<Self>) {
        if let Some(search) = self.pages.search.take() {
            let view = search.view.read(cx);
            self.pages.saved_search = Some(view.draft(cx));
            self.pages.saved_file_filters = view.file_filters(cx);
            self.pages.parked_search = Some(search);
        }
    }
    pub(super) fn close_app_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.active.is_some() {
            self.close_app_resource(crate::workspace::AppPane::Search, window, cx);
            return;
        }
        let previous = self.pages.search.as_ref().and_then(|s| s.return_tab);
        self.leave_app_search(cx);
        if let Some(tab) = previous.filter(|id| self.workspace.tabs.contains(id)) {
            self.open_title_tab(&tab, window, cx);
        }
        if self.workspace.active.is_none() {
            self.show_home(window, cx);
        }
    }

    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(SearchRequest::Global, window, cx);
    }

    pub(super) fn open_app_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(SearchRequest::Placed, window, cx);
    }

    pub(super) fn restore_app_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(SearchRequest::Restore, window, cx);
    }

    pub(super) fn search_available(&self, search: &Open, project: &str, cx: &App) -> bool {
        vorkspace_core::files::path_key(&search.project) == vorkspace_core::files::path_key(project)
            && self.search_scope_available(&search.cwd, search.bot.as_deref(), cx)
    }

    fn search_scope_available(&self, cwd: &str, bot: Option<&str>, cx: &App) -> bool {
        (cwd.is_empty() || self.workspace.shared_folder(cwd))
            && bot.is_none_or(|id| {
                self.app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .committed()
                    .and_then(|roster| roster.get(id))
                    .is_some_and(|bot| bot.works_on(cwd))
            })
    }

    pub(super) fn open_project_file_search(
        &mut self,
        selected: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::workspace::AppPane;
        if self.pages.settings.is_some() {
            return;
        }
        let active = self
            .workspace
            .active
            .and_then(|id| self.workspace.app_panes.get(&id));
        let (cwd, bot) = match (selected, active) {
            (Some(project), _) => (project.to_owned(), None),
            (None, current)
                if matches!(current, Some(AppPane::Search)) || self.pages.search.is_some() =>
            {
                self.pages
                    .search
                    .as_ref()
                    .or(self.pages.parked_search.as_ref())
                    .filter(|search| {
                        self.search_scope_available(&search.cwd, search.bot.as_deref(), cx)
                    })
                    .map_or_else(
                        || (self.focused_folder(cx).to_owned(), None),
                        |search| (search.cwd.clone(), search.bot.clone()),
                    )
            }
            (
                None,
                Some(
                    AppPane::Bot(bot)
                    | AppPane::BotDocument { bot, .. }
                    | AppPane::Files { bot: Some(bot), .. },
                ),
            ) => {
                let assigned = self
                    .app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .committed()
                    .and_then(|roster| roster.get(bot));
                let focused = self.focused_folder(cx);
                let cwd = assigned
                    .and_then(|bot| {
                        bot.projects
                            .iter()
                            .find(|path| {
                                vorkspace_core::files::path_key(path)
                                    == vorkspace_core::files::path_key(focused)
                            })
                            .or_else(|| bot.projects.first())
                    })
                    .cloned()
                    .unwrap_or_default();
                (cwd, Some(bot.clone()))
            }
            (None, _) => (self.focused_folder(cx).to_owned(), None),
        };
        if cwd.is_empty() || !self.workspace.shared_folder(&cwd) {
            self.open_settings(crate::settings::Section::Filesystem, window, cx);
            return;
        }
        self.open_search(SearchRequest::Files { cwd, bot }, window, cx);
    }

    fn open_search(&mut self, request: SearchRequest, window: &mut Window, cx: &mut Context<Self>) {
        let placed = matches!(request, SearchRequest::Placed | SearchRequest::Restore);
        let return_tab = self
            .workspace
            .active_tab()
            .or_else(|| self.pages.search.as_ref().and_then(|s| s.return_tab));
        if placed {
            self.prepare_app_view(
                self.app_pane_id(&crate::workspace::AppPane::Search),
                window,
                cx,
            );
        } else {
            self.prepare_static_page(window, cx);
        }
        let project = self.workspace.project.clone();
        let file_contents = matches!(request, SearchRequest::Files { .. });
        let target = match request {
            SearchRequest::Global | SearchRequest::Placed => Some((project.clone(), None)),
            SearchRequest::Files { cwd, bot } => Some((cwd, bot)),
            SearchRequest::Restore => None,
        };
        if let Some(mut search) = self.pages.parked_search.take() {
            if self.search_available(&search, &project, cx)
                && target.as_ref().is_none_or(|(cwd, bot)| {
                    vorkspace_core::files::path_key(&search.cwd)
                        == vorkspace_core::files::path_key(cwd)
                        && search.bot == *bot
                })
            {
                if file_contents {
                    search
                        .view
                        .update(cx, |view, cx| view.select_scope(Scope::FileContents, cx));
                }
                search.return_tab = return_tab;
                self.pages.search = Some(search);
                if placed {
                    self.admit_app_pane(crate::workspace::AppPane::Search);
                }
                self.finish_navigation(window, cx);
                return;
            }
            search.view.update(cx, |view, cx| view.set_active(None, cx));
        }
        // The file index belongs to its directory and owner. prepare_app_view
        // retained the draft before replacing the view.
        if let Some(bots) = &self.bots {
            bots.update(cx, |m, cx| m.close(cx));
        }
        let draft = self.pages.saved_search.clone();
        let scope = if file_contents {
            Scope::FileContents
        } else {
            draft.as_ref().map_or(Scope::All, |draft| draft.1)
        };
        let (cwd, bot) = target.unwrap_or_else(|| (project.clone(), None));
        let sources = self.search_sources(&cwd, cx);
        let store = self.store.clone();
        let view = cx.new_entity(|cx| SearchView::new(cwd.clone(), store, sources, scope, cx));
        view.update(cx, |view, cx| {
            view.restore_file_filters(self.pages.saved_file_filters.clone(), cx);
            if let Some((query, _)) = draft {
                view.restore_draft((query, scope), cx);
            }
        });
        let source_cwd = cwd.clone();
        let source_bot = bot.clone();
        let events =
            cx.subscribe_in(
                &view,
                window,
                move |this, _, event: &Event, window, cx| match event {
                    Event::Close => this.close_app_search(window, cx),
                    Event::Open { target, query, pin } => {
                        if matches!(target, Target::File { .. })
                            && !this.search_scope_available(&source_cwd, source_bot.as_deref(), cx)
                        {
                            return;
                        }
                        this.leave_app_search(cx);
                        match target {
                            Target::Conversation(id) => {
                                this.open_search_session(*id, None, window, cx)
                            }
                            Target::Message { session, row } => this.open_search_session(
                                *session,
                                Some((*row, query.clone())),
                                window,
                                cx,
                            ),
                            Target::File { path, location } => {
                                let opened = this.open_file_from(
                                    crate::file_tools::file_pane::FileTab {
                                        cwd: source_cwd.clone(),
                                        path: path.clone(),
                                    },
                                    *pin,
                                    source_bot.clone(),
                                    window,
                                    cx,
                                );
                                if let Some((line, column)) = location
                                    && let Some(pane) = opened
                                {
                                    pane.update(cx, |p, cx| {
                                        p.navigate_file(*line as usize, *column as usize, cx)
                                    });
                                }
                            }
                            Target::Project(path) => {
                                this.open_project_from_user(path.clone(), window, cx)
                            }
                        }
                    }
                },
            );
        self.pages.search = Some(Open {
            return_tab,
            project,
            cwd,
            bot,
            view,
            _events: events,
        });
        if placed {
            self.admit_app_pane(crate::workspace::AppPane::Search);
        }
        self.finish_navigation(window, cx);
    }
    fn search_transcript(
        session: &Conversation,
    ) -> Option<vorkui::WeakEntity<crate::transcript::TranscriptView>> {
        session
            .history_loaded()
            .then(|| session.transcript.downgrade())
    }

    fn search_sources(&self, cwd: &str, cx: &App) -> Sources {
        let mut summaries = HashMap::with_capacity(self.directory.ordered().len());
        let mut live = HashMap::new();
        for &id in self.directory.ordered() {
            summaries.insert(id, self.session_metadata(id, cx).summary.clone());
            if let Some(transcript) = self
                .sessions
                .get(&id)
                .and_then(|view| Self::search_transcript(view.read(cx)))
            {
                live.insert(id, transcript);
            }
        }
        if let Some(bots) = &self.bots {
            for view in bots.read(cx).search_conversations() {
                let session = view.read(cx);
                let id = session.summary.id;
                summaries.insert(id, session.summary.clone());
                if let Some(transcript) = Self::search_transcript(session) {
                    live.insert(id, transcript);
                } else {
                    live.remove(&id);
                }
            }
        }
        Sources {
            summaries: summaries.into_values().collect(),
            live,
            projects: self.workspace.projects.clone(),
            recent: self
                .workspace
                .recent_files
                .get(cwd)
                .cloned()
                .unwrap_or_default(),
        }
    }

    pub(super) fn sync_search_visibility(&self, visible: bool, cx: &mut Context<Self>) {
        let visible = visible && self.window.visible;
        let Some(search) = self
            .pages
            .search
            .as_ref()
            .or(self.pages.parked_search.as_ref())
        else {
            return;
        };
        let visible =
            visible && self.search_scope_available(&search.cwd, search.bot.as_deref(), cx);
        if search.view.read(cx).is_visible() == visible {
            return;
        }
        let sources = visible.then(|| self.search_sources(&search.cwd, cx));
        search
            .view
            .update(cx, |view, cx| view.set_active(sources, cx));
    }

    pub(super) fn forget_search_session(&self, id: i64, cx: &mut Context<Self>) {
        if let Some(search) = self
            .pages
            .search
            .as_ref()
            .or(self.pages.parked_search.as_ref())
        {
            search
                .view
                .update(cx, |view, cx| view.forget_session(id, cx));
        }
    }

    pub(super) fn open_search_session(
        &mut self,
        id: i64,
        jump: Option<(usize, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.ensure_session(id, cx) {
            self.open(id, window, cx);
            if self.workspace.active == Some(id)
                && let Some((row, query)) = jump
            {
                view.update(cx, |v, cx| v.reveal_search(row, query, cx));
            }
            return;
        }
        if let Some(bots) = &self.bots
            && bots.update(cx, |m, cx| {
                m.open_search_session(id, jump.clone(), window, cx)
            })
        {
            return;
        }
        let store = self.store.clone();
        let installs = self.app_core.read(cx).session_installs.clone();
        let revision = self.navigation_revision;
        let work = cx.background_executor().spawn(async move {
            installs
                .visible_sessions(&*locked(&store)?)?
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(|| "Conversation no longer exists".to_owned())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.navigation_revision != revision {
                    return;
                }
                match result {
                    Ok(summary) => {
                        if let Some(view) = this.add_loaded(summary, cx) {
                            this.open(id, window, cx);
                            if this.workspace.active == Some(id)
                                && let Some((row, query)) = jump
                            {
                                view.update(cx, |v, cx| v.reveal_search(row, query, cx));
                            }
                        }
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn sync_bot_search(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(search) = self
            .pages
            .search
            .as_ref()
            .or(self.pages.parked_search.as_ref())
        else {
            return;
        };
        if !search.view.read(cx).is_visible() {
            return;
        }
        let Some(view) = self
            .bot_conversations
            .borrow()
            .get(&id)
            .and_then(|weak| weak.upgrade())
        else {
            return;
        };
        let session = view.read(cx);
        let summary = session.summary.clone();
        let transcript = Self::search_transcript(session);
        search
            .view
            .update(cx, |v, cx| v.update_session(summary, transcript, cx));
    }
    pub(super) fn sync_search_session(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(search) = self
            .pages
            .search
            .as_ref()
            .or(self.pages.parked_search.as_ref())
        else {
            return;
        };
        if !search.view.read(cx).is_visible() || !self.directory.ordered().contains(&id) {
            return;
        }
        let summary = self.session_metadata(id, cx).summary.clone();
        let transcript = self
            .sessions
            .get(&id)
            .and_then(|view| Self::search_transcript(view.read(cx)));
        search
            .view
            .update(cx, |v, cx| v.update_session(summary, transcript, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkspace_core::transcript::Row;
    use vorkui::TestAppContext;

    #[test]
    fn parked_search_reconciles_deleted_new_and_renamed_conversations_on_reveal() {
        let cx = &mut vorkui::TestAppContext::new();
        use std::time::Duration;
        use vorkspace_core::search::Scope;

        let project = tempfile::tempdir().unwrap();
        let cwd = project.path().to_string_lossy().into_owned();
        let (window, renamed, _) = crate::shell::tests::window(cx);
        let victim = window
            .update(cx, |shell, w, cx| {
                shell.share(&cwd, cx);
                shell.select_project(cwd.clone(), w, cx);
                let mut summary = {
                    let mut store = locked(&shell.store).unwrap();
                    let mut summary = store.create("codex", &cwd).unwrap();
                    summary.title = "Needle deleted".into();
                    store.title(summary.id, &summary.title).unwrap();
                    store
                        .write_rows(
                            summary.id,
                            0,
                            &[Row {
                                role: "user".into(),
                                text: "needle deleted message".into(),
                                first: true,
                                sent_at: None,
                            }],
                        )
                        .unwrap();
                    summary
                };
                summary.has_messages = true;
                let id = summary.id;
                shell.add(summary, cx);
                shell.sessions[&id].update(cx, |session, cx| session.load(cx));
                id
            })
            .unwrap();
        cx.run_until_parked();
        let (session, pane, view) = window
            .update(cx, |shell, w, cx| {
                let session = shell.workspace.active.unwrap();
                assert!(shell.sessions[&victim].read(cx).history_loaded());
                shell.open_app_search(w, cx);
                let pane = shell.workspace.active.unwrap();
                let view = shell.pages.search.as_ref().unwrap().view.clone();
                view.update(cx, |view, cx| {
                    view.restore_draft(("needle".into(), Scope::Conversations), cx)
                });
                (session, pane, view)
            })
            .unwrap();
        let results = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            view.read_with(cx, |view, _| view.hits().to_vec())
        };
        let before = results(cx);
        assert!(
            before
                .iter()
                .any(|hit| hit.target == Target::Conversation(victim))
        );
        assert!(
            before.iter().any(
                |hit| matches!(hit.target, Target::Message { session, .. } if session == victim)
            )
        );

        let created = window
            .update(cx, |shell, w, cx| {
                shell.open(session, w, cx);
                assert!(shell.pages.search.is_none());
                let summary = {
                    let store = locked(&shell.store).unwrap();
                    let mut summary = store.create("codex", &cwd).unwrap();
                    summary.title = "Needle created while parked".into();
                    store.title(summary.id, &summary.title).unwrap();
                    summary
                };
                let id = summary.id;
                shell.add(summary, cx);
                shell.delete_session(victim, w, cx);
                id
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert!(
                    !locked(&shell.store)
                        .unwrap()
                        .sessions()
                        .unwrap()
                        .iter()
                        .any(|session| session.id == victim)
                );
                assert!(!shell.has_session(victim, cx));
                assert!(
                    view.read(cx)
                        .hits()
                        .iter()
                        .all(|hit| hit.target != Target::Conversation(victim))
                );
                shell.open(pane, w, cx);
                assert_eq!(shell.pages.search.as_ref().unwrap().view, view);
                assert_eq!(
                    view.read(cx).draft(cx),
                    ("needle".into(), Scope::Conversations)
                );
            })
            .unwrap();
        let after = results(cx);
        assert!(
            after
                .iter()
                .any(|hit| hit.target == Target::Conversation(created))
        );
        assert!(
            !after
                .iter()
                .any(|hit| hit.target == Target::Conversation(victim)
                    || matches!(hit.target, Target::Message { session, .. } if session == victim))
        );

        window
            .update(cx, |shell, w, cx| {
                shell.open(session, w, cx);
                shell.delete_session(created, w, cx);
                // A cold rename updates Shell metadata and the Store without
                // a loaded Conversation publishing SessionChanged.
                shell.release_live_session(renamed, cx);
                let title = "Needle renamed while parked";
                shell
                    .directory
                    .edit(renamed, |row| row.summary.title = title.into());
                locked(&shell.store).unwrap().title(renamed, title).unwrap();
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                shell.workspace.place(pane, session, Edge::Right);
                shell.open(session, w, cx);
                assert!(shell.pages.search.is_none());
                assert_eq!(shell.pages.parked_search.as_ref().unwrap().view, view);
                assert_eq!(
                    view.read(cx).draft(cx),
                    ("needle".into(), Scope::Conversations)
                );
            })
            .unwrap();
        let after = results(cx);
        assert!(
            after
                .iter()
                .any(|hit| hit.target == Target::Conversation(renamed)
                    && hit.title == "Needle renamed while parked")
        );
        assert!(
            !after
                .iter()
                .any(|hit| hit.target == Target::Conversation(created))
        );
    }

    #[test]
    fn parked_search_refreshes_same_project_files_and_content_as_a_split() {
        let cx = &mut vorkui::TestAppContext::new();
        use std::{path::Path, time::Duration};
        use vorkspace_core::search::Scope;

        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().to_string_lossy().into_owned();
        for (path, text) in [
            ("needle-before.txt", "original filename"),
            ("needle-delete.txt", "to be deleted"),
            ("contents.txt", "needle before\n"),
        ] {
            std::fs::write(root.path().join(path), text).unwrap();
        }
        let (window, _, _) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.share(&cwd, cx);
                shell.select_project(cwd.clone(), w, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let (session, pane, view) = window
            .update(cx, |shell, w, cx| {
                let session = shell.workspace.active.unwrap();
                shell.open_app_search(w, cx);
                let pane = shell.workspace.active.unwrap();
                let view = shell.pages.search.as_ref().unwrap().view.clone();
                view.update(cx, |view, cx| {
                    view.restore_draft(("needle".into(), Scope::Files), cx)
                });
                (session, pane, view)
            })
            .unwrap();
        let results = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            view.read_with(cx, |view, _| {
                let mut files = view
                    .hits()
                    .iter()
                    .filter_map(|hit| {
                        let Target::File { path, location } = &hit.target else {
                            return None;
                        };
                        Some((
                            Path::new(path)
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .into_owned(),
                            *location,
                        ))
                    })
                    .collect::<Vec<_>>();
                files.sort();
                files
            })
        };
        assert_eq!(
            results(cx),
            [
                ("contents.txt".into(), Some((1, 1))),
                ("needle-before.txt".into(), None),
                ("needle-delete.txt".into(), None),
            ]
        );
        window
            .update(cx, |shell, w, cx| {
                shell.open(session, w, cx);
                assert!(shell.pages.search.is_none());
                assert_eq!(shell.pages.parked_search.as_ref().unwrap().view, view);
            })
            .unwrap();
        std::fs::rename(
            root.path().join("needle-before.txt"),
            root.path().join("needle-renamed.txt"),
        )
        .unwrap();
        std::fs::remove_file(root.path().join("needle-delete.txt")).unwrap();
        std::fs::write(root.path().join("needle-created.txt"), "new file").unwrap();
        std::fs::write(
            root.path().join("contents.txt"),
            "no match here\nneedle after\n",
        )
        .unwrap();

        window
            .update(cx, |shell, w, cx| {
                // A prepared Search sibling becomes visible without an explicit
                // open_app_search call, and keeps the same view and query.
                shell.workspace.place(pane, session, Edge::Right);
                shell.open(session, w, cx);
                assert_eq!(shell.workspace.layout(session).leaf_ids(), [session, pane]);
                assert!(shell.pages.search.is_none());
                assert_eq!(shell.pages.parked_search.as_ref().unwrap().view, view);
                assert_eq!(view.read(cx).draft(cx), ("needle".into(), Scope::Files));
            })
            .unwrap();
        assert_eq!(
            results(cx),
            [
                ("contents.txt".into(), Some((2, 1))),
                ("needle-created.txt".into(), None),
                ("needle-renamed.txt".into(), None),
            ]
        );
    }

    #[test]
    fn parked_search_rebuilds_for_a_new_project_and_opens_its_own_file() {
        let cx = &mut vorkui::TestAppContext::new();
        vorkspace_ui::clock::use_test_clock(cx);
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        for (root, text) in [(a.path(), "Project A"), (b.path(), "Project B")] {
            std::fs::write(root.join("same.txt"), text).unwrap();
        }
        let b_project = b.path().to_string_lossy().into_owned();
        let (window, _, _) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.share(&a.path().to_string_lossy(), cx);
                shell.share(&b_project, cx);
                shell.select_project(a.path().to_string_lossy().into_owned(), w, cx);
                shell.open_app_search(w, cx);
                let first = shell.pages.search.as_ref().unwrap().view.clone();
                first.update(cx, |view, cx| {
                    view.restore_draft(("same".into(), vorkspace_core::search::Scope::Files), cx)
                });
                shell.select_project(b_project.clone(), w, cx);
                shell.open_app_search(w, cx);
                let search = shell.pages.search.as_ref().unwrap();
                assert_ne!(search.view, first);
                assert_eq!(search.cwd, b_project);
                assert_eq!(search.view.read(cx).draft(cx).0, "same");
                search.view.update(cx, |_, cx| {
                    cx.emit(Event::Open {
                        target: Target::File {
                            path: "same.txt".into(),
                            location: None,
                        },
                        query: "same".into(),
                        pin: true,
                    })
                });
            })
            .unwrap();
        cx.run_until_parked();
        let (pane, file_pane) = window
            .update(cx, |shell, w, cx| {
                let pane = shell.workspace.active.unwrap();
                let file_pane = shell.active_file_pane(cx).unwrap();
                assert_eq!(
                    file_pane.read(cx).state.tabs,
                    [crate::file_tools::file_pane::FileTab {
                        cwd: b_project.clone(),
                        path: "same.txt".into(),
                    }]
                );
                let editor = file_pane.read(cx).active_editor().unwrap();
                assert_eq!(
                    editor.read(cx).path,
                    b.path().join("same.txt").to_string_lossy()
                );
                assert_eq!(editor.read(cx).input.read(cx).content, "Project B");
                shell.select_project(a.path().to_string_lossy().into_owned(), w, cx);
                assert_eq!(shell.workspace.project, a.path().to_string_lossy());
                assert!(shell.visible_tabs(cx).contains(&pane));
                shell.open(pane, w, cx);
                assert_eq!(shell.workspace.project, b_project);
                assert_eq!(shell.active_file_pane(cx), Some(file_pane.clone()));
                (pane, file_pane)
            })
            .unwrap();
        cx.run_until_parked();
        let (store, summaries, saved) = window
            .update(cx, |shell, _, _| {
                let store = locked(&shell.store).unwrap();
                (
                    shell.store.clone(),
                    store.sessions().unwrap(),
                    store.ui_state().unwrap(),
                )
            })
            .unwrap();
        let restored = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| Shell::new(store, summaries, b_project.clone(), saved, cx))
            })
            .unwrap()
        });
        cx.run_until_parked();
        restored
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.workspace.active, Some(pane));
                assert_eq!(shell.workspace.project, b_project);
                let reopened = shell.active_file_pane(cx).unwrap();
                assert_ne!(reopened, file_pane);
                let editor = reopened.read(cx).active_editor().unwrap();
                assert_eq!(
                    editor.read(cx).path,
                    b.path().join("same.txt").to_string_lossy()
                );
                assert_eq!(editor.read(cx).input.read(cx).content, "Project B");
            })
            .unwrap();
    }

    #[test]
    fn scoped_file_search_reuses_previews_and_opens_the_match_location() {
        let cx = &mut vorkui::TestAppContext::new();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().to_string_lossy().into_owned();
        for file in ["first.txt", "second.txt", "third.txt"] {
            std::fs::write(project.path().join(file), "skip\né Needle\n").unwrap();
        }
        let (window, _, _) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.share(&root, cx);
                shell.select_project(root.clone(), w, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let open = |cx: &mut vorkui::TestAppContext, path: &str, pin| {
            window
                .update(cx, |shell, w, cx| {
                    shell.open_project_file_search(Some(&root), w, cx);
                    let search = shell.pages.search.as_ref().unwrap();
                    assert_eq!(search.cwd, root);
                    assert_eq!(search.view.read(cx).draft(cx).1, Scope::FileContents);
                    search.view.update(cx, |_, cx| {
                        cx.emit(Event::Open {
                            target: Target::File {
                                path: path.into(),
                                location: Some((2, 3)),
                            },
                            query: "Needle".into(),
                            pin,
                        });
                    });
                })
                .unwrap();
            cx.run_until_parked();
        };
        open(cx, "first.txt", false);
        open(cx, "second.txt", false);
        window
            .update(cx, |shell, _, cx| {
                let pane = shell.active_file_pane(cx).unwrap();
                assert_eq!(pane.read(cx).state.tabs.len(), 1);
                let editor = pane.read(cx).active_editor().unwrap();
                assert_eq!(editor.read(cx).input.read(cx).selection_range(), 8..8);
                assert_eq!(pane.read(cx).state.tabs[0].path, "second.txt");
            })
            .unwrap();
        open(cx, "second.txt", true);
        open(cx, "third.txt", false);
        window
            .update(cx, |shell, _, cx| {
                let pane = shell.active_file_pane(cx).unwrap();
                let tabs = &pane.read(cx).state.tabs;
                assert_eq!(tabs.len(), 2);
                assert_eq!(tabs[0].path, "second.txt");
                assert_eq!(tabs[1].path, "third.txt");
            })
            .unwrap();
    }

    #[test]
    fn file_search_preserves_bot_scope_but_global_search_uses_the_current_project() {
        let cx = &mut TestAppContext::new();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().to_str().unwrap();
        let (window, conversation, _) = crate::shell::tests::fixture_window(cx, 100, root);
        window
            .update(cx, |shell, w, cx| {
                shell.share(root, cx);
                shell.open(conversation, w, cx);
                shell.bot_manager().update(cx, |bots, cx| {
                    bots.create_named(w, cx);
                    bots.dismiss_settings(w, cx);
                });
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |shell, w, cx| {
                let bot = shell.workspace_bot_context().unwrap();
                let pane = shell.workspace.active.unwrap();
                let tabs = shell.workspace.tabs.clone();
                shell.open_project_file_search(None, w, cx);
                assert!(shell.workspace.active.is_none());
                assert_eq!(shell.workspace.tabs, tabs);
                let search = shell.pages.search.as_ref().unwrap();
                assert_eq!(search.cwd, root);
                assert_eq!(search.bot.as_deref(), Some(bot.as_str()));
                search.view.update(cx, |view, cx| {
                    view.restore_draft(("needle".into(), Scope::FileContents), cx);
                });

                shell.close_app_search(w, cx);
                assert_eq!(shell.workspace.active, Some(pane));
                shell.open_project_file_search(None, w, cx);
                let search = shell.pages.search.as_ref().unwrap();
                assert_eq!(search.cwd, root);
                assert_eq!(search.bot.as_deref(), Some(bot.as_str()));
                assert_eq!(
                    search.view.read(cx).draft(cx),
                    ("needle".into(), Scope::FileContents)
                );

                shell.open(conversation, w, cx);
                shell.focus_search(w, cx);
                let search = shell.pages.search.as_ref().unwrap();
                assert_eq!(search.cwd, root);
                assert!(search.bot.is_none());
                assert_eq!(
                    search.view.read(cx).draft(cx),
                    ("needle".into(), Scope::FileContents)
                );
            })
            .unwrap();
    }

    #[test]
    fn restoring_a_mixed_layout_rebuilds_search_for_its_project() {
        let cx = &mut vorkui::TestAppContext::new();
        let folder = tempfile::tempdir().unwrap();
        let (window, _, session) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, w, cx| {
                let cwd = shell.session_summary(session, cx).unwrap().cwd.clone();
                shell.share(&folder.path().to_string_lossy(), cx);
                shell.select_project(folder.path().to_string_lossy().into_owned(), w, cx);
                shell.open_app_search(w, cx);
                let search = shell.workspace.active.unwrap();
                let previous = shell.pages.search.as_ref().unwrap().view.clone();
                previous.update(cx, |view, cx| {
                    view.restore_draft(
                        ("keep this".into(), vorkspace_core::search::Scope::Files),
                        cx,
                    )
                });
                shell.workspace.place(search, session, Edge::Right);
                shell.open(session, w, cx);

                assert_eq!(shell.workspace.active, Some(session));
                assert_eq!(
                    shell.workspace.layout(session).leaf_ids(),
                    [session, search]
                );
                let rebuilt = shell.pages.parked_search.as_ref().unwrap();
                assert_ne!(rebuilt.view, previous);
                assert_eq!(rebuilt.cwd, cwd);
                assert_eq!(rebuilt.view.read(cx).draft(cx).0, "keep this");
            })
            .unwrap();
    }

    #[test]
    fn fixed_search_is_not_home_and_survives_settings_without_a_tab() {
        let cx = &mut TestAppContext::new();
        cx.update(|cx| {
            super::super::bind_keys(cx);
            crate::input::bind(cx);
        });
        let (window, _, _) = crate::shell::tests::window(cx);
        let before = window
            .update(cx, |shell, w, cx| {
                shell.show_home(w, cx);
                assert!(shell.showing_home());
                shell.workspace.tabs.clone()
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "cmd-k");
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert!(!shell.showing_home());
                assert!(shell.pages.search.is_some());
                assert_eq!(shell.workspace.tabs, before);
                shell.open_settings(crate::settings::Section::General, w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert!(shell.pages.settings.is_none());
                let search = shell.pages.search.as_ref().unwrap();
                assert!(search.view.focus_handle(cx).is_focused(w));
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert!(shell.showing_home());
                assert_eq!(shell.workspace.tabs, before);
            })
            .unwrap();
    }

    #[test]
    fn app_search_restores_draft_and_opens_cross_project_result() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| {
            input::bind(cx);
            super::super::bind_keys(cx);
            vorkspace_ui::clock::use_test_clock(cx);
        });
        let (window, a, b) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open(b, w, cx);
                let input = shell.sessions[&b].read(cx).input.clone();
                input.update(cx, |i, cx| i.set_text("preserve this draft".into(), cx));
                w.focus(&input.focus_handle(cx), cx);
                shell.sessions[&a]
                    .update(cx, |v, _| v.summary.title = "Needle conversation".into());
                shell.focus_search(w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        window
            .update(cx, |shell, w, cx| {
                let view = &shell.pages.search.as_ref().unwrap().view;
                assert!(view.focus_handle(cx).is_focused(w));
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert!(shell.pages.search.is_none());
                let input = &shell.sessions[&b].read(cx).input;
                assert_eq!(input.read(cx).content, "preserve this draft");
                assert!(input.focus_handle(cx).is_focused(w));
                shell.focus_search(w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Needle");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.pages.search.is_none());
                assert_eq!(shell.workspace.active, Some(a));
                assert_eq!(shell.workspace.project, "/work/another-project");
                assert_eq!(
                    shell.sessions[&b].read(cx).input.read(cx).content,
                    "preserve this draft"
                );
            })
            .unwrap();
    }
}
