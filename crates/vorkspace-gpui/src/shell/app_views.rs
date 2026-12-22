//! Application destinations share one navigation and focus boundary.
use super::*;
use crate::{automations, notes};

pub(super) use crate::workspace::AppView;

impl Shell {
    pub(super) fn app_view_open(&self) -> bool {
        self.pages.active_app_view.is_some() || self.pages.active_terminal_tab.is_some()
    }

    pub(super) fn leave_app_views(&mut self, cx: &mut Context<Self>) {
        if self.pages.active_app_view == Some(AppView::Notes)
            && let Some(notes) = self
                .workspace
                .active
                .and_then(|id| self.page_tabs.note_tabs.get(&id))
                .or(self.page_tabs.notes.as_ref())
        {
            notes.update(cx, |notes, cx| {
                notes.flush(cx);
            });
        }
        if let Some(id) = self.pages.active_terminal_tab.take()
            && let Some(terminal) = self.pages.terminal_tabs.get(&id)
        {
            terminal.update(cx, |terminal, cx| terminal.set_visible(false, cx));
        }
        self.pages.active_app_view = None;
        self.invalidate_chrome(cx);
    }
    pub(super) fn close_app_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.workspace.active {
            self.close_pane(id, window, cx);
        }
    }

    pub(super) fn prepare_app_view(
        &mut self,
        pane: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = pane {
            self.restore_app_layout_scope(pane, cx);
        }
        self.sidebar.selected_sessions.clear();
        self.sidebar.selection_anchor = None;
        self.sidebar.target = None;
        self.sidebar.context_selection = false;
        self.leave_app_search(cx);
        self.close_preview(cx);
        self.close_menu(cx);
        if self.pages.settings.is_some() {
            self.close_settings(window, cx);
        }
        self.navigation_revision += 1;
        self.review.focused = false;
        self.pending_composer_focus = None;
    }

    fn show_app_view(&mut self, view: AppView, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_app_views(cx);
        self.pages.active_app_view = Some(view);
        self.admit_app_pane(crate::workspace::AppPane::App(view));
        self.reveal_active_tab(cx);
        self.update_chat_visibility(cx);
        self.sync_right_panel(cx);
        self.invalidate_chrome(cx);
        self.focus_app_view(window, cx);
        self.persist(cx);
        cx.notify();
    }
    pub(super) fn focus_app_view(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(id) = &self.pages.active_terminal_tab {
            if let Some(terminal) = self.pages.terminal_tabs.get(id) {
                window.focus(&terminal.focus_handle(cx), cx);
            }
            return true;
        }
        if let Some(id) = self.workspace.active {
            let focus = self
                .page_tabs
                .note_tabs
                .get(&id)
                .map(|view| view.focus_handle(cx));
            if let Some(focus) = focus {
                window.focus(&focus, cx);
                return true;
            }
        }
        let focus = match self.pages.active_app_view {
            Some(AppView::Notes) => self
                .page_tabs
                .notes
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            Some(AppView::Automations) => self
                .pages
                .automations
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            None => return false,
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        true
    }
    pub(super) fn open_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.preferences.notes {
            self.open_settings(crate::settings::Section::General, window, cx);
            return;
        }
        self.prepare_app_view(
            self.app_pane_id(&crate::workspace::AppPane::App(AppView::Notes)),
            window,
            cx,
        );
        if self.page_tabs.notes.is_none() {
            let view = cx.new(|cx| notes::Notes::new(self.store.clone(), cx));
            self.subscribe_notes(&view, window, cx);
            self.page_tabs.notes = Some(view);
            self.sync_note_tab_owners(cx);
        }
        if let Some(notes) = &self.page_tabs.notes {
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.vorkspace_projects();
            notes.update(cx, |notes, cx| {
                notes.set_context(cwd, projects, cx);
                notes.refresh(cx);
            });
        }
        self.show_app_view(AppView::Notes, window, cx);
    }

    pub(super) fn open_automations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.pages.automation_state.service.clone() else {
            self.pages.automation_state.open_requested = Some(self.navigation_revision);
            self.initialize_automations(cx);
            return;
        };
        self.prepare_app_view(
            self.app_pane_id(&crate::workspace::AppPane::App(AppView::Automations)),
            window,
            cx,
        );
        if self.pages.automations.is_none() {
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.vorkspace_projects();
            let view = cx.new(|cx| automations::Automations::new(service, cwd, projects, cx));
            view.update(cx, |view, _| view.set_database(self.store.clone()));
            self.pages.view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &automations::Event, window, cx| match event {
                    automations::Event::Close => this.close_app_resource(
                        crate::workspace::AppPane::App(AppView::Automations),
                        window,
                        cx,
                    ),
                    automations::Event::Launch(run) => {
                        this.launch_automation(run.as_ref().clone(), true, cx)
                    }
                    automations::Event::OpenSession(id) => {
                        let native = locked(&this.store)
                            .ok()
                            .and_then(|store| store.resolve_existing_session_id(id));
                        if let Some(id) = native {
                            this.open(id, window, cx);
                        }
                    }
                },
            ));
            self.pages.automations = Some(view);
        }
        if let Some(view) = &self.pages.automations {
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.vorkspace_projects();
            view.update(cx, |view, cx| {
                view.set_context(cwd, projects, cx);
                view.refresh(cx);
            });
        }
        self.show_app_view(AppView::Automations, window, cx);
    }

    fn app_session_defaults(
        &self,
        kind: Kind,
        cwd: &str,
        cx: &App,
    ) -> vorkspace_core::agent::Settings {
        vorkspace_core::agent::Settings {
            model: self
                .workspace
                .preferences
                .default_models
                .get(kind.id())
                .cloned(),
            effort: crate::conversation::preferred_effort(kind.id(), cx),
            access: self
                .workspace
                .preferences
                .default_access
                .as_deref()
                .map(vorkspace_core::agent::AccessMode::from_id)
                .unwrap_or_default(),
            account: crate::accounts::get(cx)
                .map(|accounts| accounts.read(cx).selected(kind, cwd))
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    pub(super) fn note_to_chat(
        &mut self,
        note: vorkspace_core::notes::Note,
        cx: &mut Context<Self>,
    ) {
        let cwd = note
            .source_cwd
            .clone()
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| self.workspace.project.clone());
        let kind = self.default_kind();
        let store = self.store.clone();
        let settings = self.app_session_defaults(kind, &cwd, cx);
        self.navigation_revision += 1;
        let revision = self.navigation_revision;
        let mut install = self.session_install(cx);
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store)?;
            let mut summary = store.create(kind.id(), &cwd)?;
            install.track(summary.id);
            if !note.title.trim().is_empty() {
                store.title(summary.id, &note.title)?;
                summary.title = note.title.clone();
            }
            store.save_agent_settings(summary.id, &settings)?;
            Ok::<_, String>((summary, settings, note, install))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings, note, mut install)) => {
                    let id = summary.id;
                    let Some(view) = this.install_prepared(summary, &install, cx) else {
                        this.session_install_failed(cx);
                        return;
                    };
                    view.update(cx, |view, cx| {
                        view.seed_new_settings(settings, cx);
                        view.input.update(cx, |input, cx| {
                            input.set_text(format!("@note/{} ", note.slug), cx)
                        });
                    });
                    this.publish_prepared(&view, Some(&mut install), cx);
                    if this.navigation_revision == revision {
                        this.activate_session(id, window, cx);
                    }
                    this.persist(cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
