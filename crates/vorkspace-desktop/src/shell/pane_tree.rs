//! Rendering the split pane tree and its session surfaces.
use super::*;
use vorkspace_ui::radius;

const REVIEW_SIDE_BY_SIDE_MIN_WIDTH: f32 = 500.;

impl Shell {
    fn file_pane_is_compact(&self, id: i64) -> bool {
        self.panes
            .split_bounds
            .get(&id)
            .and_then(AnchorSlot::get)
            .map_or_else(|| self.pane_available_width(), |b| b.size.width.as_f32())
            < REVIEW_SIDE_BY_SIDE_MIN_WIDTH
    }

    pub(super) fn file_covers_chat(&self, id: i64, cx: &App) -> bool {
        self.files
            .mounted
            .get(&id)
            .map(|file_pane| &file_pane.read(cx).state)
            .or_else(|| {
                self.workspace
                    .file_panes
                    .get(&id)
                    .filter(|state| !state.tabs.is_empty())
            })
            .is_some_and(|state| {
                state.chat_hidden
                    || (self.workspace.active == Some(id)
                        && self.files.focused
                        && self.file_pane_is_compact(id))
            })
    }

    /// The session pane's split header: grip, title and a close button. The
    /// grip is bright on the pane in use. The header moves the chat independently of
    /// its file pane; closing a lone chat leaves the file pane in the tab.
    /// `shown` is the file pane split's progress: the header grows and fades
    /// with the slide instead of shifting the chat at once.
    pub(super) fn split_header(
        &self,
        id: i64,
        shown: f32,
        in_split: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.pane_title(id, cx);
        let file_only = self
            .workspace
            .file_panes
            .get(&id)
            .is_some_and(|files| files.chat_hidden);
        let focused = self.workspace.active == Some(id) && (file_only || !self.files.focused);
        let shared = match self.workspace.spot(id) {
            tabs if tabs.len() > 1 => tabs,
            _ => Vec::new(),
        };
        let joining = self
            .panes
            .drag
            .as_ref()
            .is_some_and(|drag| drag.active && drag.join == Some(id));
        div()
            .id(("split-chat-header", id as usize))
            .debug_selector(move || format!("split-header-{id}"))
            .h(px(36. * shown))
            .opacity(shown)
            .relative()
            .overflow_hidden()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .px_2()
            .border_b_1()
            .border_color(crate::panel_kit::stroke())
            .cursor(CursorStyle::OpenHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.files.focused = false;
                    this.focus_pane(id, window, cx);
                    this.tabs.drag = None;
                    this.panes.drag = Some(PaneDrag {
                        source: DragSource::Pane(id),
                        start: event.position,
                        position: event.position,
                        active: false,
                        over: None,
                        insert: None,
                        join: None,
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id(("drag-session-pane", id as usize))
                    .debug_selector(move || format!("drag-session-pane-{id}"))
                    .role(Role::Button)
                    .aria_label("Drag to reorder pane")
                    .w(px(20.))
                    .h(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::CONTROL))
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                    .child(icon("grip-vertical", 14.).text_color(content(if focused {
                        1.
                    } else {
                        0.5
                    }))),
            )
            .map(|d| {
                if shared.is_empty() {
                    d.child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(1.))
                            .child(title),
                    )
                } else {
                    d.child(self.spot_titles(id, shared, cx))
                }
            })
            .when(joining, |d| {
                d.child(
                    div()
                        .debug_selector(|| "join-hint".into())
                        .absolute()
                        .inset_0()
                        .bg(accent_color().opacity(0.15))
                        .border_b_2()
                        .border_color(accent_color()),
                )
            })
            .child(
                div()
                    .id(("close-chat-pane", id as usize))
                    .role(Role::Button)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .aria_label("Close pane")
                    .group("close-chat-pane")
                    .size(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::SMALL))
                    .cursor(CursorStyle::Arrow)
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                    .child(
                        icon("x", 12.)
                            .text_color(content(0.5))
                            .group_hover("close-chat-pane", |s| s.text_color(content(1.))),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if in_split {
                            this.close_pane(id, window, cx);
                        } else if let Some(file_pane) = this.files.mounted.get(&id).cloned() {
                            this.files.focused = true;
                            file_pane.update(cx, |r, cx| {
                                r.state.chat_hidden = true;
                                r.focus_active(window, cx);
                                cx.emit(crate::file_tools::file_pane::FilePaneEvent::Changed);
                            });
                        }
                    })),
            )
            .into_any_element()
    }
    /// The titles of the panes sharing one spot. Each shows its pane, and
    /// drags it out on its own.
    fn spot_titles(&self, shown: i64, tabs: Vec<i64>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(("spot-titles", shown as usize))
            .role(Role::TabList)
            .aria_label("Panes in this spot")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .overflow_hidden()
            .children(tabs.into_iter().map(|id| {
                let active = id == shown;
                let title = self.pane_title(id, cx);
                div()
                    .id(("spot-title", id as usize))
                    .debug_selector(move || format!("spot-title-{id}"))
                    .role(Role::Tab)
                    .aria_label(title.clone())
                    .aria_selected(active)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .h(px(24.))
                    .min_w_0()
                    .max_w(px(200.))
                    .px_2()
                    .rounded(px(radius::CONTROL))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(content(if active { 1. } else { 0.55 }))
                    .when(active, |d| d.bg(content(0.1)))
                    .hover(|s| s.text_color(content(1.)))
                    .child(div().min_w_0().truncate().child(title))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.files.focused = false;
                            this.focus_pane(id, window, cx);
                            this.tabs.drag = None;
                            this.panes.drag = Some(PaneDrag {
                                source: DragSource::Title(id),
                                start: event.position,
                                position: event.position,
                                active: false,
                                over: None,
                                insert: None,
                                join: None,
                            });
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus_pane(id, window, cx);
                    }))
            }))
            .into_any_element()
    }
    pub(super) fn split_width(&self) -> f32 {
        self.workspace
            .active
            .and_then(|id| self.panes.split_bounds.get(&id))
            .and_then(AnchorSlot::get)
            .map_or(800., |b| b.size.width.as_f32())
    }
    /// The card's workspace: the active tab's pane tree, or its one session.
    pub(super) fn workspace_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(id) = self.workspace.active else {
            if let Some(search) = &self.pages.search {
                return search.view.clone().into_any_element();
            }
            if self.pages.analytics.open {
                return self.analytics_page(window, cx);
            }
            return self.home_page(window, cx);
        };
        let tab = self.workspace.tab_of(id).unwrap_or(id);
        let layout = self.workspace.layout(tab);
        if layout.is_split() || self.panes.motion.as_ref().is_some_and(|m| m.tab == tab) {
            return self.scrollable_pane_tree(tab, layout, window, cx);
        }
        self.panes.scroll_focus = None;
        let hint = self.drop_hint(id, cx);
        div()
            .size_full()
            .relative()
            .child(self.panes.viewport.layout_probe())
            .child(self.panes.bounds.layout_probe())
            .child(self.session_surface(id, None, window, cx))
            .children(hint)
            .into_any_element()
    }
    /// Keep old or resized layouts intact on a scrollable canvas when they
    /// cannot fit. The controls make both axes discoverable without a trackpad.
    pub(super) fn scrollable_pane_tree(
        &mut self,
        tab: i64,
        layout: PaneNode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (view_width, view_height) = self.panes.viewport.get().map_or((800., 600.), |b| {
            (b.size.width.as_f32(), b.size.height.as_f32())
        });
        let view_width = view_width.max(1.);
        let view_height = view_height.max(1.);
        let width = view_width.max(layout.width_for_minimum(MIN_CHAT_WIDTH.min(view_width)));
        let stack = layout.max_session_stack(|id| self.workspace.counts_toward_pane_limit(id));
        let height = if stack > MAX_SESSION_STACK {
            view_height.max(
                layout.height_for_minimum(view_height / MAX_SESSION_STACK as f32, |id| {
                    self.workspace.counts_toward_pane_limit(id)
                }),
            )
        } else {
            view_height
        };
        let overflow_x = width > view_width + 0.5;
        let overflow_y = height > view_height + 0.5;
        let active = self.workspace.active.unwrap_or(tab);
        let signature = (tab, active, view_width.to_bits(), view_height.to_bits());
        if self.panes.scroll_focus != Some(signature) {
            if let Some(pane) = layout.leaves().iter().find(|p| p.id == active) {
                let mut x = self.panes.scroll.offset().x.as_f32();
                let mut y = self.panes.scroll.offset().y.as_f32();
                let left = pane.rect.x * width;
                let right = left + pane.rect.w * width;
                let top = pane.rect.y * height;
                let bottom = top + pane.rect.h * height;
                if right - left > view_width || left + x < 0. {
                    x = -left;
                } else if right + x > view_width {
                    x = view_width - right;
                }
                if bottom - top > view_height || top + y < 0. {
                    y = -top;
                } else if bottom + y > view_height {
                    y = view_height - bottom;
                }
                self.panes.scroll.set_offset(vorkui::point(
                    px(x.clamp((view_width - width).min(0.), 0.)),
                    px(y.clamp((view_height - height).min(0.), 0.)),
                ));
            }
            self.panes.scroll_focus = Some(signature);
        }
        let tree = self.pane_tree(tab, layout.leaves(), window, cx);
        let mut buttons = Vec::new();
        if overflow_x {
            buttons.push(self.pane_scroll_button(
                "pane-scroll-left",
                "Show panes to the left",
                "chevron-left",
                (view_width * 0.7, 0.),
                (view_width - width, view_height - height),
                cx,
            ));
            buttons.push(self.pane_scroll_button(
                "pane-scroll-right",
                "Show panes to the right",
                "chevron-right",
                (-view_width * 0.7, 0.),
                (view_width - width, view_height - height),
                cx,
            ));
        }
        if overflow_y {
            buttons.push(self.pane_scroll_button(
                "pane-scroll-up",
                "Show panes above",
                "chevron-up",
                (0., view_height * 0.7),
                (view_width - width, view_height - height),
                cx,
            ));
            buttons.push(self.pane_scroll_button(
                "pane-scroll-down",
                "Show panes below",
                "chevron-down",
                (0., -view_height * 0.7),
                (view_width - width, view_height - height),
                cx,
            ));
        }
        let controls = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .h(px(30.))
            .border_t_1()
            .border_color(crate::panel_kit::stroke())
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.65))
                    .child("More panes"),
            )
            .children(buttons);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("pane-viewport")
                    .debug_selector(|| "pane-viewport".into())
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(self.panes.viewport.layout_probe())
                    .child(
                        div()
                            .id("pane-scroll-area")
                            .size_full()
                            .overflow_scroll()
                            .track_scroll(&self.panes.scroll)
                            .child(div().w(px(width)).h(px(height)).flex_shrink_0().child(tree)),
                    ),
            )
            .when(overflow_x || overflow_y, |d| d.child(controls))
            .into_any_element()
    }
    pub(super) fn scroll_panes(
        &mut self,
        delta: (f32, f32),
        limit: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let offset = self.panes.scroll.offset();
        self.panes.scroll.set_offset(vorkui::point(
            px((offset.x.as_f32() + delta.0).clamp(limit.0.min(0.), 0.)),
            px((offset.y.as_f32() + delta.1).clamp(limit.1.min(0.), 0.)),
        ));
        cx.notify();
    }

    pub(super) fn pane_scroll_button(
        &self,
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        delta: (f32, f32),
        limit: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        icon_button(id, label, icon)
            .debug_selector(move || id.into())
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.bg(content(0.15)))
            .on_click(cx.listener(move |this, _, _, cx| this.scroll_panes(delta, limit, cx)))
            .on_key_down(
                cx.listener(move |this, event: &vorkui::KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space" | " ") {
                        this.scroll_panes(delta, limit, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .into_any_element()
    }
    pub(super) fn chat_pane(
        &mut self,
        chat: Option<Entity<Conversation>>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let Some(chat) = chat else {
            return div().flex_1().min_h_0();
        };
        chat.update(cx, |session, cx| session.set_classic_layout(cx));
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(chat.cached(StyleRefinement::default().size_full()))
    }

    /// The pane tree: absolutely placed panes, sashes on shared edges and a
    /// drop hint on the pane under a drag.
    pub(super) fn pane_tree(
        &mut self,
        tab: i64,
        leaves: Vec<LayoutLeaf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = self.panes.bounds.get().map_or((800., 600.), |b| {
            (b.size.width.as_f32(), b.size.height.as_f32())
        });
        let motion = match self.panes.motion.as_ref().filter(|m| m.tab == tab) {
            Some(motion) => {
                let (t, done) = motion.slide.at(vorkspace_ui::clock::Instant::now());
                if done {
                    self.panes.motion = None;
                    None
                } else {
                    window.request_animation_frame();
                    Some(t)
                }
            }
            None => {
                self.panes.motion = None;
                None
            }
        };
        let dragging = self
            .panes
            .drag
            .as_ref()
            .filter(|d| d.active && !matches!(d.source, DragSource::File(_)))
            .map(|d| d.source.session());
        let (header, leaving) = match (motion, self.panes.motion.as_ref()) {
            (Some(_), Some(m)) => (m.header, m.leaving.clone()),
            _ => (None, Vec::new()),
        };
        let t = motion.unwrap_or(1.);
        // A sliding pane holds its full size against the edge it rides; its
        // neighbours rewrap as they give way.
        let pinned = |leaf: &LayoutLeaf, edge: Edge, surface: AnyElement| {
            div()
                .absolute()
                .w(px(leaf.rect.w * size.0))
                .h(px(leaf.rect.h * size.1))
                .map(|d| match edge {
                    Edge::Left => d.top_0().right_0(),
                    Edge::Top => d.left_0().bottom_0(),
                    Edge::Right | Edge::Bottom => d.top_0().left_0(),
                })
                .flex()
                .flex_col()
                .child(surface)
        };
        let frame = |id: i64, rect: Rect| {
            div()
                .id(("pane", id as usize))
                .debug_selector(move || format!("pane-{id}"))
                .absolute()
                .left(vorkui::relative(rect.x))
                .top(vorkui::relative(rect.y))
                .w(vorkui::relative(rect.w))
                .h(vorkui::relative(rect.h))
                .overflow_hidden()
                .flex()
                .flex_col()
                .border_color(crate::panel_kit::divider())
                .when(rect.x > 0.001, |d| d.border_l_1())
                .when(rect.y > 0.001, |d| d.border_t_1())
        };
        let mut panes = Vec::with_capacity(leaves.len() + leaving.len());
        for leaf in &leaves {
            let id = leaf.id;
            let (rect, entering) = match (motion, self.panes.motion.as_ref()) {
                (Some(t), Some(m)) => (
                    m.from
                        .get(&id)
                        .copied()
                        .unwrap_or(leaf.rect)
                        .lerp(leaf.rect, t),
                    m.entering.get(&id).copied(),
                ),
                _ => (leaf.rect, None),
            };
            // A pane with its file pane keeps its header either way.
            let shown = if entering.is_some() || self.file_pane_for(id, cx).is_some() {
                1.
            } else {
                match header {
                    Some(true) => t,
                    Some(false) => 1. - t,
                    None => 1.,
                }
            };
            // Once the last neighbour has left, render the lone-pane header
            // state on this frame too, rather than flashing a full header.
            let shared = self.workspace.spot(id).len() > 1;
            let split = (leaves.len() > 1 || shared || motion.is_some()).then_some(shown);
            let surface = self.session_surface(id, split, window, cx);
            // A file on its own brings its own header, which has no room for
            // the titles of the panes behind it.
            let surface = if shared
                && self
                    .workspace
                    .file_panes
                    .get(&id)
                    .is_some_and(|files| files.chat_hidden)
            {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.split_header(id, 1., true, cx))
                    .child(div().flex_1().min_h_0().child(surface))
                    .into_any_element()
            } else {
                surface
            };
            let inactive = leaves.len() > 1 && self.workspace.active != Some(id);
            let content = match entering {
                Some(edge) => pinned(leaf, edge, surface),
                None => div().size_full().flex().flex_col().child(surface),
            };
            panes.push(
                frame(id, rect)
                    .when(
                        dragging == Some(id)
                            && self
                                .workspace
                                .file_panes
                                .get(&id)
                                .is_none_or(|r| r.chat_hidden),
                        |d| d.opacity(0.4),
                    )
                    // Establish workspace focus before the clicked editor
                    // chooses its caret or a child consumes the event.
                    .capture_any_mouse_down(cx.listener(
                        move |this, event: &MouseDownEvent, window, cx| {
                            if event.button == MouseButton::Left {
                                this.focus_pane(id, window, cx);
                            }
                        },
                    ))
                    .child(content)
                    .when(inactive, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("pane-dim-{id}"))
                                .absolute()
                                .inset_0()
                                .bg(black(0.25)),
                        )
                    })
                    .children(self.drop_hint(id, cx))
                    .into_any_element(),
            );
        }
        // Leaving panes paint over the neighbours growing into their room.
        for (leaf, edge, to) in &leaving {
            let surface = self.session_surface(leaf.id, Some(1.), window, cx);
            panes.push(
                frame(leaf.id, leaf.rect.lerp(*to, t))
                    .opacity(1. - 0.5 * t)
                    .child(pinned(leaf, *edge, surface))
                    .into_any_element(),
            );
        }
        let sashes = if motion.is_some() {
            Vec::new()
        } else {
            self.workspace.layout(tab).sashes()
        };
        div()
            .id("pane-tree")
            .size_full()
            .relative()
            .child(self.panes.bounds.layout_probe())
            .children(panes)
            .children(sashes.into_iter().map(|sash| {
                let row = sash.dir == SplitDir::Right;
                let g = sash.group;
                let key = sash.path.iter().fold(sash.index, |k, ix| k * 31 + ix + 1);
                div()
                    .id(("pane-sash", key))
                    .group("resize-handle")
                    .role(Role::Splitter)
                    .aria_label("Resize panes")
                    .absolute()
                    .map(|d| {
                        if row {
                            d.left(vorkui::relative(g.x + sash.boundary * g.w))
                                .top(vorkui::relative(g.y))
                                .h(vorkui::relative(g.h))
                                .ml(px(-5.5))
                                .w(px(12.))
                                .cursor(CursorStyle::ResizeLeftRight)
                        } else {
                            d.top(vorkui::relative(g.y + sash.boundary * g.h))
                                .left(vorkui::relative(g.x))
                                .w(vorkui::relative(g.w))
                                .mt(px(-5.5))
                                .h(px(12.))
                                .cursor(CursorStyle::ResizeUpDown)
                        }
                    })
                    .child(resize_border(
                        row,
                        self.panes
                            .sash
                            .as_ref()
                            .is_some_and(|drag| drag.path == sash.path && drag.index == sash.index),
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.panes.sash = Some(SashDrag {
                                tab,
                                path: sash.path.clone(),
                                index: sash.index,
                                dir: sash.dir,
                                group: g,
                            });
                        }),
                    )
            }))
            .into_any_element()
    }
    /// PaneDropHint: half the pane washed toward the edge it will take.
    pub(super) fn drop_hint(&self, id: i64, cx: &App) -> Option<AnyElement> {
        let drag = self.panes.drag.as_ref().filter(|d| d.active)?;
        let (target, edge) = drag.over?;
        if target != id {
            return None;
        }
        let landing = self.drop_target(drag.source, target, cx);
        if !self.placement_allowed(drag.source, landing, edge) {
            return Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(radius::CONTROL))
                            .bg(pane_fill())
                            .border_1()
                            .border_color(crate::panel_kit::stroke())
                            .text_size(px(12.))
                            .text_color(content(0.8))
                            .child("Not enough room to tile here"),
                    )
                    .into_any_element(),
            );
        }
        // Where the pane will land: a light accent wash, so the content
        // underneath still reads through the hint.
        let wash = div().absolute().bg(accent_color().opacity(0.15));
        let line = div().absolute().bg(accent_color());
        let (wash, line) = match edge {
            Edge::Left => (
                wash.top_0().bottom_0().left_0().w_1_2(),
                line.top_0().bottom_0().left_0().w(px(2.)),
            ),
            Edge::Right => (
                wash.top_0().bottom_0().right_0().w_1_2(),
                line.top_0().bottom_0().right_0().w(px(2.)),
            ),
            Edge::Top => (
                wash.left_0().right_0().top_0().h_1_2(),
                line.left_0().right_0().top_0().h(px(2.)),
            ),
            Edge::Bottom => (
                wash.left_0().right_0().bottom_0().h_1_2(),
                line.left_0().right_0().bottom_0().h(px(2.)),
            ),
        };
        let file_ratio = (drag.source == DragSource::Pane(id))
            .then(|| self.workspace.file_panes.get(&id))
            .flatten()
            .filter(|state| !state.chat_hidden)
            .map(|state| state.ratio);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .when_some(file_ratio, |d, ratio| {
                    d.left(vorkui::relative(1. - ratio))
                        .w(vorkui::relative(ratio))
                })
                .child(wash)
                .child(line)
                .children((landing != target).then(|| self.partner_hint(landing, edge, cx)))
                .into_any_element(),
        )
    }
    /// Names the tab that will fill the half the dragged one leaves.
    fn partner_hint(&self, pane: i64, edge: Edge, cx: &App) -> AnyElement {
        let tab = self.workspace.tab_of(pane).unwrap_or(pane);
        div()
            .absolute()
            .map(|d| match edge {
                Edge::Left => d.top_0().bottom_0().right_0().w_1_2(),
                Edge::Right => d.top_0().bottom_0().left_0().w_1_2(),
                Edge::Top => d.left_0().right_0().bottom_0().h_1_2(),
                Edge::Bottom => d.left_0().right_0().top_0().h_1_2(),
            })
            .bg(pane_fill().opacity(0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .debug_selector(|| "split-partner".into())
                    .max_w(px(240.))
                    .px_3()
                    .py_2()
                    .rounded(px(radius::CONTROL))
                    .bg(pane_fill())
                    .border_1()
                    .border_color(crate::panel_kit::stroke())
                    .text_size(px(12.))
                    .text_color(content(0.8))
                    .truncate()
                    .child(self.tab_copy(tab, cx).headline),
            )
            .into_any_element()
    }
    /// One session's surface: its chat, with its file pane beside it.
    /// `split` is the split header's progress while this is a pane of a
    /// split tab; None for a tab's lone session.
    pub(super) fn session_surface(
        &mut self,
        id: i64,
        split: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .workspace
            .app_panes
            .get(&id)
            .is_some_and(|pane| !matches!(pane, crate::workspace::AppPane::Files { .. }))
        {
            let body = self
                .app_pane_body(id, window, cx)
                .unwrap_or_else(|| div().into_any_element());
            return div()
                .size_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .when_some(split.filter(|p| *p > 0.), |d, p| {
                    d.child(self.split_header(id, p, true, cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(body),
                )
                .into_any_element();
        }
        let in_split = split.is_some();
        let compact = self.file_pane_is_compact(id);
        let chat = self.sessions.get(&id).cloned();
        let now = vorkspace_ui::clock::Instant::now();
        let sliding = self
            .files
            .slide
            .as_ref()
            .filter(|(sid, _, _)| *sid == id)
            .map(|(_, slide, file_pane)| {
                let (width, done) = slide.at(now);
                (width, done, slide.opening(), file_pane.clone())
            });
        // A completed close must use the same surface as the next frame.
        // Keeping the removed file pane here would retain its collapsing header
        // and change the layout again on the following redraw.
        let sliding = match sliding {
            Some((_, done, _, _)) if done || compact => {
                self.files.slide = None;
                None
            }
            sliding => sliding,
        };
        let file_pane = sliding
            .as_ref()
            .map(|(_, _, _, file_pane)| file_pane.clone())
            .or_else(|| self.file_pane_for(id, cx));
        if let Some(chat) = &chat {
            let beside = in_split || (file_pane.is_some() && !compact);
            chat.update(cx, |session, cx| session.set_beside_pane(beside, cx));
        }
        let Some(file_pane) = file_pane else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .when_some(split.filter(|p| *p > 0.), |d, p| {
                    d.child(self.split_header(id, p, true, cx))
                })
                .child(self.chat_pane(chat, cx))
                .into_any_element();
        };
        let state = file_pane.read(cx).state.clone();
        let bounds = self.panes.split_bounds.entry(id).or_default().clone();
        if compact && !state.chat_hidden {
            let show_file = self.workspace.active == Some(id) && self.files.focused;
            file_pane.update(cx, |r, cx| {
                r.set_visible(show_file && window.is_visible(), cx);
                r.set_in_use(show_file, cx);
                r.set_deferred(false, cx);
            });
            let switcher = div()
                .id("compact-file-switcher")
                .debug_selector(|| "compact-file-switcher".into())
                .role(Role::TabList)
                .aria_label("Chat and file")
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap_1()
                .px_2()
                .h(px(34.))
                .border_b_1()
                .border_color(crate::panel_kit::stroke())
                .children([("Chat", false), ("File", true)].map(|(label, to_file)| {
                    div()
                        .id((label, id as usize))
                        .debug_selector(move || format!("compact-file-{label}"))
                        .role(Role::Tab)
                        .map(vorkspace_ui::theme::tab_reachable)
                        .aria_label(label)
                        .aria_selected(show_file == to_file)
                        .px_3()
                        .py_1()
                        .rounded(px(radius::CONTROL))
                        .text_size(px(12.))
                        .when(show_file == to_file, |d| d.bg(content(0.1)))
                        .hover(|d| d.bg(vorkspace_ui::fluid::hover(0.12)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus_pane(id, window, cx);
                            this.files.focused = to_file;
                            if to_file && let Some(file_pane) = this.file_pane_for(id, cx) {
                                file_pane.update(cx, |r, cx| r.focus_active(window, cx));
                            } else {
                                this.focus_active(window, cx);
                            }
                            cx.notify();
                        }))
                }));
            return div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .child(bounds.layout_probe())
                .when_some(split.filter(|p| *p > 0.), |d, p| {
                    d.child(self.split_header(id, p, true, cx))
                })
                .child(switcher)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(if show_file {
                            file_pane
                                .cached(StyleRefinement::default().size_full())
                                .into_any_element()
                        } else {
                            self.chat_pane(chat, cx).into_any_element()
                        }),
                )
                .into_any_element();
        }
        let (ratio, deferred) = match sliding {
            Some((width, _, opening, _)) => {
                window.request_animation_frame();
                (width, opening)
            }
            None => (state.ratio, false),
        };
        // Keep cold file reads out of the opening animation.
        let in_use = self.workspace.active == Some(id) && (state.chat_hidden || self.files.focused);
        file_pane.update(cx, |r, cx| {
            r.set_visible(window.is_visible(), cx);
            r.set_in_use(in_use, cx);
            r.set_deferred(deferred, cx);
        });
        let chat_hidden = state.chat_hidden;
        let header = if in_split {
            1.
        } else if state.ratio > 0. {
            (ratio / state.ratio).clamp(0., 1.)
        } else {
            1.
        };
        let header_shown = split.unwrap_or(header);
        let ratio = if chat_hidden { 1. } else { ratio.clamp(0., 1.) };
        let full_width = bounds
            .get()
            .map_or(600., |b| b.size.width.as_f32() * state.ratio);
        let dragging = self.files.drag && self.workspace.active == Some(id);
        let moving = self
            .panes
            .drag
            .as_ref()
            .is_some_and(|d| d.active && d.source == DragSource::File(id));
        let moving_chat = self
            .panes
            .drag
            .as_ref()
            .is_some_and(|d| d.active && d.source == DragSource::Pane(id));
        let sliding_now = self
            .files
            .slide
            .as_ref()
            .is_some_and(|(sid, _, _)| *sid == id);
        div()
            .size_full()
            .relative()
            .flex()
            .child(bounds.layout_probe())
            .when(!chat_hidden, |d| {
                d.child(
                    div()
                        .h_full()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .when(moving_chat, |d| d.opacity(0.4))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.files.focused {
                                    this.files.focused = false;
                                    cx.notify();
                                }
                            }),
                        )
                        .child(self.split_header(id, header_shown, in_split, cx))
                        .child(self.chat_pane(chat, cx)),
                )
            })
            .child(
                div()
                    .id(("file-frame", id as usize))
                    .debug_selector(|| "file-frame".into())
                    .relative()
                    .h_full()
                    .flex_shrink_0()
                    .w(vorkui::relative(ratio))
                    .overflow_hidden()
                    .when(moving, |d| d.opacity(0.4))
                    .when(!chat_hidden, |d| {
                        d.border_l_1().border_color(crate::panel_kit::divider())
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if !this.files.focused {
                                this.files.focused = true;
                                cx.notify();
                            }
                        }),
                    )
                    // Ride the moving leading edge at a fixed layout width.
                    // Pinning to the outer right edge would only uncover the
                    // contents, losing the slide of the whole surface.
                    .map(|d| {
                        // The same progress drives both directions, so a
                        // reversal cannot flash from a faded exit to opaque.
                        let d = d.opacity(if moving { header * 0.4 } else { header });
                        let file_pane = file_pane.cached(StyleRefinement::default().size_full());
                        if sliding_now && !chat_hidden {
                            d.child(
                                div()
                                    .id("file-content")
                                    .debug_selector(|| "file-content".into())
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .h_full()
                                    .w(px(full_width))
                                    .child(file_pane),
                            )
                        } else {
                            d.child(div().id("file-content").size_full().child(file_pane))
                        }
                    }),
            )
            .when(!chat_hidden && !sliding_now, |d| {
                d.child(
                    div()
                        .id(("file-sash", id as usize))
                        .group("resize-handle")
                        .role(Role::Splitter)
                        .aria_label("Resize panes")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(vorkui::relative(1. - ratio))
                        .ml(px(-5.5))
                        .w(px(12.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .child(resize_border(true, dragging))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.focus_pane(id, window, cx);
                                this.files.drag = true;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            .into_any_element()
    }
}
