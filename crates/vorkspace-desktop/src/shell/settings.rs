//! The settings surface replaces the rail body and the workspace, preserving
//! open conversations. Its breadcrumb/actions occupy the inset title bar.
use super::*;
use crate::settings::{ArchivedSession, Section, SettingsContext, SettingsEvent, SettingsView};
use vorkspace_ui::preferences::Preferences;

impl Shell {
    fn settings_context(&self, section: Section, cx: &App) -> SettingsContext {
        let mut archived = Vec::new();
        if section == Section::Archive {
            archived = self
                .directory
                .ordered()
                .iter()
                .filter_map(|&id| self.session_summary(id, cx))
                .filter(|s| s.archived && s.cwd == self.workspace.project)
                .map(|s| ArchivedSession {
                    id: s.id,
                    title: s.title.clone(),
                    provider: s.provider.clone(),
                    updated_at: s.updated_at,
                })
                .collect();
            archived.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        }
        SettingsContext {
            bots: self
                .bots
                .as_ref()
                .map(|m| {
                    m.read(cx)
                        .roster
                        .bots
                        .iter()
                        .map(|m| crate::settings::BotSetting {
                            id: m.id.clone(),
                            name: m.label(),
                            look: crate::avatar::BotLookConfig::from_bot(m),
                            projects: m.projects.iter().map(|p| self.project_label(p)).collect(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            cwd: self.workspace.project.clone(),
            project_label: self.project_label(&self.workspace.project),
            archived,
            archived_projects: if section == Section::Archive {
                let mut paths: Vec<_> = self
                    .workspace
                    .project_archive
                    .iter()
                    .filter(|(_, archived)| **archived)
                    .map(|(path, _)| path.clone())
                    .collect();
                paths.sort();
                paths
            } else {
                Vec::new()
            },
            projects: self
                .workspace
                .projects
                .iter()
                .map(|path| (path.clone(), self.project_label(path)))
                .collect(),
        }
    }
    pub(super) fn open_settings(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_app_search(cx);
        self.menu = None;
        if self.pages.settings.is_some() {
            self.select_settings(section, cx);
            return;
        }
        self.navigation_revision += 1;
        let context = self.settings_context(section, cx);
        let prefs = self.workspace.preferences.clone();
        let view = cx.new_entity(|cx| SettingsView::new(section, prefs, context, cx));
        self.pages.settings_events = Some(cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Section(section) => this.select_settings(*section, cx),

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
                SettingsEvent::OpenSession(id) => {
                    this.close_settings(window, cx);
                    this.open(*id, window, cx);
                }
                SettingsEvent::Archive(id, archived) => {
                    if this.has_session(*id, cx)
                        && this.session_metadata(*id, cx).summary.archived != *archived
                    {
                        this.toggle_archive(*id, cx);
                    }
                }
                SettingsEvent::RestoreProject(path) => {
                    let mut next = this.workspace.clone();
                    next.restore_project(path);
                    this.commit_project_archive(next, cx);
                    this.sync_settings(cx);
                }
                SettingsEvent::Delete(id) => this.request_delete_sessions(vec![*id], window, cx),
                SettingsEvent::ChooseBackground => this.choose_chat_background(cx),
                SettingsEvent::ResetBot(id) => {
                    if let Some(m) = this.bots.clone() {
                        let reset = m.update(cx, |m, cx| m.reset_defaults(id, cx));
                        cx.spawn(async move |this, cx| {
                            let result = reset.await;
                            let _ = this.update(cx, |this, cx| {
                                if let Some(settings) = &this.pages.settings {
                                    settings.update(cx, |s, cx| s.management_finished(result, cx));
                                }
                                this.sync_settings(cx);
                            });
                        })
                        .detach();
                    }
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
    pub(super) fn select_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        if let Some(view) = &self.pages.settings {
            view.update(cx, |v, cx| v.select_section(section, cx));
            self.sync_settings(cx);
        }
        this_update(self, cx);
    }
    pub(super) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.settings.clone() {
            let context = self.settings_context(view.read(cx).section(), cx);
            view.update(cx, |v, cx| {
                v.set_context(context, cx);
                v.set_preferences(&self.workspace.preferences, cx);
            });
        }
    }

    pub(super) fn sync_settings_context(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.settings.clone() {
            let context = self.settings_context(view.read(cx).section(), cx);
            view.update(cx, |v, cx| v.set_context(context, cx));
        }
    }

    fn sync_settings_preferences(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.pages.settings.clone() {
            view.update(cx, |v, cx| {
                v.set_preferences(&self.workspace.preferences, cx)
            });
        }
    }
    /// The user asked to go somewhere else. Opening a pane is not enough reason:
    /// archiving a chat from Settings, or an agent, can open the next one.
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
        if self.apply_preference_changes(None, None, cx) {
            self.update_chat_visibility(cx);
        }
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
        if self.workspace.preferences.chat_background != before.chat_background {
            self.backgrounds.clear();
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
    ) -> bool {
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
            old.transcript_layout != prefs.transcript_layout
                || old.anchor_prompts != prefs.anchor_prompts
        }) {
            for session in self.sessions.values() {
                session
                    .read(cx)
                    .transcript
                    .clone()
                    .update(cx, |view, cx| view.apply_preferences(prefs, cx));
            }
        }
        self.bots
            .as_ref()
            .is_some_and(|bots| bots.update(cx, |m, cx| m.set_preferences(prefs.clone(), cx)))
    }
    pub(crate) fn initialize_scale(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.set_ui_scale(self.workspace.preferences.interface_scale(), cx);
    }
    fn choose_chat_background(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first()
            {
                let source = path.clone();
                let work = cx.background_executor().spawn(async move {
                    let directory = locked(&store)?
                        .data_dir()
                        .map(|path| path.join("backgrounds"))
                        .ok_or("Background images need a database on disk.")?;
                    vorkspace_core::project_appearance::import_image(&source, &directory, "global")
                });
                let result = work.await;
                let _ = this.update_in(cx, |this, window, cx| match result {
                    Ok(path) => {
                        this.edit_preferences(Some(window), cx, |prefs| {
                            prefs.chat_background = Some(path);
                        });
                    }
                    Err(error) => {
                        let prompt = window.prompt(
                            vorkui::PromptLevel::Critical,
                            "Cannot use this image",
                            Some(&error),
                            &["OK"],
                            cx,
                        );
                        cx.spawn(async move |_, _| {
                            let _ = prompt.await;
                        })
                        .detach();
                    }
                });
            }
        })
        .detach();
    }
}
fn this_update(this: &mut Shell, cx: &mut Context<Shell>) {
    this.invalidate_chrome(cx);
    this.update_chat_visibility(cx);
    cx.notify();
}

#[cfg(test)]
mod tests;
