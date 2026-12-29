//! Input follows the geometry that was presented. Parent indices describe
//! keyboard scopes. Pointer targets come from the painted stacking order.
use crate::*;
use std::{
    any::{Any, TypeId},
    collections::{HashMap, HashSet},
    rc::Rc,
};

type Callback = Rc<dyn Fn(&dyn Any, &mut Window, &mut App)>;
type DragMove = Box<dyn Fn(&Drag, &MouseMoveEvent, Bounds<Pixels>, &mut Window, &mut App)>;
type Tooltip = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;
type BeginDrag = Box<dyn Fn(Point<Pixels>, &mut Window, &mut App) -> Drag>;
pub(crate) type MouseListener = Rc<dyn Fn(&dyn Any, DispatchPhase, &mut Window, &mut App)>;
pub(crate) struct Drag {
    pub value: Rc<dyn Any>,
    pub preview: Option<AnyView>,
    pub offset: Point<Pixels>,
}
impl App {
    pub fn has_active_drag(&self) -> bool {
        self.drag.is_some()
    }
    pub fn stop_active_drag(&mut self) {
        if self.drag.take().is_some() {
            self.refresh_windows();
        }
    }
}
impl Drag {
    pub(crate) fn external(paths: ExternalPaths) -> Self {
        Self {
            value: Rc::new(paths),
            preview: None,
            offset: Default::default(),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum Stage {
    Capture,
    Bubble,
    Outside,
    BeforeAction,
    Action,
    Drop,
}
struct Handler {
    key: TypeId,
    stage: Stage,
    call: Callback,
}
#[derive(Default)]
pub(crate) struct Rules {
    handlers: Vec<Handler>,
    pub context: Option<KeyContext>,
    pub focus: Option<FocusHandle>,
    pub focusable: bool,
    pub control: bool,
    pub tab: Option<bool>,
    pub order: i32,
    pub cover: bool,
    pub hover: bool,
    pub drag_window: bool,
    #[cfg(feature = "test-support")]
    pub debug: Option<SharedString>,
    pub scroll: Option<ScrollHandle>,
    pub reveal_focus: bool,
    pub tooltip: Option<Tooltip>,
    start: Option<BeginDrag>,
    moves: Vec<DragMove>,
}
impl Rules {
    pub fn needed(&self) -> bool {
        #[cfg(feature = "test-support")]
        if self.debug.is_some() {
            return true;
        }
        !self.handlers.is_empty()
            || self.context.is_some()
            || self.focus.is_some()
            || self.focusable
            || self.tab.is_some()
            || self.cover
            || self.hover
            || self.drag_window
            || self.scroll.is_some()
            || self.start.is_some()
            || !self.moves.is_empty()
    }
    pub fn add<T: 'static>(
        &mut self,
        stage: Stage,
        call: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) {
        self.handlers.push(Handler {
            key: TypeId::of::<T>(),
            stage,
            call: Rc::new(move |value, w, cx| {
                call(value.downcast_ref().expect("event type checked"), w, cx)
            }),
        });
    }
    fn has<T: 'static>(&self) -> bool {
        self.handlers.iter().any(|h| h.key == TypeId::of::<T>())
    }
    pub(crate) fn send(&self, event: &dyn Any, stage: Stage, w: &mut Window, cx: &mut App) {
        for h in &self.handlers {
            if h.stage == stage && h.key == event.type_id() {
                (h.call)(event, w, cx);
                if !cx.bubble {
                    break;
                }
            }
        }
    }
    pub fn drag<T: 'static, V: Render>(
        &mut self,
        value: T,
        make: impl Fn(&T, Point<Pixels>, &mut Window, &mut App) -> Entity<V> + 'static,
    ) {
        let value = Rc::new(value);
        self.start = Some(Box::new(move |offset, w, cx| {
            let view = make(&value, offset, w, cx);
            Drag {
                value: value.clone(),
                offset,
                preview: Some(view.into()),
            }
        }));
    }
    pub fn on_drag_move<T: 'static>(
        &mut self,
        f: impl Fn(&DragMoveEvent, &mut Window, &mut App) + 'static,
    ) {
        self.moves.push(Box::new(move |drag, event, bounds, w, cx| {
            if drag.value.is::<T>() {
                f(
                    &DragMoveEvent {
                        event: *event,
                        bounds,
                    },
                    w,
                    cx,
                )
            }
        }));
    }
}

#[derive(Clone)]
pub(crate) struct Region {
    pub owner: EntityId,
    pub parent: Option<usize>,
    pub bounds: Bounds<Pixels>,
    pub clipped: Bounds<Pixels>,
    pub key: u64,
    pub rules: Rc<Rules>,
    pub cursor: Option<CursorStyle>,
}

#[derive(Default)]
pub(crate) struct Input {
    pub focus: Option<FocusHandle>,
    pub tracked: Option<FocusHandle>,
    pub ancestors: Vec<FocusHandle>,
    pub keyboard: bool,
    pub tooltip: overlay::Tooltip,
    pub hovered: HashMap<u64, (EntityId, Rc<Rules>)>,
    pub pressed: HashSet<u64>,
    pub groups: Vec<(SharedString, bool)>,
    pub mouse: Option<Point<Pixels>>,
    pub prevented: bool,
    pub cursor: Option<CursorStyle>,
    pending_button: Option<(FocusHandle, String)>,
    pub down: Option<MouseDownEvent>,
}

impl Window {
    pub fn mouse_position(&self) -> Point<Pixels> {
        self.input.mouse.unwrap_or(Point::all(px(-1.)))
    }
    #[cfg(feature = "test-support")]
    pub fn cursor_style(&self) -> Option<CursorStyle> {
        self.input.cursor
    }
    pub fn prevent_default(&mut self) {
        self.input.prevented = true;
    }
    pub fn on_mouse_event<E: 'static>(
        &mut self,
        f: impl Fn(&E, DispatchPhase, &mut Window, &mut App) + 'static,
    ) {
        self.frame
            .callbacks
            .push(Rc::new(move |event, phase, w, cx| {
                if let Some(e) = event.downcast_ref() {
                    f(e, phase, w, cx)
                }
            }));
    }
    #[cfg(feature = "test-support")]
    pub fn debug_bounds(&self, selector: &str) -> Option<Bounds<Pixels>> {
        self.frame
            .regions
            .iter()
            .rev()
            .find(|r| r.rules.debug.as_deref() == Some(selector))
            .map(|r| r.bounds)
    }
    #[cfg(feature = "test-support")]
    pub fn debug_focused(&self, selector: &str) -> bool {
        self.frame
            .regions
            .iter()
            .rev()
            .find(|r| r.rules.debug.as_deref() == Some(selector))
            .and_then(|r| r.rules.focus.as_ref())
            .is_some_and(|focus| focus.is_focused(self))
    }
    pub fn is_action_available_in(&self, action: &dyn Action, handle: &FocusHandle) -> bool {
        self.route_to(Some(handle)).iter().any(|&i| {
            self.frame.regions[i].rules.handlers.iter().any(|h| {
                matches!(h.stage, Stage::BeforeAction | Stage::Action) && h.key == action.type_id()
            })
        })
    }
    pub fn dispatch_action(&mut self, action: Box<dyn Action>, cx: &mut App) {
        let handle = self.window_handle();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, w, cx| {
                let focus = w.input.focus.clone();
                w.action_in(action.as_ref(), focus.as_ref(), cx);
            });
        });
    }
    pub(crate) fn action_in(
        &mut self,
        a: &dyn Action,
        focus: Option<&FocusHandle>,
        cx: &mut App,
    ) -> bool {
        if self.dispatch_local_action(a, focus, cx) {
            return true;
        }
        if !cx.has_action(a) {
            return false;
        }
        let action = a.boxed_clone();
        cx.defer(move |app| app.dispatch_action(action.as_ref()));
        true
    }

    /// Dispatch only along this window's responder chain. A menu fallback has
    /// already visited the application and must stop if every view declines.
    pub fn dispatch_local_action(
        &mut self,
        a: &dyn Action,
        focus: Option<&FocusHandle>,
        cx: &mut App,
    ) -> bool {
        cx.executor
            .1
            .clone()
            .measure(timing::Work::Action(a.name()), || {
                let route = self.route_to(focus);
                let old = cx.bubble;
                for stage in [Stage::BeforeAction, Stage::Action] {
                    for n in 0..route.len() {
                        let i = route[if stage == Stage::Action {
                            n
                        } else {
                            route.len() - 1 - n
                        }];
                        let rules = self.frame.regions[i].rules.clone();
                        for h in &rules.handlers {
                            if h.stage != stage || h.key != a.type_id() {
                                continue;
                            }
                            cx.bubble = stage == Stage::BeforeAction;
                            (h.call)(a, self, cx);
                            if !cx.bubble {
                                cx.bubble = old;
                                return true;
                            }
                        }
                    }
                }
                cx.bubble = old;
                false
            })
    }
    fn key_event(&mut self, event: &dyn Any, route: &[usize], capture: bool, cx: &mut App) {
        for n in 0..route.len() {
            if !cx.bubble {
                break;
            }
            let i = route[if capture { route.len() - 1 - n } else { n }];
            self.frame.regions[i].rules.clone().send(
                event,
                if capture {
                    Stage::Capture
                } else {
                    Stage::Bubble
                },
                self,
                cx,
            );
        }
    }
    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut App) -> bool {
        self.input.keyboard = true;
        cx.intercept.snapshot().for_each(|f| {
            if cx.bubble {
                f(event, self, cx);
            }
        });
        if !cx.bubble {
            return true;
        }
        let route = self.focus_route();
        self.key_event(event, &route, true, cx);
        if !cx.bubble {
            return true;
        }
        let key = &event.keystroke;
        let contexts: Vec<_> = route
            .iter()
            .rev()
            .filter_map(|&i| self.frame.regions[i].rules.context.clone())
            .collect();
        let actions = cx
            .key_bindings()
            .actions_for_input(key, &contexts, |_| true);
        let focus = self.input.focus.clone();
        for action in actions {
            if self.action_in(action.as_ref(), focus.as_ref(), cx) {
                return true;
            }
        }
        self.key_event(event, &route, false, cx);
        if !cx.bubble || self.input.prevented {
            return true;
        }
        if let Some(&i) = route.first()
            && key.modifiers.none()
            && matches!(key.key.as_str(), "space" | "enter")
            && self.control_target(i).is_some()
            && let Some(handle) = focus
        {
            self.input.pending_button = Some((handle, key.key.clone()));
            return true;
        }
        if key.key == "tab"
            && !key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
        {
            if key.modifiers.shift {
                self.focus_prev(cx)
            } else {
                self.focus_next(cx)
            }
            return true;
        }
        false
    }
    // A disclosure button can share the row's click handler. Match pointer
    // routing without letting an unrelated text input activate its parent.
    fn control_target(&self, start: usize) -> Option<usize> {
        let mut i = start;
        loop {
            let r = self.frame.regions.get(i)?;
            if r.rules.has::<ClickEvent>() {
                return Some(i);
            }
            if !self.frame.regions[start].rules.control
                || r.rules.cover
                || r.rules.context.is_some()
            {
                return None;
            }
            i = r.parent?;
        }
    }
    pub(crate) fn activate_control(&mut self, i: usize, modifiers: Modifiers, cx: &mut App) {
        if let Some(target) = self.control_target(i) {
            let pos = self.frame.regions[i].clipped.center();
            let rules = self.frame.regions[target].rules.clone();
            rules.send(
                &ClickEvent::Keyboard(pos, modifiers),
                Stage::Bubble,
                self,
                cx,
            );
        }
    }
    fn key_up(&mut self, event: &KeyUpEvent, cx: &mut App) -> bool {
        let route = self.focus_route();
        self.key_event(event, &route, false, cx);
        if cx.bubble
            && let Some((handle, key)) = self.input.pending_button.take()
            && handle.is_focused(self)
            && key == event.keystroke.key
            && let Some(&i) = route.first()
        {
            self.activate_control(i, event.keystroke.modifiers, cx);
            return true;
        }
        !cx.bubble
    }
    #[cfg(feature = "test-support")]
    pub fn dispatch_keystroke(&mut self, keystroke: Keystroke, cx: &mut App) -> bool {
        self.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                ..Default::default()
            }),
            cx,
        )
    }
    fn hits(&self, p: Point<Pixels>) -> Vec<usize> {
        let mut hits = vec![];
        let mut ancestor = None;
        for (i, r) in self.frame.regions.iter().enumerate().rev() {
            if let Some(required) = ancestor
                && required != i
            {
                continue;
            }
            if r.clipped.contains(&p) {
                hits.push(i);
            }
            if ancestor.is_some() || (r.rules.cover && r.clipped.contains(&p)) {
                ancestor = r.parent;
                if ancestor.is_none() {
                    break;
                }
            }
        }
        hits
    }
    pub(crate) fn update_interaction(&mut self, cx: &mut App) {
        self.validate_focus(cx);
        if self.active
            && let Some(p) = self.input.mouse
        {
            let hits = self.hits(p);
            self.hover(&hits, cx);
        }
    }
    fn hover(&mut self, hits: &[usize], cx: &mut App) {
        let cursor = hits.iter().find_map(|&i| self.frame.regions[i].cursor);
        if self.input.cursor != cursor {
            self.input.cursor = cursor;
            if let Some(host) = &self.native {
                host.cursor(cursor.unwrap_or_default());
            }
        }
        let mut old = std::mem::take(&mut self.input.hovered);
        let mut entered = vec![];
        for &i in hits {
            let r = &self.frame.regions[i];
            if !r.rules.hover {
                continue;
            }
            if old.remove(&r.key).is_none() {
                entered.push((r.owner, r.rules.clone()));
            }
            self.input.hovered.insert(r.key, (r.owner, r.rules.clone()));
        }
        self.sync_tooltip(hits, cx);
        let saved = cx.bubble;
        for (on, list) in [
            (false, old.into_values().collect::<Vec<_>>()),
            (true, entered),
        ] {
            for (owner, rules) in list {
                self.invalidate(owner);
                cx.bubble = true;
                rules.send(&on, Stage::Bubble, self, cx);
            }
        }
        cx.bubble = saved;
    }
    fn broadcast(&mut self, event: &dyn Any, phase: DispatchPhase, cx: &mut App) {
        for n in 0..self.frame.callbacks.len() {
            if !cx.bubble {
                break;
            }
            let i = if phase == DispatchPhase::Capture {
                n
            } else {
                self.frame.callbacks.len() - 1 - n
            };
            let send = self.frame.callbacks[i].clone();
            send(event, phase, self, cx);
        }
    }
    fn pointer(&mut self, event: &PlatformInput, cx: &mut App) -> bool {
        let position = match event {
            PlatformInput::MouseMove(e) => Some(e.position),
            PlatformInput::MouseUp(e) => Some(e.position),
            PlatformInput::MouseDown(e) => Some(e.position),
            PlatformInput::ScrollWheel(e) => Some(e.position),
            PlatformInput::Pinch(e) => Some(e.position),
            _ => None,
        };
        self.input.mouse = position;
        let hits = position.map_or_else(Vec::new, |p| self.hits(p));
        self.hover(&hits, cx);
        self.broadcast(event.any(), DispatchPhase::Capture, cx);
        if let PlatformInput::MouseDown(e) = event {
            self.input.keyboard = false;
            self.input.down = Some(*e);
            self.input.pressed.clear();
            for &i in &hits {
                let r = &self.frame.regions[i];
                self.input.pressed.insert(r.key);
            }
        }
        if let PlatformInput::MouseMove(e) = event
            && let Some(press) = self.input.down
            && e.dragging()
            && cx.drag.is_none()
            && (e.position - press.position)
                .x
                .0
                .hypot((e.position - press.position).y.0)
                > 3.
        {
            for i in self.hits(press.position) {
                let r = self.frame.regions[i].clone();
                if let Some(start) = &r.rules.start {
                    cx.drag = Some(start(press.position - r.bounds.origin, self, cx));
                    break;
                }
            }
        }
        let drag = cx.drag.take();
        if let Some(d) = &drag
            && let PlatformInput::MouseMove(e) = event
        {
            for i in 0..self.frame.regions.len() {
                let r = self.frame.regions[i].clone();
                for f in &r.rules.moves {
                    f(d, e, r.bounds, self, cx);
                }
            }
            self.needs_paint = true;
        }
        cx.drag = drag;
        for &i in hits.iter().rev() {
            if !cx.bubble {
                break;
            }
            self.frame.regions[i]
                .rules
                .clone()
                .send(event.any(), Stage::Capture, self, cx);
        }
        let mut target = None;
        let mut move_window = false;
        let mut clicked = false;
        for &i in &hits {
            if !cx.bubble {
                break;
            }
            let r = self.frame.regions[i].clone();
            let rules = &r.rules;
            rules.send(event.any(), Stage::Bubble, self, cx);
            match event {
                PlatformInput::MouseDown(d) if d.button == MouseButton::Left => {
                    if target.is_none() && rules.focusable && cx.bubble {
                        target = rules.focus.clone();
                    }
                    if rules.drag_window {
                        move_window = true;
                    }
                }
                PlatformInput::MouseUp(up) if up.button == MouseButton::Left && cx.bubble => {
                    if let Some(data) = cx.drag.as_ref().map(|d| d.value.clone()) {
                        rules.send(data.as_ref(), Stage::Drop, self, cx);
                    } else if !clicked
                        && self.input.pressed.contains(&r.key)
                        && rules.has::<ClickEvent>()
                        && let Some(down) = self.input.down
                        && down.button == up.button
                    {
                        clicked = true;
                        rules.send(
                            &ClickEvent::Mouse(PointerClick { down, up: *up }),
                            Stage::Bubble,
                            self,
                            cx,
                        );
                    }
                }
                PlatformInput::ScrollWheel(e) if cx.bubble => {
                    if let Some(scroll) = &rules.scroll
                        && scroll.wheel(e, self.line_height())
                    {
                        self.invalidate(r.owner);
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
        }
        if matches!(
            event,
            PlatformInput::MouseUp(_)
                | PlatformInput::MouseExit(_)
                | PlatformInput::FileDropExit(_)
        ) {
            for i in (0..self.frame.regions.len()).rev() {
                if !cx.bubble {
                    break;
                }
                let rules = self.frame.regions[i].rules.clone();
                if !hits.contains(&i) {
                    rules.send(event.any(), Stage::Outside, self, cx);
                }
            }
            self.input.down = None;
            self.input.pressed.clear();
            if cx.drag.take().is_some() {
                self.needs_paint = true;
            }
        }
        self.broadcast(event.any(), DispatchPhase::Bubble, cx);
        if !self.input.prevented {
            if let Some(focus) = target {
                self.focus(&focus, cx);
            }
            if move_window && cx.bubble {
                self.start_window_move();
            }
        }
        !cx.bubble || self.input.prevented || clicked
    }
    pub fn dispatch_event(&mut self, mut event: PlatformInput, cx: &mut App) -> bool {
        // The platform delivers window points. Layout, editor geometry, clicks
        // and dragging all use the same logical coordinates after this boundary.
        let unit = self.ui_scale();
        if unit != 1. {
            match &mut event {
                PlatformInput::MouseDown(e) => e.position = e.position / unit,
                PlatformInput::MouseMove(e) => e.position = e.position / unit,
                PlatformInput::MouseUp(e) => e.position = e.position / unit,
                PlatformInput::Pinch(e) => e.position = e.position / unit,
                PlatformInput::ScrollWheel(e) => {
                    e.position = e.position / unit;
                    if let ScrollDelta::Pixels(delta) = &mut e.delta {
                        *delta = *delta / unit;
                    }
                }
                _ => {}
            }
        }
        let kind = match &event {
            PlatformInput::KeyDown(_) => "key_down",
            PlatformInput::KeyUp(_) => "key_up",
            PlatformInput::MouseDown(_) => "mouse_down",
            PlatformInput::MouseUp(_) => "mouse_up",
            PlatformInput::MouseMove(_) => "mouse_move",
            PlatformInput::ScrollWheel(_) => "scroll_wheel",
            PlatformInput::Pinch(_) => "pinch",
            PlatformInput::MouseExit(_) => "mouse_exited",
            PlatformInput::FileDropExit(_) => "file_drop_exit",
        };
        cx.executor
            .1
            .clone()
            .measure(timing::Work::Input(kind), || {
                let outer = std::mem::replace(&mut cx.bubble, true);
                self.input.prevented = false;
                let handled = match &event {
                    PlatformInput::KeyDown(e) => self.key_down(e, cx),
                    PlatformInput::KeyUp(e) => self.key_up(e, cx),
                    _ => self.pointer(&event, cx),
                };
                cx.bubble = outer;
                handled
            })
    }
}

impl Input {
    pub fn in_group(&self, group: &SharedString) -> bool {
        self.groups
            .iter()
            .rev()
            .find(|(name, _)| name == group)
            .is_some_and(|(_, on)| *on)
    }
}
impl Window {
    pub fn cursor_region(&mut self, bounds: Bounds<Pixels>, cursor: CursorStyle) {
        self.frame.regions.push(Region {
            bounds,
            clipped: bounds.intersect(&self.mask.bounds),
            cursor: Some(cursor),
            owner: self.current_view(),
            key: self.scope,
            rules: Rc::default(),
            parent: self.frame.parent,
        });
    }
}
