//! The settings surface replaces the rail body and the workspace, preserving
//! open conversations. Its breadcrumb/actions occupy the inset title bar.
use super::*;
use crate::settings::{Section, SettingsContext, SettingsEvent, SettingsView};
use vorkspace_ui::preferences::Preferences;

impl Shell {
    fn settings_context(&self, cx: &App) -> SettingsContext {
        let state = self.app_core.read(cx).bot_roster.read(cx);
        SettingsContext {
            teams: state
                .committed()
                .map(|roster| {
                    std::iter::once(None)
                        .chain(roster.teams.iter().map(|team| Some(team.id.as_str())))
                        .map(|team| crate::settings::TeamFolders {
                            id: team.map(str::to_owned),
                            name: roster.team_label(team).into(),
                            folders: roster.folders(team).to_vec(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            limits: state.execution_limits(),
            main_bot: self
                .workspace
                .main_bot
                .as_deref()
                .and_then(|id| state.committed()?.get(id))
                .map(vorkspace_core::bot::Bot::label),
            cwd: self.workspace.project.clone(),
        }
    }
    pub(super) fn open_settings(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.active.is_some() {
            self.leave_app_search(cx);
        }
        self.menu = None;
        if self.pages.settings.is_some() {
            self.select_settings(section, cx);
            return;
        }
        self.navigation_revision += 1;
        let context = self.settings_context(cx);
        let prefs = self.workspace.preferences.clone();
        let view = cx.new_entity(|cx| SettingsView::new(section, prefs, context, cx));
        self.pages.settings_events = Some(cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Section(section) => this.select_settings(*section, cx),
                SettingsEvent::Filesystem { team, add, remove } => {
                    this.change_team_folders(team.clone(), add.clone(), remove.clone(), cx);
                }
                SettingsEvent::ExecutionLimit { per_bot, value } => {
                    let shared = this.app_core.read(cx).bot_roster.clone();
                    let result = shared.update(cx, |roster, cx| {
                        roster.set_execution_limit(*per_bot, *value, cx)
                    });
                    this.finish_settings_change(result, cx);
                }

                SettingsEvent::Setup => this.open_setup(window, cx),
                SettingsEvent::WhatsNew => {
                    this.open_whats_new(env!("CARGO_PKG_VERSION").into(), cx)
                }
                SettingsEvent::CheckHarnessUpdates => {
                    let hidden = this.workspace.preferences.hidden_providers.clone();
                    this.notification_state
                        .harness
                        .update(cx, |notice, cx| notice.check_now(hidden, false, cx));
                }
                SettingsEvent::NotificationPermission(permission) => {
                    this.app_core
                        .update(cx, |core, _| core.set_notification_permission(*permission));
                }
                SettingsEvent::Changed { before, after } => {
                    this.edit_preferences(Some(window), cx, |prefs| {
                        prefs.apply_edits(before, after)
                    });
                }
            },
        ));
        self.pages.settings = Some(view.clone());
        // Settings has its own complete rail, even when the project rail was hidden.
        self.sidebar.slide = None;
        self.sidebar.fraction = 1.;
        window.focus(&view.focus_handle(cx), cx);
        this_update(self, cx);
    }
    #[cfg(test)]
    pub(crate) fn change_folders(
        &mut self,
        add: Vec<std::path::PathBuf>,
        remove: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.change_team_folders(None, add, remove, cx)
    }
    fn change_team_folders(
        &mut self,
        team: Option<String>,
        add: Vec<std::path::PathBuf>,
        remove: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let shared = self.app_core.read(cx).bot_roster.clone();
        let result = shared.update(cx, |roster, cx| {
            roster.update_filesystem(team, add, remove, cx)
        });
        self.finish_settings_change(result, cx);
    }

    fn finish_settings_change(
        &self,
        result: async_channel::Receiver<Result<(), String>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let result = result
                .recv()
                .await
                .unwrap_or_else(|_| Err("Saving settings was interrupted.".into()));
            let _ = this.update(cx, |this, cx| {
                this.sync_settings_context(cx);
                if let Some(view) = &this.pages.settings {
                    view.update(cx, |view, cx| {
                        view.save_error = result.err();
                        cx.notify();
                    });
                } else if let Err(error) = result {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn select_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        if let Some(view) = &self.pages.settings {
            view.update(cx, |v, cx| v.select_section(section, cx));
            self.sync_settings(cx);
        }
        this_update(self, cx);
    }
    pub(super) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.settings.clone() {
            let context = self.settings_context(cx);
            view.update(cx, |v, cx| {
                v.set_context(context, cx);
                v.set_preferences(&self.workspace.preferences, cx);
            });
        }
    }

    pub(super) fn sync_settings_context(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.settings.clone() {
            let context = self.settings_context(cx);
            view.update(cx, |v, cx| v.set_context(context, cx));
        }
    }

    fn sync_settings_preferences(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.setup.clone() {
            view.update(cx, |v, cx| {
                v.set_preferences(&self.workspace.preferences, cx)
            });
        }
        if let Some(view) = self.pages.settings.clone() {
            view.update(cx, |v, cx| {
                v.set_preferences(&self.workspace.preferences, cx)
            });
        }
    }
    /// The user asked to go somewhere else. Opening a pane is not enough reason:
    /// an agent closing one can open the next.
    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pages.settings.is_some() {
            self.close_settings(window, cx);
        }
    }
    /// Closing a pane opens the next one, which can be a page that would replace
    /// Settings. The user is still working there, so it stays.
    pub(super) fn open_behind_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        let page = self.pages.settings.take();
        let events = self.pages.settings_events.take();
        open(self, window, cx);
        if page.is_some() {
            self.pages.settings = page;
            self.pages.settings_events = events;
            self.focus_active(window, cx);
            this_update(self, cx);
        }
    }
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.settings = None;
        self.pages.settings_events = None;
        self.sidebar.fraction = if self.workspace.sidebar_visible {
            1.
        } else {
            0.
        };
        if let Some(search) = &self.pages.search
            && !self.search_available(search, &self.workspace.project, cx)
        {
            self.focus_search(window, cx);
            return;
        }
        // Settings parks search with its draft. Rebuild a visible search
        // against the updated folder selection before resuming its index.
        if let Some(active) = self.workspace.active
            && let Some(search) = &self.pages.parked_search
            && !self.search_available(search, &self.workspace.project, cx)
            && let Some(id) = self.app_pane_id(&crate::workspace::AppPane::Search)
            && self.workspace.tab_of(id) == self.workspace.active_tab()
        {
            self.open(active, window, cx);
        }
        self.focus_active(window, cx);
        this_update(self, cx);
    }
    pub(super) fn default_kind(&self) -> Kind {
        let p = &self.workspace.preferences;
        p.default_provider
            .as_deref()
            .and_then(Kind::parse)
            .unwrap_or(Kind::Codex)
    }
    pub(super) fn apply_preferences(&mut self, cx: &mut Context<Self>) {
        self.normalize_preference_scale();
        self.apply_preference_changes(None, None, cx);
    }

    pub(super) fn edit_preferences(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Preferences),
    ) {
        let before = self.workspace.preferences.clone();
        crate::preference_writes::apply_pending(
            cx,
            self.app_core.entity_id(),
            &mut self.workspace.preferences,
        );
        edit(&mut self.workspace.preferences);
        self.normalize_preference_scale();
        if self.workspace.preferences == before {
            self.sync_settings_preferences(cx);
            return;
        }
        self.apply_preference_changes(Some(&before), window, cx);
        self.publish_layout(cx);
        self.sync_settings_preferences(cx);
        cx.notify();
    }

    fn normalize_preference_scale(&mut self) {
        self.workspace.preferences.ui_scale = self.workspace.preferences.ui_scale.clamp(
            Preferences::MIN_UI_SCALE_PERCENT,
            Preferences::MAX_UI_SCALE_PERCENT,
        );
    }

    fn apply_preference_changes(
        &self,
        before: Option<&Preferences>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let prefs = &self.workspace.preferences;
        if before.is_none_or(|old| old.ui_scale != prefs.ui_scale) {
            if let Some(window) = window {
                self.initialize_scale(window, cx);
            } else if let Some(owner) = self.window.native_window {
                cx.defer(move |cx| {
                    let _ =
                        owner.update(cx, |shell, window, cx| shell.initialize_scale(window, cx));
                });
            }
        }
        if before.is_none_or(|old| {
            old.transcript_layout != prefs.transcript_layout || old.expand_work != prefs.expand_work
        }) {
            for session in self.sessions.values() {
                session.update(cx, |session, cx| session.apply_preferences(prefs, cx));
            }
        }
        if let Some(bots) = &self.bots {
            bots.update(cx, |m, cx| m.set_preferences(prefs.clone(), cx));
        }
    }
    pub(crate) fn initialize_scale(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_ui_scale(self.workspace.preferences.interface_scale(), cx);
    }
}
fn this_update(this: &mut Shell, cx: &mut Context<Shell>) {
    this.invalidate_chrome(cx);
    this.update_chat_visibility(cx);
    cx.notify();
}

#[cfg(test)]
mod tests;
