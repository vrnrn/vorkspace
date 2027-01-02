//! Pane admission, splitting, focus movement, drag placement and sash resizing.
use super::*;
use vorkspace_core::files::path_key;

// A proposed detached file pane does not have a layout ID yet.
const REVIEW_PLACEMENT_PLACEHOLDER: i64 = i64::MIN;

impl Shell {
    /// A click anywhere in a pane focuses it (PaneTree's onFocus).
    pub(super) fn focus_pane(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.active != Some(id) {
            self.open(id, window, cx);
        }
    }
    /// Close one pane of a split tab; the tab's only pane closes the tab.
    pub(super) fn close_pane(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.workspace.active;
        let before = self.active_leaves();
        if !self.workspace.close_pane(id) {
            if let Some(tab) = self.workspace.tab_of(id) {
                self.close_title_tabs(&[tab], None, window, cx);
            }
            return;
        }
        self.release_app_pane(id, cx);
        self.history
            .prune(&self.workspace.open_sessions(), self.workspace.active);
        self.navigation_revision += 1;
        self.begin_pane_motion(before);
        if self.workspace.active != active {
            if let Some(active) = self.workspace.active {
                self.open_behind_settings(window, cx, |this, window, cx| {
                    this.open(active, window, cx)
                });
            }
        } else {
            self.publish_layout(cx);
            cx.notify();
        }
    }
    pub(super) fn pane_available_width(&self) -> f32 {
        let sidebar = if self.workspace.sidebar_visible && self.pages.settings.is_none() {
            self.workspace.right_panel_width
        } else {
            0.
        };
        let expected = (self.window.viewport_width - self.classic_rail_width() - sidebar).max(0.);
        let room = self.panes.viewport.get().map_or(expected, |bounds| {
            (bounds.size.width.as_f32() + self.task_panel.painted).min(expected)
        });
        (room - self.docked_task_panel_width()).max(0.)
    }

    /// The sidebar is a persistent user toggle, so a split only gets the
    /// room left beside it. The task panel gives its room to a split.
    pub(super) fn pane_admission_width(&self) -> f32 {
        self.pane_available_width() + self.docked_task_panel_width()
    }

    pub(super) fn pane_layout_allowed(&self, before: &PaneNode, after: &PaneNode) -> bool {
        let session =
            |id| id != REVIEW_PLACEMENT_PLACEHOLDER && self.workspace.counts_toward_pane_limit(id);
        let old_stack = before.max_session_stack(session);
        let new_stack = after.max_session_stack(session);
        let stack_ok = new_stack <= MAX_SESSION_STACK
            || (old_stack > MAX_SESSION_STACK && new_stack < old_stack);
        let available = self.pane_admission_width();
        let old_width = before.minimum_width(MIN_CHAT_WIDTH);
        let new_width = after.minimum_width(MIN_CHAT_WIDTH);
        stack_ok && new_width <= available.max(old_width) + 0.5
    }

    pub(super) fn fit_active_pane_width(&mut self) {
        let width = self.pane_available_width();
        if let Some(tab) = self.workspace.active_tab()
            && let Some(layout) = self.workspace.layouts.get_mut(&tab)
        {
            let width = width.max(layout.minimum_width(MIN_CHAT_WIDTH));
            layout.fit_width(width, MIN_CHAT_WIDTH);
        }
    }

    pub(super) fn placement_allowed(&self, source: DragSource, target: i64, edge: Edge) -> bool {
        let Some(tab) = self.workspace.tab_of(target) else {
            return false;
        };
        let before = self.workspace.layout(tab);
        let id = source.session();
        let after = match source {
            DragSource::Tab(source_tab) => {
                if source_tab == tab {
                    return false;
                }
                before.place_layout(self.workspace.layout(source_tab), target, edge)
            }
            DragSource::File(owner)
                if self.workspace.file_owners.contains_key(&owner)
                    || self
                        .workspace
                        .file_panes
                        .get(&owner)
                        .is_some_and(|r| r.chat_hidden) =>
            {
                before.place_pane(owner, target, edge)
            }
            DragSource::File(_) => before.place_pane(REVIEW_PLACEMENT_PLACEHOLDER, target, edge),
            DragSource::Pane(owner)
                if self
                    .workspace
                    .file_panes
                    .get(&owner)
                    .is_some_and(|r| !r.chat_hidden) =>
            {
                let base = before.replace_leaf(owner, REVIEW_PLACEMENT_PLACEHOLDER);
                let target = if target == owner {
                    REVIEW_PLACEMENT_PLACEHOLDER
                } else {
                    target
                };
                base.place_pane(owner, target, edge)
            }
            DragSource::Title(id) => before.pull_out(id, target, edge),
            _ => before.place_pane(id, target, edge),
        };
        let adds_pane = after.leaf_ids().len() > before.leaf_ids().len();
        if matches!(edge, Edge::Left | Edge::Right)
            && adds_pane
            && after.minimum_width(MIN_CHAT_WIDTH) > self.pane_admission_width() + 0.5
        {
            return false;
        }
        self.pane_layout_allowed(&before, &after)
    }

    pub(super) fn split_allowed(
        &self,
        before: &PaneNode,
        target: i64,
        dir: SplitDir,
        id: i64,
    ) -> bool {
        let after = before.split_pane(target, dir, id);
        (dir != SplitDir::Right
            || after.minimum_width(MIN_CHAT_WIDTH) <= self.pane_admission_width() + 0.5)
            && self.pane_layout_allowed(before, &after)
    }

    pub(super) fn reject_pane_placement(&mut self, cx: &mut Context<Self>) {
        self.error = Some(PANE_LIMIT_MESSAGE.into());
        cx.notify();
    }
    /// cmd-d / shift-cmd-d: a new session beside the focused pane, with the
    /// focused session's provider.
    pub(super) fn split_session(&mut self, dir: SplitDir, cx: &mut Context<Self>) {
        let Some(focused) = self.workspace.active else {
            return;
        };
        let Some(tab) = self.workspace.tab_of(focused) else {
            return;
        };
        let before = self.workspace.layout(tab);
        let project = self.focused_folder(cx);
        if project.is_empty() {
            self.open_project(cx);
            return;
        }
        if !self.split_allowed(&before, focused, dir, i64::MAX) {
            self.reject_pane_placement(cx);
            return;
        }
        let kind = self
            .workspace
            .active
            .and_then(|id| self.sessions.get(&id))
            .map_or_else(
                || self.default_kind(),
                |s| Kind::from_id(&s.read(cx).summary.provider),
            );
        let navigation_revision = self.navigation_revision;
        let target = Some(focused);
        let store = self.store.clone();
        let cwd = project.to_owned();
        let settings = self.new_chat_settings(kind, cx);
        let mut install = self.session_install(cx);
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store)?;
            let summary = store.create_direct_session(kind.id(), &cwd, None, &settings)?;
            install.track(summary.id);
            Ok::<_, String>((summary, settings, install))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings, mut install)) => {
                    let id = summary.id;
                    let Some(view) = this.install_prepared(summary, &install, cx) else {
                        this.session_install_failed(cx);
                        return;
                    };
                    view.update(cx, |view, cx| view.seed_new_settings(settings, cx));
                    this.publish_prepared(&view, Some(&mut install), cx);
                    this.finish_split_placement(id, (target, navigation_revision, dir), window, cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether a placement the user did not make themself keeps the layout in
    /// one project. A tab may be keyed by a global pane such as a Bot while one of its
    /// siblings binds the layout to a project. Check the entire dragged tab.
    pub(super) fn placement_project_fits(&self, source: DragSource, target: i64, cx: &App) -> bool {
        let Some(project) = self.app_layout_scope(target, cx) else {
            return true;
        };
        match source {
            DragSource::Tab(tab) => {
                self.split_project_fits(&self.workspace.layout(tab), project, cx)
            }
            _ => self
                .pane_project(source.session(), cx)
                .is_none_or(|owner| path_key(owner) == path_key(project)),
        }
    }

    fn split_project_fits(&self, layout: &PaneNode, project: &str, cx: &App) -> bool {
        let project = path_key(project);
        layout.leaf_ids().into_iter().all(|id| {
            self.pane_project(id, cx)
                .is_none_or(|owner| path_key(owner) == project)
        })
    }

    #[cfg(test)]
    pub(super) fn finish_split_creation(
        &mut self,
        summary: Session,
        request: (Option<i64>, u64, SplitDir),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = summary.id;
        let mut install = self.session_install(cx);
        if let Some(view) = self.install_prepared(summary, &install, cx) {
            self.publish_prepared(&view, Some(&mut install), cx);
            self.finish_split_placement(id, request, window, cx);
        }
    }

    fn finish_split_placement(
        &mut self,
        id: i64,
        request: (Option<i64>, u64, SplitDir),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (target, navigation_revision, dir) = request;
        let project = self.session_metadata(id, cx).summary.cwd.clone();
        self.directory.promote(id);
        if self.navigation_revision != navigation_revision || self.workspace.active != target {
            // The user navigated while creation was in flight. Keep the new
            // blank session reachable without stealing the newer focus.
            let active = self.workspace.active;
            self.workspace.open(id);
            self.workspace.active = active;
            self.publish_layout(cx);
            cx.notify();
            return;
        }
        let Some(target) = target else {
            return;
        };
        let Some(tab) = self.workspace.tab_of(target) else {
            return;
        };
        let layout = self.workspace.layout(tab);
        let fits = self.split_allowed(&layout, target, dir, id);
        let before = if fits {
            let before = self.active_leaves();
            self.workspace.split(id, dir);
            Some(before)
        } else {
            self.workspace.open(id);
            None
        };
        if path_key(&project) != path_key(&self.workspace.project) {
            self.restore_app_layout_scope(id, cx);
        }
        if let Some(before) = before {
            self.fit_active_pane_width();
            self.begin_pane_motion(before);
        }
        self.activate_session(id, window, cx);
        if !fits {
            self.reject_pane_placement(cx);
        }
    }
    pub(super) fn focus_neighbor(
        &mut self,
        dir: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.workspace.neighbor(dir) {
            self.files.focused = false;
            self.open(id, window, cx);
        }
    }
    pub(super) fn active_leaves(&self) -> Vec<LayoutLeaf> {
        self.workspace
            .active_tab()
            .map(|tab| self.workspace.layout(tab).leaves())
            .unwrap_or_default()
    }
    /// Animate the active tab from `before` to its current tree. New panes
    /// enter from the outer edge they sit on, or open from their middle.
    pub(super) fn begin_pane_motion(&mut self, before: Vec<LayoutLeaf>) {
        let Some(tab) = self.workspace.active_tab() else {
            return;
        };
        let after = self.workspace.layout(tab).leaves();
        if (after.len() < 2 && before.len() < 2) || before.is_empty() {
            self.panes.motion = None;
            return;
        }
        let (width, height) = self.panes.bounds.get().map_or((800., 600.), |b| {
            (b.size.width.as_f32(), b.size.height.as_f32())
        });
        let mut from = HashMap::new();
        let mut entering = HashMap::new();
        let mut travel: f32 = 0.;
        for leaf in &after {
            // A spot that shows another of its panes stays where it is.
            let start = match before
                .iter()
                .find(|b| b.id == leaf.id)
                .or_else(|| before.iter().find(|b| b.rect == leaf.rect))
            {
                Some(old) => old.rect,
                None => {
                    let (edge, start) = enter_from(leaf);
                    entering.insert(leaf.id, edge);
                    start
                }
            };
            travel = travel.max(
                ((start.w - leaf.rect.w).abs() * width)
                    .max((start.h - leaf.rect.h).abs() * height)
                    .max((start.x - leaf.rect.x).abs() * width)
                    .max((start.y - leaf.rect.y).abs() * height),
            );
            from.insert(leaf.id, start);
        }
        // A closed pane slides back out the way a new one comes in. One that
        // moved to another tab is shown there instead.
        let open = self.workspace.open_sessions();
        let leaving: Vec<_> = before
            .iter()
            .filter(|old| {
                !after
                    .iter()
                    .any(|leaf| leaf.id == old.id || leaf.rect == old.rect)
                    && !open.contains(&old.id)
                    && self.sessions.contains_key(&old.id)
            })
            .map(|old| {
                let (edge, to) = enter_from(old);
                travel = travel.max((old.rect.w * width).max(old.rect.h * height) * 0.5);
                (*old, edge, to)
            })
            .collect();
        if travel < 1. {
            self.panes.motion = None;
            return;
        }
        let header = match (before.len() > 1, after.len() > 1) {
            (false, true) => Some(true),
            (true, false) => Some(false),
            _ => None,
        };
        self.panes.motion = Some(PaneMotion {
            tab,
            from,
            entering,
            leaving,
            header,
            slide: PaneSlide::new(0., 1., travel),
        });
    }
    #[cfg(test)]
    pub(super) fn shown_panes_for_test(&self) -> Vec<i64> {
        self.active_leaves().iter().map(|leaf| leaf.id).collect()
    }

    /// The tab that shares the view when the tab on screen is dropped onto it:
    /// the last one visited, or else its neighbour in the strip.
    pub(super) fn split_partner(&self, tab: TabId, cx: &App) -> Option<TabId> {
        let tabs = self.visible_tabs(cx);
        let visited = self
            .history
            .back
            .iter()
            .rev()
            .filter_map(|id| self.workspace.tab_of(*id))
            .find(|other| *other != tab && tabs.contains(other));
        visited.or_else(|| {
            let at = tabs.iter().position(|other| *other == tab)?;
            tabs[..at].last().or_else(|| tabs.get(at + 1)).copied()
        })
    }

    /// A tab dropped on its own pane splits with its partner instead.
    pub(super) fn drop_target(&self, source: DragSource, target: i64, cx: &App) -> i64 {
        match source {
            DragSource::Tab(tab) if self.workspace.tab_of(target) == Some(tab) => self
                .split_partner(tab, cx)
                .map_or(target, |partner| self.workspace.tab_focus(partner)),
            _ => target,
        }
    }

    /// Split Right and Split Down in a tab's menu: the drop, without the drag.
    pub(super) fn split_with_tab(
        &mut self,
        tab: TabId,
        edge: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.workspace.active else {
            return;
        };
        self.leave_settings(window, cx);
        self.panes.drag = Some(PaneDrag {
            source: DragSource::Tab(tab),
            start: Point::default(),
            position: Point::default(),
            active: true,
            over: Some((target, edge)),
            insert: None,
            join: None,
        });
        self.finish_pane_drag(window, cx);
    }

    /// The pane under a point and the edge it would take, in the active tab.
    pub(super) fn pane_hit(&self, position: Point<Pixels>) -> Option<(i64, Edge)> {
        let (id, x, y, rect) = self.pane_at(position)?;
        Some((
            id,
            vorkspace_model::pane_layout::edge_from_point(x, y, rect),
        ))
    }

    /// The pane whose title is under a point. A lone pane shows none.
    pub(super) fn title_hit(&self, position: Point<Pixels>) -> Option<i64> {
        let tab = self.workspace.active_tab()?;
        let (id, _, y, rect) = self.pane_at(position)?;
        (self.workspace.layout(tab).is_split() && y - rect.y < PANE_HEADER_HEIGHT).then_some(id)
    }

    /// Whether a drop on `target`'s title can share its spot. A tab that holds
    /// several panes cannot, so spots stay one level deep.
    pub(super) fn join_allowed(&self, source: DragSource, target: i64) -> bool {
        let id = source.session();
        let single = |tab| !self.workspace.layout(tab).is_split();
        !self.workspace.spot(target).contains(&id)
            && match source {
                DragSource::Tab(tab) => single(tab),
                // A chat with its file beside it is dragged by either one.
                DragSource::File(id) => self
                    .workspace
                    .file_panes
                    .get(&id)
                    .is_some_and(|files| files.chat_hidden),
                _ => true,
            }
    }

    fn pane_at(&self, position: Point<Pixels>) -> Option<(i64, f32, f32, Rect)> {
        if self
            .panes
            .viewport
            .get()
            .is_none_or(|bounds| !bounds.contains(&position))
        {
            return None;
        }
        let bounds = self.panes.bounds.get()?;
        if !bounds.contains(&position) {
            return None;
        }
        let tab = self.workspace.active_tab()?;
        let (w, h) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
        let (x, y) = (
            (position.x - bounds.left()).as_f32(),
            (position.y - bounds.top()).as_f32(),
        );
        self.workspace
            .layout(tab)
            .leaves()
            .into_iter()
            .find_map(|leaf| {
                let r = Rect {
                    x: leaf.rect.x * w,
                    y: leaf.rect.y * h,
                    w: leaf.rect.w * w,
                    h: leaf.rect.h * h,
                };
                (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
                    .then_some((leaf.id, x, y, r))
            })
    }
    /// titleTabDropFromPoint: the strip slot nearest the pointer.
    pub(super) fn tab_insert_at(&self, position: Point<Pixels>, cx: &App) -> Option<usize> {
        let strip = self.tabs.scroll.bounds();
        if !strip.contains(&position) {
            return None;
        }
        let count = self.visible_tabs(cx).len();
        let bounds: Vec<_> = (0..count)
            .filter_map(|ix| self.tabs.scroll.bounds_for_item(ix))
            .collect();
        if bounds.len() != count {
            return Some(count);
        }
        Some(
            bounds
                .iter()
                .position(|b| position.x < b.center().x)
                .unwrap_or(count),
        )
    }
    pub(super) fn move_pane_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.panes.drag.as_ref() else {
            return;
        };
        if matches!(drag.source, DragSource::Tab(_)) {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.cancel_pane_drag(cx);
            return;
        }
        let source = drag.source;
        let start = drag.start;
        let delta = event.position - start;
        if !drag.active && delta.x.as_f32().hypot(delta.y.as_f32()) < 5. {
            return;
        }
        let insert = match source {
            DragSource::Pane(_) | DragSource::Title(_) | DragSource::File(_) => {
                self.tab_insert_at(event.position, cx)
            }
            _ => None,
        };
        let title = self.title_hit(event.position).filter(|_| insert.is_none());
        let join = title.filter(|target| self.join_allowed(source, *target));
        // Letting go over its own title leaves a pane where it was.
        let home = title.is_some_and(|id| self.workspace.spot(id).contains(&source.session()));
        let over = if insert.is_some() || join.is_some() || home {
            None
        } else {
            self.pane_hit(event.position)
                .and_then(|(id, edge)| {
                    if id != source.session()
                        || matches!(source, DragSource::Title(_))
                        || matches!(source, DragSource::File(id) if self.workspace.file_panes.get(&id).is_some_and(|r| !r.chat_hidden))
                    {
                        Some((id, edge))
                    } else if matches!(source, DragSource::Pane(_)) {
                        self.session_file_hit(id, event.position).map(|edge| (id, edge))
                    } else {
                        None
                    }
                })
        };
        let drag = self.panes.drag.as_mut().unwrap();
        if !drag.active && matches!(source, DragSource::Session(_)) {
            self.sidebar.skip_session_click = true;
        }
        drag.active = true;
        // A task pulled out of the floating panel needs the panes under it.
        self.task_panel.floating = false;
        drag.position = event.position;
        drag.over = over;
        drag.join = join;
        if drag.insert != insert {
            drag.insert = insert;
            self.tabs_frame.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }
    pub(super) fn cancel_pane_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.panes.drag.take() {
            if drag.insert.is_some() {
                self.tabs_frame.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        }
    }
    pub(super) fn finish_pane_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut drag) = self.panes.drag.take() else {
            return;
        };
        self.tabs_frame.update(cx, |_, cx| cx.notify());
        cx.notify();
        if !drag.active {
            return;
        }
        if let Some(target) = drag.join.take() {
            self.join_panes(drag.source, target, window, cx);
            return;
        }
        if let Some((target, _)) = &mut drag.over {
            *target = self.drop_target(drag.source, *target, cx);
        }
        if let Some((target, edge)) = drag.over
            && drag.insert.is_none()
            && !self.placement_allowed(drag.source, target, edge)
        {
            self.reject_pane_placement(cx);
            return;
        }
        let mut before = self.active_leaves();
        let id = drag.source.session();
        let mut over = drag.over;
        if matches!(drag.source, DragSource::Pane(_))
            && (over.is_some() || drag.insert.is_some())
            && let Some(file_pane) = self.detach_chat_from_files(id, cx)
        {
            // The file keeps the old pane's place while the chat moves.
            for leaf in &mut before {
                if leaf.id == id {
                    leaf.id = file_pane;
                }
            }
            if let Some((target, _)) = &mut over
                && *target == id
            {
                *target = file_pane;
            }
        }
        match (drag.source, over, drag.insert) {
            (DragSource::File(_), over, insert) if over.is_some() || insert.is_some() => {
                let Some(id) = self.independent_file_pane(id, cx) else {
                    return;
                };
                if let Some(to) = insert {
                    self.workspace.detach(id, self.workspace.tabs.len());
                    self.reorder_title_tab(&id, to, cx);
                    self.panes.motion = None;
                } else if let Some((target, edge)) = over {
                    self.workspace.place(id, target, edge);
                    self.begin_pane_motion(before);
                }
            }
            (DragSource::Pane(_) | DragSource::Title(_), _, Some(to)) => {
                let tabs = self.visible_tabs(cx);
                let session_index = tabs
                    .get(to)
                    .copied()
                    .and_then(|next| self.workspace.tabs.iter().position(|id| *id == next))
                    .unwrap_or(self.workspace.tabs.len());
                if matches!(drag.source, DragSource::Pane(_)) {
                    self.workspace.detach_spot(id, session_index);
                } else {
                    self.workspace.detach(id, session_index);
                }
                self.reorder_title_tab(&id, to, cx);
                self.panes.motion = None;
            }
            (DragSource::Tab(tab), Some((target, edge)), _) => {
                self.workspace.place_tab(tab, target, edge);
                self.begin_pane_motion(before);
            }
            (DragSource::Title(id), Some((target, edge)), _) => {
                self.workspace.pull_out(id, target, edge);
                self.begin_pane_motion(before);
            }
            (DragSource::Pane(_) | DragSource::Session(_), Some((target, edge)), _) => {
                self.workspace.place(id, target, edge);
                self.begin_pane_motion(before);
            }
            _ => return,
        }
        self.fit_active_pane_width();
        self.history
            .prune(&self.workspace.open_sessions(), self.workspace.active);
        if let Some(active) = self.workspace.active {
            self.open(active, window, cx);
        }
    }
    /// Put the dragged pane, or every pane in its spot, behind `target`'s title.
    pub(super) fn join_panes(
        &mut self,
        source: DragSource,
        target: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.join_allowed(source, target) {
            return;
        }
        let before = self.active_leaves();
        let mut id = source.session();
        match source {
            // Its file keeps the old place while the chat moves.
            DragSource::Pane(_) | DragSource::Title(_) => {
                self.detach_chat_from_files(id, cx);
            }
            DragSource::File(_) => match self.independent_file_pane(id, cx) {
                Some(pane) => id = pane,
                None => return,
            },
            DragSource::Tab(_) | DragSource::Session(_) => {}
        }
        let moving = match source {
            DragSource::Pane(_) => self.workspace.spot(id),
            _ => vec![id],
        };
        self.workspace.join(&moving, id, target);
        self.finish_placement(before, window, cx);
    }

    fn finish_placement(
        &mut self,
        before: Vec<LayoutLeaf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_pane_motion(before);
        self.fit_active_pane_width();
        self.history
            .prune(&self.workspace.open_sessions(), self.workspace.active);
        if let Some(active) = self.workspace.active {
            self.open(active, window, cx);
        }
    }

    pub(super) fn drag_sash(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(sash) = self.panes.sash.as_ref() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.release_resizes(cx);
            return;
        }
        let Some(target) = self.sash_target() else {
            return;
        };
        let Some(bounds) = self.panes.bounds.get() else {
            return;
        };
        let g = sash.group;
        let (at, origin) = if sash.dir == SplitDir::Right {
            let origin = bounds.left().as_f32() + g.x * bounds.size.width.as_f32();
            (event.position.x.as_f32(), origin)
        } else {
            let origin = bounds.top().as_f32() + g.y * bounds.size.height.as_f32();
            (event.position.y.as_f32(), origin)
        };
        let ResizeTarget::Sash { span, .. } = target else {
            return;
        };
        self.drag_resize(target, (at - origin) / span.max(1.), cx);
    }
    pub(super) fn sash_target(&self) -> Option<ResizeTarget> {
        let sash = self.panes.sash.as_ref()?;
        let bounds = self.panes.bounds.get()?;
        let span = if sash.dir == SplitDir::Right {
            sash.group.w * bounds.size.width.as_f32()
        } else {
            sash.group.h * bounds.size.height.as_f32()
        };
        Some(ResizeTarget::Sash {
            tab: sash.tab,
            path: sash.path.clone(),
            index: sash.index,
            span,
        })
    }
    /// The target's current size, the range it rests in, and pixels per unit.
    pub(super) fn resize_extent(&self, target: &ResizeTarget) -> Option<(f32, f32, f32, f32)> {
        Some(match target {
            ResizeTarget::ProjectRail => {
                let (min, max) = (self.open_rail_floor(), crate::workspace::PROJECT_RAIL_MAX);
                (self.workspace.project_rail_width.max(min), min, max, 1.)
            }
            ResizeTarget::Sidebar => {
                let (min, max) = (
                    crate::file_tools::explorer::WIDTH_MIN,
                    crate::file_tools::explorer::WIDTH_MAX,
                );
                let max = max.min((self.window.viewport_width * 0.5).floor()).max(min);
                (self.workspace.right_panel_width, min, max, 1.)
            }
            ResizeTarget::Sash {
                tab,
                path,
                index,
                span,
            } => {
                let (at, min, max) = self
                    .workspace
                    .layout(*tab)
                    .horizontal_sash_range(path, *index, *span, MIN_CHAT_WIDTH)
                    .or_else(|| self.workspace.sash_range(*tab, path, *index))?;
                (at, min, max, span.max(1.))
            }
        })
    }
    pub(super) fn set_resize(&mut self, target: &ResizeTarget, value: f32) {
        match target {
            ResizeTarget::ProjectRail => self.workspace.project_rail_width = value,
            ResizeTarget::Sidebar => self.workspace.right_panel_width = value,
            ResizeTarget::Sash {
                tab,
                path,
                index,
                span,
            } => {
                let value = self
                    .workspace
                    .layout(*tab)
                    .horizontal_sash_range(path, *index, *span, MIN_CHAT_WIDTH)
                    .map_or(value, |(_, min, max)| value.clamp(min, max));
                self.workspace.place_sash(*tab, path, *index, value)
            }
        }
    }
    /// Follows the pointer to `value`, stopping at the target's limits. The
    /// moment the drag hits one, the edge knocks a little past it and springs
    /// back, harder the faster it arrived.
    pub(super) fn drag_resize(&mut self, target: ResizeTarget, value: f32, cx: &mut Context<Self>) {
        if let Some((settling, settle)) = self.resize_settle.take() {
            if settling == target {
                self.resize_settle = Some((settling, settle));
            } else {
                self.set_resize(&settling, settle.target());
            }
        }
        let Some((_, min, max, scale)) = self.resize_extent(&target) else {
            return;
        };
        let clamped = value.clamp(min, max);
        let pressing = (value - clamped).abs() * scale > 0.5;
        let to = if matches!(target, ResizeTarget::Sash { .. }) {
            clamped
        } else {
            clamped.round()
        };
        if pressing && !self.resize_pinned {
            let past = (value - clamped).abs() * scale;
            let overshoot = (past * 0.4).clamp(3., 8.) * (value - clamped).signum() / scale;
            self.resize_settle = Some((target.clone(), ResizeSettle::hit(to, overshoot, scale)));
        } else if !pressing {
            self.resize_settle = None;
        }
        self.resize_pinned = pressing;
        if self.resize_settle.is_none() {
            self.set_resize(&target, to);
        }
        cx.notify();
    }
    /// Ends every resize in progress; a bounce under way plays out.
    pub(super) fn release_resizes(&mut self, cx: &mut Context<Self>) -> bool {
        let any = [
            self.panes.sash.take().is_some(),
            self.sidebar.resize.take().is_some(),
            self.rail.drag.take().is_some(),
        ]
        .contains(&true);
        self.resize_pinned = false;
        if any {
            self.save_settled_layout(cx);
            cx.notify();
        }
        any
    }
    /// Saves the layout with any bouncing resize at its resting size.
    pub(super) fn save_settled_layout(&mut self, cx: &mut Context<Self>) {
        let Some((target, settle)) = self.resize_settle.take() else {
            self.save_layout(cx);
            return;
        };
        let shown = self.resize_extent(&target).map(|extent| extent.0);
        self.set_resize(&target, settle.target());
        self.save_layout(cx);
        if let Some(shown) = shown {
            self.set_resize(&target, shown);
        }
        self.resize_settle = Some((target, settle));
    }
    pub(super) fn tick_resize_settle(&mut self, window: &mut Window) {
        let Some((target, settle)) = &self.resize_settle else {
            return;
        };
        let (value, done) = settle.at(vorkspace_ui::clock::Instant::now());
        let target = target.clone();
        self.set_resize(&target, value);
        if done {
            self.resize_settle = None;
        } else {
            window.request_animation_frame();
        }
    }
}
