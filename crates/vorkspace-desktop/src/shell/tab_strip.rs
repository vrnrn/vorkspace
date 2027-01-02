//! The tab strip: labels, close rules, and dragging.
use super::*;
use crate::controls::tab_drag;
use vorkspace_ui::radius;

// Resolve on hover only. A completed assignment releases its reservation so
// the user can type again, but the original Bot still owns the work record.
fn session_tab_hint(
    roster: &vorkspace_core::bot::Roster,
    id: i64,
    title: &SharedString,
) -> Option<SharedString> {
    let owner = roster.of_task(id)?;
    let ticket = owner
        .tasks
        .iter()
        .find(|task| task.session == id)
        .and_then(|task| task.ticket.as_deref());
    Some(match ticket {
        Some(ticket) => format!("{ticket} · {} · {title}", owner.label()).into(),
        None => format!("{} · {title}", owner.label()).into(),
    })
}

struct TabSizing {
    selected: Option<TabId>,
    width: f32,
    floor: f32,
    scale: f32,
}
struct TabStripGeometry {
    sizing: TabSizing,
    extra: HashMap<TabId, f32>,
    insert: Option<usize>,
    count: usize,
    viewport: f32,
    show_new: bool,
    show_switcher: bool,
    all_tabs: Vec<TabId>,
    new_tab_lead: f32,
}

impl TabSizing {
    fn snap(&self, x: f32) -> f32 {
        (x * self.scale).floor() / self.scale
    }
    fn base_width(&self, tab: &TabId) -> f32 {
        self.snap(if self.selected.as_ref() == Some(tab) {
            self.floor
        } else {
            self.width
        })
    }
}
impl TabStripGeometry {
    fn tab_width(&self, tab: &TabId) -> f32 {
        self.sizing.base_width(tab) + self.extra.get(tab).copied().unwrap_or(0.)
    }
}

impl Shell {
    pub(super) fn close_other_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.workspace.active_tab() else {
            return;
        };
        let tabs = self
            .visible_tabs(cx)
            .into_iter()
            .filter(|tab| *tab != active)
            .collect::<Vec<_>>();
        self.close_title_tabs(&tabs, Some(active), window, cx);
    }
    pub(super) fn activate_tab(
        &mut self,
        slot: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.visible_tabs(cx);
        let index = if slot < 0 {
            tabs.len().saturating_sub(1)
        } else {
            slot as usize
        };
        if let Some(tab) = tabs.get(index) {
            self.leave_settings(window, cx);
            self.open_title_tab(tab, window, cx);
        }
    }
    /// A mixed tab heads with its focused pane and names the other panes on
    /// subsequent lines as focus moves.
    pub(super) fn tab_copy(&self, tab: i64, cx: &App) -> TabCopy {
        let focus = self.workspace.tab_focus(tab);
        let file_pane = |id: &i64| {
            self.workspace
                .file_panes
                .get(id)
                .filter(|r| !r.tabs.is_empty())
        };
        let mut leaves = self.workspace.layout(tab).leaf_ids();
        // Focused first when choosing the fallback session and file labels.
        if let Some(ix) = leaves.iter().position(|id| *id == focus) {
            let id = leaves.remove(ix);
            leaves.insert(0, id);
        }
        // A chat closed beside its file leaves only the file pane.
        let sessions: Vec<i64> = leaves
            .iter()
            .copied()
            .filter(|id| !file_pane(id).is_some_and(|r| r.chat_hidden))
            .filter(|id| self.has_session(*id, cx))
            .collect();
        let app = |id: &i64| {
            self.workspace
                .app_panes
                .get(id)
                .is_some_and(|pane| !matches!(pane, crate::workspace::AppPane::Files { .. }))
        };
        let app_focused = app(&focus);
        let app_panes = leaves.iter().filter(|id| app(id)).count();
        let mut files = Vec::new();
        for id in &leaves {
            if let Some(r) = file_pane(id) {
                let mut labels = r.tabs.iter().map(|t| t.label());
                let active = r.tabs.get(r.active).map(|t| t.label());
                for label in active.into_iter().chain(&mut labels) {
                    if !files.contains(&label) {
                        files.push(label);
                    }
                }
            }
        }
        let file_panes = leaves.iter().filter(|id| file_pane(id).is_some()).count();
        let multi_pane = sessions.len() + app_panes + file_panes > 1;
        let session_focused = sessions.first() == Some(&focus);
        let file_focused = !app_focused
            && (!session_focused || (self.tab_file_focused(tab) && file_pane(&focus).is_some()));
        let title = |id: &i64| {
            let title = self.session_metadata(*id, cx).display_title();
            if title == "New session" {
                String::new()
            } else {
                title
            }
        };
        let conversation = sessions.first().map(title).unwrap_or_default();
        let file = files.first().cloned().unwrap_or_default();
        let untitled = "New session".to_owned();
        let headline = if app_focused {
            self.pane_title(focus, cx)
        } else if multi_pane && file_focused && !file.is_empty() {
            file
        } else {
            [conversation, file]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| untitled.clone())
        };
        // Preserve layout order, with a chat before its file side.
        let mut panes = Vec::new();
        for id in self.workspace.layout(tab).leaf_ids() {
            if sessions.contains(&id) {
                let session = self.session_metadata(id, cx);
                let lit = session.responding()
                    || session.needs_approval()
                    || self.workspace.unseen_finished.contains_key(&id);
                let title = title(&id);
                panes.push(TabPane {
                    key: (id, false),
                    title: if title.is_empty() {
                        untitled.clone()
                    } else {
                        title
                    },
                    mark: PaneMark::Session(session.summary.provider.clone(), lit.then_some(id)),
                });
            }
            if app(&id) {
                panes.push(TabPane {
                    key: (id, false),
                    title: self.pane_title(id, cx),
                    mark: self.app_pane_mark(id, cx),
                });
            }
            if let Some(r) = file_pane(&id)
                && let Some(t) = r.tabs.get(r.active)
            {
                panes.push(TabPane {
                    key: (id, true),
                    title: t.label(),
                    mark: PaneMark::File(t.label()),
                });
            }
        }
        let focused = (focus, file_focused && file_pane(&focus).is_some());
        let focus = panes.iter().position(|p| p.key == focused).unwrap_or(0);
        TabCopy {
            headline,
            panes,
            focus,
        }
    }
    fn app_pane_mark(&self, id: i64, cx: &App) -> PaneMark {
        if let Some(crate::workspace::AppPane::Bot(bot)) = self.workspace.app_panes.get(&id)
            && let Some(bot) = self
                .bots
                .as_ref()
                .and_then(|manager| manager.read(cx).presentation_bot(bot))
        {
            return PaneMark::Bot(crate::avatar::BotLookConfig::from_bot(&bot));
        }
        PaneMark::App(self.pane_icon(id))
    }

    /// A pane's provider, file icon, or the same custom Bot avatar as the rail.
    pub(super) fn pane_mark(&self, mark: &PaneMark, active: bool) -> AnyElement {
        let ink = content(if active { 1. } else { 0.5 });
        let side = if matches!(mark, PaneMark::Bot(_)) {
            16.
        } else {
            14.
        };
        let mark = match mark {
            PaneMark::Bot(look) => crate::avatar::avatar_with_look(*look, "idle", side),
            PaneMark::Session(provider, lit) => {
                if let Some(mark) = lit.and_then(|id| self.tab_marks.get(&id)) {
                    mark.clone()
                        .cached(StyleRefinement::default().size(px(14.)))
                        .into_any_element()
                } else if let Some(result) =
                    lit.and_then(|id| self.workspace.unseen_finished.get(&id))
                {
                    result.mark()
                } else {
                    provider_icon(provider, 14.)
                        .opacity(if active { 1. } else { 0.55 })
                        .into_any_element()
                }
            }
            PaneMark::File(name) => {
                vorkspace_ui::file_icons::file_type_icon(name, false, false, 14.)
            }
            PaneMark::App(name) => icon(name, 14.).text_color(ink).into_any_element(),
        };
        div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(mark)
            .into_any_element()
    }
    /// The focused pane's mark and title on one line.
    fn pane_headline(&self, pane: &TabPane, active: bool, hovered: bool) -> AnyElement {
        div()
            .flex_1()
            .min_w_0()
            .h(px(20.))
            .flex()
            .items_center()
            .gap(px(6.))
            .overflow_hidden()
            .text_size(px(TITLE_TAB_TEXT_SIZE))
            .text_color(content(if active || hovered { 1. } else { 0.5 }))
            .group_hover("title-tab", |s| s.text_color(content(1.)))
            .child(self.pane_mark(&pane.mark, active))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(vorkspace_ui::tab_label::tab_label(pane.title.clone())),
            )
            .into_any_element()
    }
    /// The dragged pane's title, following the pointer.
    pub(super) fn drag_ghost(&self, cx: &App) -> Option<AnyElement> {
        let drag = self.panes.drag.as_ref().filter(|d| d.active)?;
        let id = drag.source.session();
        let file_pane = (matches!(drag.source, DragSource::File(_))
            || self.workspace.file_owners.contains_key(&id))
        .then(|| self.workspace.file_panes.get(&id))
        .flatten()
        .and_then(|r| r.tabs.get(r.active));
        let (title, mark) = if let Some(tab) = file_pane {
            let title = tab.label();
            let mark = PaneMark::File(title.clone());
            (title, mark)
        } else if self.workspace.app_panes.contains_key(&id) {
            (self.pane_title(id, cx), self.app_pane_mark(id, cx))
        } else {
            let owner = self.workspace.session_for_pane(id)?;
            self.session_summary(owner, cx)?;
            let session = self.session_metadata(owner, cx);
            let title = if self.workspace.file_owners.contains_key(&id) {
                self.tab_copy(id, cx).headline
            } else {
                session.display_title()
            };
            (
                title,
                PaneMark::Session(session.summary.provider.clone(), None),
            )
        };
        Some(
            div()
                .absolute()
                .left(drag.position.x + px(14.))
                .top(drag.position.y + px(10.))
                .max_w(px(240.))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(radius::CONTROL))
                .border_1()
                .border_color(content(0.1))
                .bg(pane_fill())
                .shadow_md()
                .text_size(px(12.))
                .text_color(content(1.))
                .child(self.pane_mark(&mark, true))
                .child(div().min_w_0().truncate().child(title))
                .into_any_element(),
        )
    }
    pub(super) fn start_tab_drag(
        &mut self,
        id: TabId,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.tabs.skip_tab_click = false;
        self.close_menu(cx);
        let tabs = self.visible_tabs(cx);
        let Some(from) = tabs.iter().position(|tab| *tab == id) else {
            return;
        };
        if tabs.len() < 2 {
            return;
        }
        let Some(bounds) = tab_drag::tab_bounds(&self.tabs.scroll, tabs.len()) else {
            return;
        };
        self.tabs.drag = Some(TabDrag {
            id,
            from,
            to: from,
            origin: event.position.x,
            offset: px(0.),
            active: false,
            bounds,
            armed: false,
        });
        self.tabs_frame.update(cx, |_, cx| cx.notify());
    }
    pub(super) fn move_tab_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.tabs.drag.as_mut() else {
            return;
        };
        // A press whose release never reached the shell (the title bar can
        // swallow it) must not wake up on the next drag elsewhere.
        if event.pressed_button != Some(MouseButton::Left) {
            self.tabs.drag = None;
            self.cancel_pane_drag(cx);
            self.tabs_frame.update(cx, |_, cx| cx.notify());
            return;
        }
        let delta = event.position.x - drag.origin;
        let pulled = event.position.y.as_f32() - TITLE_BAR_HEIGHT;
        if delta.abs() < tab_drag::REORDER_THRESHOLD && !drag.active && pulled < 4. {
            return;
        }
        drag.active = true;
        self.tabs.skip_tab_click = true;
        // Once armed it stays armed until the pointer is back over the tabs.
        if pulled <= 0. {
            drag.armed = false;
        } else if pulled >= PANE_DROP_PULL {
            drag.armed = true;
        }
        if drag.armed {
            // Pulled out of the strip: the tab settles back into its slot
            // and the strip holds still while the drag targets a pane.
            drag.offset = px(0.);
            drag.to = drag.from;
        } else {
            (drag.offset, drag.to) = tab_drag::reorder_slot(&drag.bounds, drag.from, delta);
        }
        let (id, armed) = (drag.id, drag.armed);
        // The tab on screen splits with another tab. Once it holds several
        // panes, its title only follows the pointer.
        let stuck = self.workspace.active_tab() == Some(id)
            && (self.workspace.layout(id).is_split() || self.split_partner(id, cx).is_none());
        let source = DragSource::Tab(id);
        let title = self.title_hit(event.position).filter(|_| armed);
        let join = title.filter(|target| self.join_allowed(source, *target));
        let was = self.panes.drag.is_some();
        self.panes.drag = armed.then(|| PaneDrag {
            source,
            start: event.position,
            position: event.position,
            active: true,
            over: if stuck || join.is_some() {
                None
            } else {
                self.pane_hit(event.position)
            },
            insert: None,
            join,
        });
        if armed || was {
            cx.notify();
        }
        self.tabs_frame.update(cx, |_, cx| cx.notify());
    }
    pub(super) fn finish_tab_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.tabs.drag.take() {
            let onto_pane = self.panes.drag.as_ref().is_some_and(|d| {
                d.source.session() == drag.id
                    && matches!(d.source, DragSource::Tab(_))
                    && (d.over.is_some() || d.join.is_some())
            });
            if onto_pane {
                self.tabs.skip_tab_click = true;
                self.finish_pane_drag(window, cx);
            } else if drag.active {
                self.cancel_pane_drag(cx);
                self.reorder_title_tab(&drag.id, drag.to, cx);
                self.tabs.skip_tab_click = true;
                self.publish_layout(cx);
            }
            self.tabs_frame.update(cx, |_, cx| cx.notify());
        }
    }
    pub(super) fn tab_shift(&self, ix: usize) -> Pixels {
        let Some(d) = self.tabs.drag.as_ref().filter(|d| d.active) else {
            return px(0.);
        };
        tab_drag::tab_shift(&d.bounds, d.from, d.to, d.offset, ix)
    }
    pub(super) fn tabs_width(&self, window: &Window) -> f32 {
        let sidebar = self.docked_sidebar_width();
        let divider = if sidebar > 0. { 1. } else { 0. };
        let lead = self.classic_rail_width() + sidebar + divider + self.strip_lead(window);
        let trail = super::task_panel::BUTTON_ROOM;
        (window.viewport_size().width.as_f32() - lead - STRIP_TRAIL - trail).max(0.)
    }
    pub(super) fn tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.tabs.file_focus.retain(|tab, pane| {
            self.workspace.tabs.contains(tab) && self.workspace.file_panes.contains_key(pane)
        });
        self.remember_title_tab_file_focus();
        let viewport = self.tabs_width(window);
        let all_tabs = self.visible_tabs(cx);
        let count = all_tabs.len();
        let selected = self.workspace.active_tab();
        let show_switcher = count > 0 && viewport - STRIP_PAD - STRIP_NEW_TAB < count as f32 * 88.;
        let show_new = !show_switcher || viewport >= 94.;
        let reserved = STRIP_PAD
            + if show_new { STRIP_NEW_TAB } else { 0. }
            + if show_switcher { STRIP_NEW_TAB } else { 0. };
        // Move secondary tabs into the labeled switcher once they can no
        // longer keep a 24px target alongside the selected tab.
        let compact = count > 1
            && viewport < reserved + SELECTED_TAB_MIN_WIDTH + 2. + (count - 1) as f32 * 26.;
        let tabs = if compact {
            selected
                .as_ref()
                .filter(|tab| all_tabs.contains(tab))
                .or_else(|| all_tabs.first())
                .cloned()
                .into_iter()
                .collect()
        } else {
            all_tabs.clone()
        };
        let count = tabs.len();
        let insert = self.panes.drag.as_ref().and_then(|d| d.insert);
        let avail = viewport - reserved - count as f32 * 2.;
        let width = if count == 0 {
            TITLE_TAB_MAX_WIDTH
        } else {
            (avail / count as f32).clamp(0., TITLE_TAB_MAX_WIDTH)
        };
        // Give a crowded selected tab its minimum width, then divide the rest.
        let (width, floor) = if width < SELECTED_TAB_MIN_WIDTH
            && selected.is_some_and(|id| tabs.contains(&id))
            && count > 1
        {
            let floor = SELECTED_TAB_MIN_WIDTH.min(avail.max(0.));
            (((avail - floor) / (count - 1) as f32).max(0.), floor)
        } else {
            (width, width)
        };
        // Distribute leftover device pixels so +/- one tab cannot move the new-tab button.
        let scale = window.scale_factor();
        let sizing = TabSizing {
            selected,
            width,
            floor,
            scale,
        };
        let mut extra = HashMap::new();
        let mut new_tab_lead = 2.;
        if width < TITLE_TAB_MAX_WIDTH && !tabs.is_empty() {
            let used: f32 = tabs.iter().map(|tab| sizing.base_width(tab) + 2.).sum();
            let leftover = (viewport - reserved - used).max(0.);
            let units = (leftover * scale).floor() as usize;
            for i in 0..units {
                *extra.entry(tabs[i % count]).or_default() += 1. / scale;
            }
            new_tab_lead += leftover - units as f32 / scale;
        }
        let geometry = TabStripGeometry {
            sizing,
            extra,
            insert,
            count,
            viewport,
            show_new,
            show_switcher,
            all_tabs,
            new_tab_lead,
        };
        let elements = self.workspace_title_elements(&tabs, &geometry, cx);
        self.title_strip_surface(elements, geometry, cx)
    }
    fn title_tab_close_button(&self, id: i64, copy: &TabCopy, cx: &Context<Self>) -> vorkui::Div {
        div()
            .id(("close-tab", id as usize))
            .debug_selector(move || format!("close-title-tab-{id}"))
            .group("tab-close")
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label(format!("Close tab {}", copy.headline))
            .absolute()
            .right_1()
            .top(px(10.))
            .size(px(20.))
            .rounded(px(radius::SMALL))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
            .when(copy.panes.len() > 1, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("title-tab-pane-count-{id}"))
                        .text_size(px(11.))
                        .line_height(px(20.))
                        .text_color(content(0.4))
                        .group_hover("title-tab", |s| s.opacity(0.))
                        .child(copy.panes.len().to_string()),
                )
            })
            .child(
                div()
                    .absolute()
                    .top_1()
                    .left_1()
                    .size(px(12.))
                    .opacity(0.)
                    .group_hover("title-tab", |s| s.opacity(1.))
                    .child(
                        icon("close", 12.).group_hover("tab-close", |s| s.text_color(content(1.))),
                    ),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close(id, window, cx);
            }))
    }

    fn title_tab_insertion(
        &self,
        tab: vorkui::Div,
        ix: usize,
        geometry: &TabStripGeometry,
    ) -> vorkui::Div {
        tab.map(|d| {
            let bar = || {
                div()
                    .absolute()
                    .top(px(9.))
                    .h(px(22.))
                    .w(px(2.))
                    .rounded_full()
                    .bg(accent_color())
            };
            d.when(geometry.insert == Some(ix), |d| {
                d.child(bar().left(px(-2.)))
            })
            .when(
                geometry.insert == Some(geometry.count) && ix + 1 == geometry.count,
                |d| d.child(bar().right(px(-2.))),
            )
        })
    }

    fn title_tab_handlers(&self, tab: vorkui::Div, id: i64, cx: &Context<Self>) -> vorkui::Div {
        tab.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event, _, cx| this.start_tab_drag(id, event, cx)),
        )
        .on_hover(cx.listener(move |this, hovered, _, cx| {
            if *hovered {
                this.tabs.hover = Some(id);
            } else if this.tabs.hover == Some(id) {
                this.tabs.hover = None;
            }
            this.tabs_frame.update(cx, |_, cx| cx.notify());
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_menu(
                    MenuTarget::Tab(id),
                    Anchor::Point(event.position),
                    window,
                    cx,
                );
            }),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close(id, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if std::mem::take(&mut this.tabs.skip_tab_click) {
                return;
            }
            this.open_title_tab(&id, window, cx);
        }))
    }

    fn workspace_title_elements(
        &self,
        tabs: &[TabId],
        geometry: &TabStripGeometry,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        tabs.iter()
            .enumerate()
            .map(|(ix, &id)| (ix, id))
            .filter_map(|(ix, id)| {
                let copy = self.tab_copy(id, cx);
                let pane = copy.panes.get(copy.focus)?;
                let active = self.workspace.active_tab() == Some(id);
                // The press itself redraws the strip to arm tab dragging.
                // Keep its ink stable until that press is released, even if
                // hover hitboxes are being replaced during that redraw.
                let hovered = self.tabs.hover == Some(id)
                    || self
                        .tabs
                        .drag
                        .as_ref()
                        .is_some_and(|drag| drag.id == id && !drag.active);
                // A collapsed tab drops its close button, so a click anywhere
                // on it selects it; selected, it is wide enough to show it again.
                let close = active || geometry.tab_width(&id) >= TAB_CLOSE_MIN_WIDTH;
                let dragging = self
                    .tabs
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.id == id && d.active);
                let title = SharedString::from(copy.headline.as_str());
                let tab =
                    vorkspace_ui::theme::keyboard_reachable(div().id(("tab", id as usize)), true)
                        .debug_selector(move || format!("title-tab-{id}"))
                        .group("title-tab")
                        .role(Role::Tab)
                        .aria_label(title.clone())
                        // A session title can fade out long before the close
                        // button has to move. Share the full accessible name.
                        .when(
                            geometry.tab_width(&id) < TAB_CLOSE_MIN_WIDTH
                                || matches!(pane.mark, PaneMark::Session(..) | PaneMark::File(_)),
                            |d| {
                                let session =
                                    matches!(pane.mark, PaneMark::Session(..)).then(|| {
                                        (self.app_core.read(cx).bot_roster.clone(), pane.key.0)
                                    });
                                d.tooltip(move |_, cx| {
                                    let text = session
                                        .as_ref()
                                        .and_then(|(roster, id)| {
                                            session_tab_hint(
                                                roster.read(cx).committed()?,
                                                *id,
                                                &title,
                                            )
                                        })
                                        .unwrap_or_else(|| title.clone());
                                    cx.new_entity(|_| crate::controls::Tooltip(text)).into()
                                })
                            },
                        )
                        .aria_selected(active)
                        .cursor(CursorStyle::Arrow)
                        .w(px(geometry.tab_width(&id)))
                        .flex_shrink_0()
                        .h(px(TITLE_BAR_HEIGHT))
                        .relative()
                        .left(self.tab_shift(ix))
                        .flex()
                        .items_center()
                        .child(
                            title_tab_plate(active, hovered)
                                .id(("tab-plate", id as usize))
                                .debug_selector(move || format!("title-tab-plate-{id}"))
                                .relative()
                                .w_full()
                                .min_w_0()
                                // A narrow tab keeps its mark; the close button
                                // overlays it on hover instead of taking room.
                                .when(
                                    close && geometry.tab_width(&id) >= TAB_CLOSE_MIN_WIDTH,
                                    |d| d.pr_7(),
                                )
                                // Too narrow for the plate's padding: the mark sits centred.
                                .when(geometry.tab_width(&id) < 30., |d| {
                                    d.px(px(((geometry.tab_width(&id) - 14.) / 2.).max(0.)))
                                })
                                .gap(px(6.))
                                .child(self.pane_headline(pane, active, hovered)),
                        )
                        .when(close, |d| {
                            d.child(self.title_tab_close_button(id, &copy, cx))
                        })
                        .map(|d| self.title_tab_insertion(d, ix, geometry))
                        .map(|d| self.title_tab_handlers(d, id, cx));
                let element = if dragging {
                    vorkui::deferred(tab).with_priority(1).into_any()
                } else {
                    tab.into_any()
                };
                Some(element)
            })
            .collect()
    }

    fn title_strip_surface(
        &self,
        elements: Vec<AnyElement>,
        geometry: TabStripGeometry,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id("title-tab-strip")
            .debug_selector(|| "title-tab-strip".into())
            .w(px(geometry.viewport))
            .min_w_0()
            .h(px(TITLE_BAR_HEIGHT))
            .relative()
            .flex()
            .items_center()
            .overflow_hidden()
            .border_b_1()
            .border_color(crate::panel_kit::stroke())
            .child(
                div()
                    .id("session-tabs")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .track_scroll(&self.tabs.scroll)
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(STRIP_LEAD))
                    .pr(px(STRIP_TRAIL - 2.))
                    .children(elements)
                    .when(geometry.show_new, |d| {
                        d.child(
                            div()
                                .id("new-tab")
                                .debug_selector(|| "new-tab".into())
                                .group("new-tab")
                                .role(Role::Button)
                                .map(vorkspace_ui::theme::tab_reachable)
                                .aria_label("New session tab")
                                .cursor(CursorStyle::Arrow)
                                .size(px(TAB_PLATE_HEIGHT))
                                .flex_shrink_0()
                                .ml(px(geometry.new_tab_lead))
                                .rounded(px(radius::CONTROL))
                                .relative()
                                .opacity(0.65)
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.opacity(1.).bg(vorkspace_ui::fluid::hover(0.07)))
                                .child(
                                    icon("plus", 14.)
                                        .group_hover("new-tab", |s| s.text_color(content(1.))),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create(this.default_kind(), cx)
                                })),
                        )
                    })
                    .child(titlebar_drag_area().flex_1().min_w_0()),
            )
            .when(geometry.show_switcher, |d| {
                d.child(
                    icon_button("open-title-tabs", "Open tabs", "chevron-down")
                        .debug_selector(|| "open-title-tabs".into())
                        .relative()
                        .flex_shrink_0()
                        .mr(px(2.))
                        .size(px(TAB_PLATE_HEIGHT))
                        .child(self.tabs.switcher_anchor.probe())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_menu(
                                MenuTarget::Tabs(geometry.all_tabs.clone()),
                                Anchor::Slot(this.tabs.switcher_anchor.clone()),
                                window,
                                cx,
                            );
                        })),
                )
            })
            .into_any()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkspace_core::bot::{Bot, PastTask, Roster, TaskOutcome};

    #[test]
    fn tab_hint_retains_attribution_when_the_bot_releases_a_session() {
        let title: SharedString = "Build menu search".into();
        let mut roster = Roster::default();
        let bot = Bot {
            name: "Rowan".into(),
            tasks: vec![serde_json::from_value(serde_json::json!({
                "session": 42, "title": "Search", "startedAt": 10, "ticket": "T-9",
                "result": {"outcome":"done", "summary":"Ready", "finishedAt":31, "delivered":true}
            })).unwrap()],
            past_tasks: vec![PastTask {
                session: 8,
                title: "Search".into(),
                outcome: TaskOutcome::Done,
            }],
            ..Default::default()
        };
        roster.bots.push(bot);
        let hint = |id| session_tab_hint(&roster, id, &title);
        assert_eq!(hint(42).as_deref(), Some("T-9 · Rowan · Build menu search"));
        assert_eq!(hint(8).as_deref(), Some("Rowan · Build menu search"));
        assert_eq!(hint(7), None);
    }
}
