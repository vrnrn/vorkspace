//! The settings surface replaces the rail body and the workspace, preserving
//! open conversations. Its breadcrumb/actions occupy the inset title bar.
use super::*;
use crate::settings::{ArchivedSession, Section, SettingsContext, SettingsEvent, SettingsView};
use crate::workspace::AppView;
use std::path::Path;
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Removal {
    /// The user confirmed in Settings, so uncommitted work may go.
    Discard { delete_sessions: bool },
    /// An agent asked: refuse if anything would be lost.
    Safe,
}
pub(crate) type RemovalDone = Box<dyn FnOnce(&mut Shell, Result<(), String>, &mut Context<Shell>)>;

impl Shell {
    fn settings_context(&self, section: Section, cx: &App) -> SettingsContext {
        let mut archived = Vec::new();
        if section == Section::Archive {
            archived = self
                .order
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
            quick_error: self.quick.error.clone().or_else(|| {
                self.app_core
                    .as_ref()?
                    .read(cx)
                    .quick_shortcut
                    .error
                    .clone()
            }),
            session_checkouts: if section == Section::Worktrees {
                self.order
                    .iter()
                    .filter_map(|&id| self.saved_session_scope(id, cx))
                    .map(|(_, checkout)| checkout.to_owned())
                    .collect()
            } else {
                Vec::new()
            },
            bots: self
                .bots
                .as_ref()
                .map(|m| {
                    m.read(cx)
                        .roster
                        .bots
                        .iter()
                        .filter(|bot| !bot.is_minion())
                        .map(|m| crate::settings::BotSetting {
                            id: m.id.clone(),
                            name: m.label(),
                            mascot: m.mascot.clone(),
                            color: m.color,
                            projects: m.projects.iter().map(|p| self.project_label(p)).collect(),
                            show: m.show_started_sessions_in_sidebar,
                            folders: m.use_sidebar_folders,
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
        self.close_preview(cx);
        self.menu = None;
        if self.pages.settings.is_some() {
            self.select_settings(section, cx);
            return;
        }
        self.navigation_revision += 1;
        let context = self.settings_context(section, cx);
        let prefs = self.workspace.preferences.clone();
        let view = cx.new(|cx| SettingsView::new(section, prefs, context, cx));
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
                        .update(cx, |notice, cx| notice.check_now(hidden, cx));
                }
                SettingsEvent::NotificationPermission(permission) => {
                    if let Some(core) = &this.app_core {
                        core.update(cx, |core, _| core.set_notification_permission(*permission));
                    }
                }
                SettingsEvent::Changed { before, after } => {
                    this.workspace.preferences.apply_edits(before, after);
                    let prefs = &this.workspace.preferences;
                    window.set_ui_scale(prefs.interface_scale(), cx);
                    if !prefs.notes {
                        let view = AppView::Notes;
                        let tab = TitleTab::App(view);
                        this.workspace.title_order.retain(|entry| *entry != tab);
                        this.workspace.scope_focus.retain(|_, entry| *entry != tab);
                        if this.pages.active_app_view == Some(view) {
                            this.leave_app_views(cx);
                        }
                    }
                    this.apply_preferences(cx);
                    this.persist(cx);
                    this.sync_settings(cx);
                    this.invalidate_chrome(cx);
                    cx.notify();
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
                SettingsEvent::RemoveWorktree {
                    cwd,
                    path,
                    delete_sessions,
                } => this.remove_worktree(
                    cwd.clone(),
                    path.clone(),
                    Removal::Discard {
                        delete_sessions: *delete_sessions,
                    },
                    Box::new(|this, result, cx| this.finish_worktree_action(result, cx)),
                    cx,
                ),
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
                SettingsEvent::BotSidebar(id, show, folders) => {
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| m.sidebar_preferences(id, *show, *folders, cx));
                    }
                    this.sync_settings(cx);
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
            let prefs = self.workspace.preferences.clone();
            view.update(cx, |v, cx| {
                v.set_context(context, cx);
                v.set_preferences(&prefs, cx);
            });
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
        self.workspace.preferences.ui_scale = self.workspace.preferences.ui_scale.clamp(
            vorkspace_ui::preferences::Preferences::MIN_UI_SCALE_PERCENT,
            vorkspace_ui::preferences::Preferences::MAX_UI_SCALE_PERCENT,
        );
        if let Some(owner) = self.window.native_window {
            cx.defer(move |cx| {
                let _ = owner.update(cx, |shell, window, cx| shell.initialize_scale(window, cx));
            });
        }
        if let Some(quick) = self.quick.window {
            let scale = self.workspace.preferences.interface_scale();
            let _ = quick.update(cx, |_, window, cx| {
                if window.ui_scale() != scale {
                    window.set_ui_scale(scale, cx);
                }
            });
        }
        self.keep_visible_idle_agents(cx);
        if let Some(bots) = &self.bots {
            let prefs = self.workspace.preferences.clone();
            if bots.update(cx, |m, cx| m.set_preferences(prefs, cx)) {
                self.update_chat_visibility(cx);
            }
        }
        for session in self.sessions.values() {
            session.read(cx).transcript.clone().update(cx, |view, cx| {
                view.apply_preferences(&self.workspace.preferences, cx)
            });
        }
        self.usage_footer.update(cx, |footer, cx| {
            footer.set_remaining(self.workspace.preferences.show_remaining_usage, cx)
        });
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
                        this.workspace.preferences.chat_background = Some(path);
                        this.persist(cx);
                        this.sync_settings(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        let prompt = window.prompt(
                            gpui::PromptLevel::Critical,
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
    fn finish_worktree_action(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Some(view) = &self.pages.settings {
            view.update(cx, |v, cx| v.management_finished(result, cx));
        }
        self.sync_git(cx);
        self.sync_settings(cx);
        self.invalidate_chrome(cx);
        cx.notify();
    }
    /// Dock and title-tab shells have separate owners, and either can sit inside it.
    pub(crate) fn terminals_using(&self, path: &str, cx: &App) -> bool {
        self.dock
            .terminals
            .values()
            .flatten()
            .chain(self.pages.terminal_tabs.values())
            .any(|t| vorkspace_core::files::is_resolved_inside(&t.read(cx).cwd, path))
    }
    /// The one way a worktree is removed. Everything after the first step uses the
    /// path Git registered, so an alias can't slip past a check. The guard keeps new
    /// turns and terminals out until the folder is gone.
    pub(crate) fn remove_worktree(
        &mut self,
        cwd: String,
        path: String,
        removal: Removal,
        done: RemovalDone,
        cx: &mut Context<Self>,
    ) {
        use vorkspace_core::{
            files::{is_equal_or_inside, is_resolved_inside},
            worktree_management as worktrees,
        };
        let safe = removal == Removal::Safe;
        let delete_sessions = removal
            == (Removal::Discard {
                delete_sessions: true,
            });
        self.active_worktree_removals += 1;
        let check_cwd = cwd.clone();
        let work = cx.background_executor().spawn(async move {
            let project = Path::new(&check_cwd);
            let tree = worktrees::check(project, Path::new(&path))?;
            if safe && let Some(blocker) = worktrees::assess(project, &tree).blocker() {
                return Err(format!(
                    "This worktree was kept because {blocker}. Tell the user rather than removing it."
                ));
            }
            Ok::<_, String>(tree.path)
        });
        cx.spawn(async move |this, cx| {
            let path = match work.await {
                Ok(path) => path,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.active_worktree_removals -= 1;
                        done(this, Err(error), cx);
                    });
                    return;
                }
            };
            let admitted = this.update_in(cx, |this, window, cx| {
                let guard = worktrees::RemovalGuard::claim(&path)?;
                if this.other_window_uses_worktree(&path, cx) {
                    return Err(
                        "Close the other window using this worktree before removing it.".into(),
                    );
                }
                if this.terminals_using(&path, cx) {
                    return Err("Close the terminals using this worktree first.".to_owned());
                }
                if this
                    .bots
                    .as_ref()
                    .is_some_and(|bots| bots.read(cx).uses_working_copy(&path, cx))
                {
                    return Err("Close the Bot conversations using this worktree first.".into());
                }
                let ids = this
                    .directory
                    .read(cx)
                    .rows
                    .keys()
                    .copied()
                    .filter(|id| {
                        this.saved_session_scope(*id, cx)
                            .is_some_and(|(_, checkout)| is_resolved_inside(checkout, &path))
                    })
                    .collect::<Vec<_>>();
                if ids.iter().any(|id| {
                    this.sessions
                        .get(id)
                        .is_some_and(|v| v.read(cx).external_submission_pending())
                }) {
                    return Err("Stop the running sessions using this worktree first.".to_owned());
                }
                if safe {
                    let sessions = locked(&this.store)?.sessions_using_resolved(&path)?;
                    if !sessions.is_empty() {
                        return Err(format!(
                            "Archive the {} sessions using this worktree first.",
                            sessions.len()
                        ));
                    }
                }
                if delete_sessions {
                    for id in &ids {
                        this.delete_session(*id, window, cx);
                    }
                }
                let focuses = this
                    .worktree_focus
                    .iter()
                    .filter(|(_, focus)| is_resolved_inside(&focus.path, &path))
                    .map(|(project, focus)| (project.clone(), focus.path.clone()))
                    .collect::<Vec<_>>();
                Ok((
                    guard,
                    this.sidebar.group_writes.take(),
                    this.store.clone(),
                    focuses,
                ))
            });
            let (mut guard, writes, store, focuses) = match admitted {
                Ok(Ok(admitted)) => admitted,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.active_worktree_removals -= 1;
                        done(this, Err(error), cx);
                    });
                    return;
                }
                Err(_) => return,
            };
            if let Some(task) = writes {
                task.await;
            }
            let worker_cwd = cwd.clone();
            let worker_path = path.clone();
            let work = cx.background_executor().spawn(async move {
                let result = (|| {
                    if delete_sessions {
                        let store = locked(&store)?;
                        let paths = store.session_worktrees()?;
                        if store.sessions()?.iter().any(|s| {
                            is_resolved_inside(
                                paths
                                    .get(&s.id)
                                    .and_then(|p| p.as_deref())
                                    .unwrap_or(&s.cwd),
                                &worker_path,
                            )
                        }) {
                            return Err(
                                "Some sessions could not be deleted, so the worktree was kept."
                                    .into(),
                            );
                        }
                    }
                    let trees = vorkspace_core::git::worktrees(Path::new(&worker_cwd))?;
                    let main = trees.first().ok_or("No main working copy found")?;
                    let paths = locked(&store)?.worktree_paths_for_removal(&worker_path)?;
                    guard.include_aliases(&paths);
                    if safe {
                        worktrees::remove_if_safe(Path::new(&main.path), Path::new(&worker_path))?;
                    } else {
                        worktrees::remove(Path::new(&main.path), Path::new(&worker_path))?;
                    }
                    let paths = paths.iter().map(String::as_str).collect::<Vec<_>>();
                    locked(&store)?.detach_worktree_paths(&paths, &main.path)
                })();
                (result, guard)
            });
            let (result, guard) = work.await;
            let _ = this.update(cx, |this, cx| {
                let result = result.map(|detached| {
                    for (summary, settings) in detached {
                        let id = summary.id;
                        if this
                            .bots
                            .as_ref()
                            .is_some_and(|bots| bots.read(cx).is_bot_session(id))
                        {
                            continue;
                        }
                        let draft = this.session_record(id, cx).is_some_and(|row| row.draft);
                        this.put_session_record(
                            SessionRecord {
                                summary: summary.clone(),
                                checkout: Some(settings.worktree_cwd.clone()),
                                draft,
                            },
                            cx,
                        );
                        if let Some(view) = this.sessions.get(&summary.id) {
                            view.update(cx, |v, cx| v.worktree_deleted(summary, settings, cx));
                        }
                        this.publish_session_summary(id, cx);
                    }
                    this.worktree_focus
                        .retain(|_, focus| !is_equal_or_inside(&focus.path, &path));
                    for (project, previous) in focuses {
                        if this
                            .worktree_focus
                            .get(&project)
                            .is_some_and(|focus| focus.path == previous)
                        {
                            this.worktree_focus.remove(&project);
                        }
                    }
                });
                this.active_worktree_removals -= 1;
                done(this, result, cx);
            });
            drop(guard);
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
