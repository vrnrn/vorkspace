//! The file tabs next to a conversation.
use crate::{
    file_tools::file_viewer::{FileEvent, FileViewer},
    panel_kit::{selection, stroke},
    popover::{Anchor, Menu, MenuAction, MenuEvent, menu_popover},
};
use serde::{Deserialize, Serialize};
use vorkspace_ui::radius;
use vorkspace_ui::{file_icons::file_type_icon, pane_motion::PaneReveal, theme::*};
use vorkui::{
    AnyElement, Bounds, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileTab {
    pub cwd: String,
    pub path: String,
}

impl FileTab {
    pub(crate) fn label(&self) -> String {
        let path = &self.path;
        std::path::Path::new(path)
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or(path)
            .to_owned()
    }

    pub(crate) fn same_tab(&self, other: &Self) -> bool {
        self.file_path() == other.file_path()
    }

    pub(crate) fn file_path(&self) -> String {
        let Self { cwd, path } = self;
        vorkspace_core::files::document::resolve_path(
            std::path::Path::new(path),
            std::path::Path::new(cwd),
        )
        .to_string_lossy()
        .into_owned()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct FilePaneState {
    pub tabs: Vec<FileTab>,
    pub active: usize,
    /// The pane's share of the split.
    pub ratio: f32,
    /// The file occupies the entire pane when its chat is closed.
    pub chat_hidden: bool,
}

pub(crate) enum FilePaneEvent {
    Changed,
    Comment(String),
    DragPane(Point<Pixels>),
    /// The last tab closed.
    Empty,
    WordWrap(bool),
}

struct Source {
    tab: FileTab,
    label: SharedString,
    editor: Entity<FileViewer>,
    _events: Subscription,
}

pub(crate) struct FilePane {
    focus: FocusHandle,
    /// Bodies replaced before the next paint may still own keyboard focus.
    retiring_focus: Vec<FocusHandle>,
    pub(crate) state: FilePaneState,
    sources: Vec<Source>,
    /// Search results share one replaceable file tab until it is pinned.
    preview: Option<vorkui::EntityId>,
    visible: bool,
    native_covered: bool,
    closed: bool,
    deferred: bool,
    /// The deferred body fades from its first rendered frame.
    revealed: Option<PaneReveal>,
    hovered_tab: Option<usize>,
    tab_scroll: ScrollHandle,
    tab_drag: Option<FileTabDrag>,
    skip_tab_click: bool,
    menu: Option<(usize, Point<vorkui::Pixels>, Entity<Menu>, Subscription)>,
    comment_error: Option<String>,
}
struct FileTabDrag {
    from: usize,
    to: usize,
    origin: Pixels,
    offset: Pixels,
    bounds: Vec<Bounds<Pixels>>,
    active: bool,
}
impl EventEmitter<FilePaneEvent> for FilePane {}
impl FilePane {
    pub(crate) fn new(state: FilePaneState, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            focus: cx.focus_handle(),
            retiring_focus: Vec::new(),
            state: FilePaneState {
                ratio: if state.ratio > 0.05 { state.ratio } else { 0.5 },
                ..state
            },
            sources: Vec::new(),
            preview: None,
            visible: false,
            native_covered: false,
            closed: false,
            deferred: false,
            revealed: None,
            hovered_tab: None,
            tab_scroll: ScrollHandle::new(),
            tab_drag: None,
            skip_tab_click: false,
            menu: None,
            comment_error: None,
        };
        let tabs = this.state.tabs.clone();
        for tab in tabs {
            let path = tab.file_path();
            let source = this.source(tab, path, cx);
            this.sources.push(source);
        }
        this.state.active = this.state.active.min(this.sources.len().saturating_sub(1));
        this
    }
    fn source(&self, tab: FileTab, path: String, cx: &mut Context<Self>) -> Source {
        let label = tab.label().into();
        let editor = cx.new_entity(|cx| FileViewer::new(path, tab.cwd.clone(), cx));
        let events = cx.subscribe(&editor, |_, _, event: &FileEvent, cx| match event {
            FileEvent::AddToChat(text) => cx.emit(FilePaneEvent::Comment(text.clone())),
            FileEvent::WordWrap(wrap) => cx.emit(FilePaneEvent::WordWrap(*wrap)),
        });
        Source {
            label,
            tab,
            editor,
            _events: events,
        }
    }

    pub(crate) fn complete_comment(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.comment_error = result.err();
        cx.notify();
    }

    /// Search clicks can replace an unpinned preview. Opening an already pinned
    /// file from search never turns it back into a preview.
    pub(crate) fn open(&mut self, tab: FileTab, pin: bool, cx: &mut Context<Self>) {
        self.remember_body_focus(cx);
        self.tab_drag = None;
        let path = tab.file_path();
        if let Some(ix) = self
            .sources
            .iter()
            .position(|s| s.editor.read(cx).path == path)
        {
            let editor = &self.sources[ix].editor;
            if self.preview == Some(editor.entity_id()) && pin {
                self.preview = None;
            }
            self.state.active = ix;
        } else {
            if !pin
                && let Some(previous) = self.preview.take()
                && let Some(ix) = self
                    .sources
                    .iter()
                    .position(|s| s.editor.entity_id() == previous)
            {
                self.sources
                    .remove(ix)
                    .editor
                    .update(cx, |viewer, cx| viewer.set_visible(false, cx));
                self.hovered_tab = None;
            }
            let source = self.source(tab, path, cx);
            if !pin {
                self.preview = Some(source.editor.entity_id());
            }
            self.state.active = self.sources.len();
            self.sources.push(source);
            self.sync_state();
        }
        self.sync_visibility(cx);
        cx.emit(FilePaneEvent::Changed);
        cx.notify();
    }

    pub(crate) fn close_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.tab_drag = None;
        if ix >= self.sources.len() {
            return;
        }
        // The last tab's files stay on screen while the pane slides away;
        // the shell drops the pane once it has gone.
        if self.sources.len() == 1 {
            self.preview = None;
            self.hovered_tab = None;
            cx.emit(FilePaneEvent::Empty);
            return;
        }
        if ix == self.state.active {
            self.remember_body_focus(cx);
        }
        self.sources
            .remove(ix)
            .editor
            .update(cx, |viewer, cx| viewer.set_visible(false, cx));
        if self.state.active >= ix && self.state.active > 0 {
            self.state.active -= 1;
        }
        self.hovered_tab = None;
        self.sync_state();
        self.sync_visibility(cx);
        cx.emit(FilePaneEvent::Changed);
        cx.notify();
    }
    pub(crate) fn close_active(&mut self, cx: &mut Context<Self>) {
        self.close_tab(self.state.active, cx);
    }
    fn close_others(&mut self, keep: usize, cx: &mut Context<Self>) {
        self.tab_drag = None;
        if keep >= self.sources.len() {
            return;
        }
        if keep != self.state.active {
            self.remember_body_focus(cx);
        }
        let source = self.sources.remove(keep);
        for retired in self.sources.drain(..) {
            retired
                .editor
                .update(cx, |viewer, cx| viewer.set_visible(false, cx));
        }
        self.sources.push(source);
        self.state.active = 0;
        self.sync_state();
        self.sync_visibility(cx);
        cx.emit(FilePaneEvent::Changed);
        cx.notify();
    }
    pub(crate) fn active_editor(&self) -> Option<Entity<FileViewer>> {
        self.sources
            .get(self.state.active)
            .map(|source| source.editor.clone())
    }

    pub(crate) fn navigate_file(&mut self, line: usize, column: usize, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.navigate(line, column, cx));
        }
    }
    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut vorkui::App) {
        // Keep workspace shortcuts reachable while the active body is loading,
        // deferred or showing an error. Rendering hands focus to a ready body.
        window.focus(&self.focus, cx);
    }
    fn remember_body_focus(&mut self, cx: &vorkui::App) {
        if let Some(editor) = self.active_editor() {
            let handle = editor.focus_handle(cx);
            if !self.retiring_focus.contains(&handle) {
                self.retiring_focus.push(handle);
            }
        }
    }
    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.sources.len() && ix != self.state.active {
            self.remember_body_focus(cx);
            self.state.active = ix;
            self.sync_visibility(cx);
            cx.emit(FilePaneEvent::Changed);
            cx.notify();
        }
    }
    fn sync_state(&mut self) {
        self.state.tabs = self.sources.iter().map(|s| s.tab.clone()).collect();
        if self.preview.is_some_and(|preview| {
            !self
                .sources
                .iter()
                .any(|source| source.editor.entity_id() == preview)
        }) {
            self.preview = None;
        }
    }

    fn start_tab_drag(&mut self, ix: usize, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.skip_tab_click = false;
        self.select(ix, cx);
        let bounds: Vec<_> = (0..self.sources.len())
            .filter_map(|ix| self.tab_scroll.bounds_for_item(ix))
            .collect();
        if bounds.len() != self.sources.len() {
            return;
        }
        self.tab_drag = Some(FileTabDrag {
            from: ix,
            to: ix,
            origin: event.position.x,
            offset: px(0.),
            bounds,
            active: false,
        });
    }
    fn move_tab_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.tab_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.tab_drag = None;
            cx.notify();
            return;
        }
        let delta = event.position.x - drag.origin;
        if !drag.active && delta.abs() < px(4.) {
            return;
        }
        drag.active = true;
        let start = drag.bounds[drag.from].left();
        drag.offset = delta.clamp(
            drag.bounds[0].left() - start,
            drag.bounds.last().unwrap().left() - start,
        );
        drag.to = drag
            .bounds
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.left() - start - drag.offset)
                    .abs()
                    .partial_cmp(&(b.left() - start - drag.offset).abs())
                    .unwrap()
            })
            .map_or(drag.from, |(ix, _)| ix);
        cx.notify();
    }
    fn finish_tab_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.take() else {
            return;
        };
        self.skip_tab_click = drag.active;
        if drag.active
            && drag.from != drag.to
            && drag.from < self.sources.len()
            && drag.to < self.sources.len()
        {
            let source = self.sources.remove(drag.from);
            self.sources.insert(drag.to, source);
            self.state.active = drag.to;
            self.hovered_tab = None;
            self.sync_state();
            cx.emit(FilePaneEvent::Changed);
        }
        cx.notify();
    }
    fn tab_shift(&self, ix: usize) -> Pixels {
        let Some(drag) = self.tab_drag.as_ref().filter(|d| d.active) else {
            return px(0.);
        };
        if ix == drag.from {
            drag.offset
        } else if drag.from < ix && ix <= drag.to {
            drag.bounds[ix - 1].left() - drag.bounds[ix].left()
        } else if drag.to <= ix && ix < drag.from {
            drag.bounds[ix + 1].left() - drag.bounds[ix].left()
        } else {
            px(0.)
        }
    }
    pub(crate) fn set_deferred(&mut self, deferred: bool, cx: &mut Context<Self>) {
        if self.deferred != deferred {
            if deferred {
                self.remember_body_focus(cx);
            } else {
                self.revealed = Some(PaneReveal::default());
            }
            self.deferred = deferred;
            self.sync_visibility(cx);
            cx.notify();
        }
    }

    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !self.closed && self.visible != visible {
            self.visible = visible;
            self.sync_visibility(cx);
        }
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.set_visible(false, cx);
        self.closed = true;
    }

    pub(crate) fn refresh(&self, cx: &mut Context<Self>) {
        if self.visible
            && !self.deferred
            && let Some(viewer) = self.active_editor()
        {
            viewer.update(cx, |viewer, _| viewer.refresh());
        }
    }

    pub(crate) fn cover_html(&mut self, covered: bool, cx: &mut Context<Self>) {
        if self.native_covered != covered {
            self.native_covered = covered;
            cx.notify();
        }
    }

    fn sync_visibility(&self, cx: &mut Context<Self>) {
        for (ix, source) in self.sources.iter().enumerate() {
            let visible = self.visible && !self.deferred && ix == self.state.active;
            source
                .editor
                .update(cx, |editor, cx| editor.set_visible(visible, cx));
        }
    }

    fn open_tab_menu(
        &mut self,
        ix: usize,
        at: Point<vorkui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = vec![
            MenuAction::new("close", "Close").into(),
            MenuAction::new("close-others", "Close Others")
                .disabled(self.sources.len() < 2)
                .into(),
        ];
        let menu = cx.new_entity(|cx| Menu::new("File tab actions", items, window, cx));
        let events = cx.subscribe(&menu, move |this, _, event: &MenuEvent, cx| {
            this.menu = None;
            if let MenuEvent::Picked(id, _) = event {
                match id.as_ref() {
                    "close" => this.close_tab(ix, cx),
                    "close-others" => this.close_others(ix, cx),
                    _ => {}
                }
            }
            cx.notify();
        });
        self.menu = Some((ix, at, menu, events));
        cx.notify();
    }

    /// SurfaceTabs: `h-9` strip of `w-56` tabs with a close button each.
    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(PANE_HEADER_HEIGHT))
            .debug_selector(|| "file-tab-strip".into())
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(stroke())
            .child(
                div()
                    .id("drag-file-pane")
                    .debug_selector(|| "drag-file-pane".into())
                    .role(Role::Button)
                    .aria_label("Drag to reorder pane")
                    .w(px(20.))
                    .h(px(TAB_PLATE_HEIGHT))
                    .ml(px(6.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::CONTROL))
                    .cursor(CursorStyle::OpenHand)
                    .text_color(content(0.35))
                    .hover(|s| {
                        s.bg(vorkspace_ui::fluid::hover(0.05))
                            .text_color(content(0.7))
                    })
                    .child(icon("grip-vertical", 14.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.emit(FilePaneEvent::DragPane(event.position));
                        }),
                    ),
            )
            .child(
                div()
                    .id("file-tabs")
                    .role(Role::TabList)
                    .aria_label("Files")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(2.))
                    .pr(px(10.))
                    // Every tab fits, sharing the strip however many there are.
                    .overflow_hidden()
                    .track_scroll(&self.tab_scroll)
                    .children(self.tab_elements(cx)),
            )
    }
    fn tab_elements(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.sources
            .iter()
            .enumerate()
            .map(|(ix, source)| {
                let active = ix == self.state.active;
                let hovered = self.hovered_tab == Some(ix);
                let preview = self.preview == Some(source.editor.entity_id());
                let label = source.label.clone();
                div()
                    .id(("file-tab", ix))
                    .relative()
                    .left(self.tab_shift(ix))
                    .debug_selector(move || format!("file-tab-{ix}"))
                    .h_full()
                    .w(px(224.))
                    .min_w_0()
                    .flex_shrink(1.)
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, window, cx| {
                            this.start_tab_drag(ix, event, cx);
                            this.focus_active(window, cx);
                        }),
                    )
                    .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                        let next = if *hovering {
                            Some(ix)
                        } else if this.hovered_tab == Some(ix) {
                            None
                        } else {
                            this.hovered_tab
                        };
                        if next != this.hovered_tab {
                            this.hovered_tab = next;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| this.close_tab(ix, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.select(ix, cx);
                            this.open_tab_menu(ix, event.position, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .id(("file-tab-button", ix))
                            .role(Role::Tab)
                            .aria_label(label.clone())
                            .aria_selected(active)
                            .relative()
                            .h(px(TAB_PLATE_HEIGHT))
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px_2()
                            .pr(px(28.))
                            .rounded(px(radius::CONTROL))
                            .text_size(px(13.))
                            .map(|d| {
                                if active {
                                    d.bg(selection()).text_color(content(1.))
                                } else if hovered {
                                    d.bg(content(0.05)).text_color(content(1.))
                                } else {
                                    d.text_color(content(0.5))
                                }
                            })
                            .child(file_type_icon(label.as_ref(), false, false, 14.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(preview, |d| d.italic())
                                    .child(label.clone()),
                            )
                            .on_click(cx.listener(
                                move |this, event: &vorkui::ClickEvent, window, cx| {
                                    if std::mem::take(&mut this.skip_tab_click) {
                                        return;
                                    }
                                    if preview && event.click_count() == 2 {
                                        this.preview = None;
                                        cx.notify();
                                    }
                                    this.select(ix, cx);
                                    this.focus_active(window, cx);
                                },
                            )),
                    )
                    .child(
                        div()
                            .id(("file-tab-close", ix))
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label(SharedString::from(format!("Close {label}")))
                            .absolute()
                            .right_1()
                            .top(vorkui::relative(0.5))
                            .mt(px(-10.))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(radius::SMALL))
                            .when(!(active || hovered), |d| d.opacity(0.))
                            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                            .child(icon("x", 12.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(ix, cx)
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for FilePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.retiring_focus)
            .iter()
            .any(|handle| handle.contains_focused(window, cx))
        {
            window.focus(&self.focus, cx);
        }
        // PaneTree's reveal: the files fade in once the pane has arrived.
        let fade = match &self.revealed {
            Some(reveal) => {
                let (opacity, done) = reveal.opacity(vorkspace_ui::clock::Instant::now());
                if !done {
                    window.request_animation_frame();
                } else {
                    self.revealed = None;
                }
                opacity
            }
            None => 1.,
        };
        let body = match self.active_editor() {
            Some(editor) if !self.deferred => {
                editor.update(cx, |viewer, cx| {
                    viewer.cover_html(self.native_covered || self.menu.is_some(), cx)
                });
                if self.focus.is_focused(window) {
                    window.focus(&editor.focus_handle(cx), cx);
                }
                editor.into_any_element()
            }
            _ => div().into_any_element(),
        };
        let menu = self
            .menu
            .as_ref()
            .map(|(_, at, menu, _)| menu_popover(menu, Anchor::Point(*at), cx).gap(0.));
        div()
            .id("file-pane")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, cx| this.move_tab_drag(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_tab_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_tab_drag(cx)),
            )
            .font_weight(FontWeight::NORMAL)
            .child(self.tabs(cx))
            .children(self.comment_error.clone().map(|error| {
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(status(StatusColor::Danger, 1.))
                    .child(error)
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .opacity(fade)
                    .child(body),
            )
            .children(menu)
    }
}

#[cfg(test)]
mod tests;
