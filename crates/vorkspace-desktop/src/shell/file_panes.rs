//! File panes share the session pane tree and title strip. Moving a pane
//! transfers its entity, preserving the viewed file, selection and scroll.
use super::*;

use crate::file_tools::file_pane::{FilePane, FilePaneEvent, FilePaneState, FileTab};
use crate::workspace::AppPane;

impl Shell {
    pub(super) fn sync_file_pane_visibility(&self, shown: &HashSet<i64>, cx: &mut Context<Self>) {
        for (&id, pane) in &self.files.mounted {
            if !self.window.visible || !shown.contains(&id) {
                pane.update(cx, |view, cx| view.set_visible(false, cx));
            } else if matches!(
                self.workspace.app_panes.get(&id),
                Some(AppPane::Files { .. })
            ) {
                pane.update(cx, |view, cx| view.set_visible(true, cx));
            }
            // Session-owned panes choose whether to show files or chat in
            // the compact layout when rendering their visible leaf.
        }
    }

    pub(super) fn active_file_pane(&mut self, cx: &mut Context<Self>) -> Option<Entity<FilePane>> {
        let id = self.workspace.active?;
        self.file_pane_for(id, cx)
    }
    pub(super) fn file_pane_for(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FilePane>> {
        if let Some(file_pane) = self.files.mounted.get(&id) {
            return Some(file_pane.clone());
        }
        let state = self.workspace.file_panes.get(&id)?.clone();
        if state.tabs.is_empty() {
            self.workspace.file_panes.remove(&id);
            return None;
        }
        Some(self.make_file_pane(id, state, cx))
    }
    pub(super) fn make_file_pane(
        &mut self,
        id: i64,
        state: FilePaneState,
        cx: &mut Context<Self>,
    ) -> Entity<FilePane> {
        let file_pane = cx.new_entity(|cx| FilePane::new(state, cx));
        self.observations.push(cx.subscribe(
            &file_pane,
            move |this, file_pane, event: &FilePaneEvent, cx| {
                let Some(id) = this
                    .files
                    .mounted
                    .iter()
                    .find_map(|(id, pane)| (pane == &file_pane).then_some(*id))
                else {
                    if let FilePaneEvent::Comment(_) = event {
                        file_pane.update(cx, |file_pane, cx| {
                            file_pane
                                .complete_comment(Err("This file pane has closed.".into()), cx);
                        });
                    }
                    return;
                };
                match event {
                    FilePaneEvent::WordWrap(wrap) => {
                        this.edit_preferences(None, cx, |prefs| prefs.file_word_wrap = *wrap);
                    }
                    FilePaneEvent::Changed => {
                        let state = file_pane.read(cx).state.clone();
                        // A closed last tab never comes back as an empty pane.
                        if state.tabs.is_empty() {
                            return;
                        }
                        this.workspace.file_panes.insert(id, state);
                        this.publish_layout(cx);
                    }
                    FilePaneEvent::Comment(comment) => {
                        let result = this.add_file_comment(id, comment, cx);
                        file_pane
                            .update(cx, |file_pane, cx| file_pane.complete_comment(result, cx));
                    }
                    FilePaneEvent::Empty => this.close_file_pane(id, cx),
                    FilePaneEvent::DragPane(position) => {
                        this.tabs.drag = None;
                        this.panes.drag = Some(PaneDrag {
                            source: DragSource::File(id),
                            start: *position,
                            position: *position,
                            active: false,
                            over: None,
                            insert: None,
                            join: None,
                        });
                    }
                }
                cx.notify();
            },
        ));
        self.files.mounted.insert(id, file_pane.clone());
        file_pane
    }

    fn add_file_comment(
        &mut self,
        pane: i64,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.workspace.tab_of(pane).is_none() {
            return Err("Reopen the file before adding this comment.".into());
        }
        if let Some(owner) = self.workspace.session_for_pane(pane) {
            return self.add_to_chat(owner, text, cx);
        }
        let bot = self
            .workspace
            .app_panes
            .get(&pane)
            .and_then(AppPane::file_bot)
            .ok_or("Open this file from a chat to add a comment there.")?;
        let manager = self
            .bots
            .clone()
            .ok_or("The originating Bot is unavailable.")?;
        let chat = manager.update(cx, |manager, cx| {
            manager.chat_for_action(bot, cx).ok_or(
                "Open the originating Bot chat and wait for its draft to load, then try again.",
            )
        })?;
        chat.update(cx, |chat, cx| chat.append_file_comment(text, cx))
    }
    fn file_bot(&self) -> Option<&str> {
        match self.workspace.app_panes.get(&self.workspace.active?)? {
            AppPane::Bot(bot)
            | AppPane::BotDocument { bot, .. }
            | AppPane::Files { bot: Some(bot), .. } => Some(bot),
            _ => None,
        }
    }

    pub(super) fn open_file_link(
        &mut self,
        event: &crate::file_link::OpenPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::file_link::{self, Owner};
        let source = match event {
            file_link::OpenPath::Link(_, source) | file_link::OpenPath::Resolved { source, .. } => {
                source
            }
        };
        let owner = source.as_ref().map(|s| &s.owner);
        if let Some(Owner::Session(id)) = owner {
            if !self.has_session(*id, cx) || self.deleting.contains(id) {
                return;
            }
            if self
                .workspace
                .active
                .and_then(|pane| self.workspace.session_for_pane(pane))
                != Some(*id)
            {
                self.open(*id, window, cx);
                if self.workspace.active != Some(*id) {
                    return;
                }
            }
        }
        let bot = match owner {
            Some(Owner::Bot(id)) => Some(id.as_str()),
            Some(Owner::Session(_)) => None,
            _ => self.file_bot(),
        };
        let projects = source
            .as_ref()
            .filter(|source| matches!(source.owner, Owner::Bot(_)))
            .map(|s| s.projects.as_slice())
            .or_else(|| {
                Some(
                    self.bots
                        .as_ref()?
                        .read(cx)
                        .roster
                        .get(bot?)?
                        .projects
                        .as_slice(),
                )
            })
            .unwrap_or_default();
        let base = source
            .as_ref()
            .map(|s| s.base.as_str())
            .filter(|path| !path.is_empty())
            .or_else(|| projects.first().map(String::as_str))
            .unwrap_or_else(|| self.focused_folder(cx));
        let (path, location) = match event {
            file_link::OpenPath::Link(target, _) => {
                let fallback = if matches!(owner, Some(Owner::Document | Owner::Session(_))) {
                    &[][..]
                } else {
                    projects
                };
                file_link::resolve(target, base, fallback, |p| p.exists())
            }
            file_link::OpenPath::Resolved { path, location, .. } => (path.clone(), *location),
        };
        let cwd = file_link::containing_project(&path, projects)
            .unwrap_or_else(|| self.focused_folder(cx))
            .to_owned();
        let opened = self.open_file_from(
            FileTab { cwd, path },
            true,
            bot.map(str::to_owned),
            window,
            cx,
        );
        if let Some((line, column)) = location
            && let Some(pane) = opened
        {
            pane.update(cx, |pane, cx| pane.navigate_file(line, column, cx));
        }
    }

    /// Whether the only open file pane has its web preview hidden.
    #[cfg(test)]
    pub(crate) fn preview_covered_for_test(&self, cx: &App) -> bool {
        assert_eq!(self.files.mounted.len(), 1);
        let pane = self.files.mounted.values().next().unwrap();
        pane.read(cx).html_covered()
    }
    #[cfg(test)]
    pub(crate) fn open_file_for_test(
        &mut self,
        tab: FileTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(tab, window, cx);
    }
    pub(super) fn open_file(&mut self, tab: FileTab, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_tab(tab, true, window, cx);
    }
    /// Explorer search reuses an unpinned tab. Explicit opens pin it.
    pub(super) fn open_file_tab(
        &mut self,
        tab: FileTab,
        pin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FilePane>> {
        self.open_file_from(tab, pin, self.file_bot().map(str::to_owned), window, cx)
    }

    pub(super) fn open_file_from(
        &mut self,
        tab: FileTab,
        pin: bool,
        bot: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FilePane>> {
        let origin = self.workspace.active;
        let owner = origin.and_then(|id| self.workspace.session_for_pane(id));
        let FileTab { cwd, path } = &tab;
        if !self.workspace.shared_folder(&tab.file_path()) {
            self.notification_state.file_error.update(cx, |notice, cx| {
                notice.set_message(
                    Some("To open this file, add its folder in Settings → Filesystem.".into()),
                    cx,
                );
            });
            return None;
        }
        if owner.is_some_and(|id| self.deleting.contains(&id)) {
            return None;
        }
        {
            let recent = self.workspace.recent_files.entry(cwd.clone()).or_default();
            recent.retain(|old| old != path);
            recent.insert(0, path.clone());
            recent.truncate(30);
        }
        if vorkspace_core::files::document::opens_externally(std::path::Path::new(path)) {
            let local_path = std::path::PathBuf::from(tab.file_path());
            self.publish_layout(cx);
            let work = cx.background_executor().spawn(async move {
                if !local_path.is_file() {
                    return Err(format!("File unavailable: {}", local_path.display()));
                }
                vorkspace_core::files::open_path_with_default_app(&local_path)
            });
            cx.spawn(async move |this, cx| {
                if let Err(error) = work.await {
                    let _ = this.update(cx, |this, cx| {
                        this.notification_state.file_error.update(cx, |notice, cx| {
                            notice.set_message(Some(error), cx);
                        });
                        cx.notify();
                    });
                }
            })
            .detach();
            return None;
        }
        let same_bot = bot.as_deref() == self.file_bot();
        let standalone = bot.is_some() || owner.is_none();
        let id = if standalone {
            // A file in a Bot's other folder still belongs to this layout.
            self.workspace.app_pane(AppPane::Files {
                project: self.workspace.project.clone(),
                bot,
            })?
        } else {
            // Reopen a retained viewer with its existing reading position.
            let retained = self.workspace.file_owners.keys().copied().find(|pane| {
                self.workspace.file_owners.get(pane).copied() == owner
                    && self.workspace.tab_of(*pane).is_none()
                    && self.pane_in_scope(*pane, cx)
                    && self
                        .workspace
                        .file_panes
                        .get(pane)
                        .is_some_and(|r| r.tabs.iter().any(|existing| existing.same_tab(&tab)))
            });
            if let Some(pane) = retained {
                self.open_file_pane(pane, window, cx);
                if self.workspace.active != Some(pane) {
                    return None;
                }
            }
            self.workspace.active?
        };
        let file_pane = match self.file_pane_for(id, cx) {
            Some(file_pane) => file_pane,
            None if standalone => self.make_file_pane(
                id,
                FilePaneState {
                    chat_hidden: true,
                    ..Default::default()
                },
                cx,
            ),
            None => {
                let file_pane = self.make_file_pane(id, Default::default(), cx);
                let ratio = file_pane.read(cx).state.ratio;
                let distance = self.split_width() * ratio;
                let slide = match self.files.slide.take() {
                    Some((sid, slide, _)) if sid == id => {
                        slide.retarget(ratio, vorkspace_ui::clock::Instant::now())
                    }
                    _ => PaneSlide::new(0., ratio, distance),
                };
                self.files.slide = Some((id, slide, file_pane.clone()));
                file_pane
            }
        };
        let entering = self
            .files
            .slide
            .as_ref()
            .is_some_and(|(sid, slide, _)| *sid == id && slide.opening());
        file_pane.update(cx, |r, cx| {
            r.set_deferred(entering, cx);
            r.open(tab, pin, cx);
            r.set_visible(window.is_visible(), cx);
        });
        if standalone {
            // Publish the editor state with its layout even before Changed is delivered.
            self.workspace
                .file_panes
                .insert(id, file_pane.read(cx).state.clone());
            if same_bot
                && self.workspace.tab_of(id).is_none()
                && let Some(bot) = origin.filter(|origin| {
                    self.workspace
                        .app_panes
                        .get(origin)
                        .is_some_and(|pane| matches!(pane, AppPane::Bot(_)))
                })
                && self.placement_project_fits(DragSource::Pane(id), bot, cx)
                && self.placement_allowed(DragSource::Pane(id), bot, Edge::Right)
            {
                self.workspace.place(id, bot, Edge::Right);
                self.fit_active_pane_width();
            }
            self.open(id, window, cx);
            return (self.workspace.active == Some(id)).then_some(file_pane);
        }
        self.files.focused = true;
        file_pane.update(cx, |r, cx| r.focus_active(window, cx));
        cx.notify();
        Some(file_pane)
    }

    pub(super) fn open_standalone_files(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file_pane) = self.file_pane_for(id, cx) else {
            return;
        };
        self.prepare_app_view(Some(id), window, cx);
        self.history.record(id);
        self.files.focused = true;
        file_pane.update(cx, |file_pane, cx| {
            file_pane.set_visible(window.is_visible(), cx)
        });
        self.select_pane(id);
        self.finish_navigation(window, cx);
    }

    /// The pane's last tab closed: it slides out, and a tab without its
    /// chat closes with it.
    pub(super) fn close_file_pane(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(file_pane) = self.files.mounted.remove(&id) else {
            return;
        };
        file_pane.update(cx, |r, cx| r.close(cx));
        let chat_hidden = file_pane.read(cx).state.chat_hidden;
        let ratio = file_pane.read(cx).state.ratio;
        self.workspace.file_panes.remove(&id);
        if self.workspace.active == Some(id) {
            self.files.focused = false;
            if !chat_hidden {
                // The closing pane stays mounted for its slide-out. Move focus
                // before it disappears, rather than leaving keys in its editor.
                self.pending_composer_focus = self.workspace.session_for_pane(id);
            }
        }
        if chat_hidden {
            // The event has no Window; use the title tabs' close path once
            // it is available, including project and focus restoration.
            cx.spawn(async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.files.mounted.contains_key(&id) {
                        return;
                    }
                    let Some(tab) = this.workspace.tab_of(id) else {
                        this.release_app_pane(id, cx);
                        this.publish_layout(cx);
                        return;
                    };
                    if this.workspace.layout(tab).is_split() {
                        this.close_pane(id, window, cx);
                    } else {
                        this.close_containing_tab(id, window, cx);
                    }
                });
            })
            .detach();
        } else if self.workspace.active == Some(id) {
            let distance = self.split_width() * ratio;
            let slide = match self.files.slide.take() {
                Some((sid, slide, _)) if sid == id => {
                    slide.retarget(0., vorkspace_ui::clock::Instant::now())
                }
                _ => PaneSlide::new(ratio, 0., distance),
            };
            self.files.slide = Some((id, slide, file_pane));
        }
        self.publish_layout(cx);
        cx.notify();
    }
    pub(super) fn resize_file_pane(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.files.drag {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.files.drag = false;
            self.save_layout(cx);
            return;
        }
        let bounds = self
            .workspace
            .active
            .and_then(|id| self.panes.split_bounds.get(&id))
            .and_then(AnchorSlot::get);
        let (Some(bounds), Some(file_pane)) = (bounds, self.active_file_pane(cx)) else {
            return;
        };
        let width = bounds.size.width.as_f32().max(1.);
        let ratio = (1. - (event.position.x - bounds.left()).as_f32() / width).clamp(0.15, 0.85);
        file_pane.update(cx, |r, cx| {
            r.state.ratio = ratio;
            cx.notify();
        });
        cx.notify();
    }
}

impl Shell {
    pub(super) fn independent_file_pane(&mut self, id: i64, cx: &mut Context<Self>) -> Option<i64> {
        let pane = self.take_file_pane(id, cx)?;
        self.workspace.open(pane);
        Some(pane)
    }

    /// On a committed chat drop, leave its file surface in the original
    /// layout slot and give the existing conversation its own movable pane.
    pub(super) fn detach_chat_from_files(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> Option<i64> {
        if self.workspace.file_panes.get(&id)?.chat_hidden {
            return None;
        }
        let pane = self.take_file_pane(id, cx)?;
        self.workspace.swap_session(id, pane);
        self.workspace.open(id);
        Some(pane)
    }

    /// A chat can be dropped on its attached file, but never on itself.
    pub(super) fn session_file_hit(&self, id: i64, position: Point<Pixels>) -> Option<Edge> {
        let state = self.workspace.file_panes.get(&id)?;
        if state.chat_hidden {
            return None;
        }
        let bounds = self.panes.split_bounds.get(&id)?.get()?;
        let width = bounds.size.width.as_f32();
        let rect = Rect {
            x: width * (1. - state.ratio),
            y: 0.,
            w: width * state.ratio,
            h: bounds.size.height.as_f32(),
        };
        let x = (position.x - bounds.left()).as_f32();
        let y = (position.y - bounds.top()).as_f32();
        (bounds.contains(&position) && x >= rect.x)
            .then(|| vorkspace_model::pane_layout::edge_from_point(x, y, rect))
    }

    fn take_file_pane(&mut self, id: i64, cx: &mut Context<Self>) -> Option<i64> {
        if self
            .workspace
            .session_for_pane(id)
            .is_some_and(|owner| self.deleting.contains(&owner))
        {
            return None;
        }
        if self.workspace.file_owners.contains_key(&id)
            || self
                .workspace
                .file_panes
                .get(&id)
                .is_some_and(|r| r.chat_hidden)
        {
            return Some(id);
        }
        let std::collections::hash_map::Entry::Occupied(file_pane) = self.files.mounted.entry(id)
        else {
            return None;
        };
        let pane = self.workspace.fresh_pane_id()?;
        let file_pane = file_pane.remove();
        self.workspace.file_owners.insert(pane, id);
        self.workspace.file_panes.remove(&id);
        self.files.mounted.insert(pane, file_pane.clone());
        self.files.slide = None;
        file_pane.update(cx, |r, cx| {
            r.state.chat_hidden = true;
            r.set_deferred(false, cx);
            cx.emit(FilePaneEvent::Changed);
            cx.notify();
        });
        self.workspace
            .file_panes
            .insert(pane, file_pane.read(cx).state.clone());
        Some(pane)
    }

    pub(super) fn open_file_pane(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.workspace.session_for_pane(id) else {
            return;
        };
        if self.deleting.contains(&owner) {
            return;
        }
        let Some(session) = self.ensure_session(owner, cx) else {
            return;
        };
        let project = session.read(cx).summary.cwd.clone();
        if !self.route_project(&project, cx) {
            return;
        }
        self.workspace.project = project;
        if let Some(bots) = &self.bots {
            bots.update(cx, |m, cx| m.close(cx));
        }
        self.navigation_revision += 1;
        self.leave_app_search(cx);
        self.workspace
            .project_focus
            .insert(self.workspace.project.clone(), id);
        self.history.record(id);
        self.files.focused = true;
        self.select_pane(id);
        self.finish_navigation(window, cx);
    }
}

#[cfg(test)]
mod tests;
