//! Containers own layout, styling and event registration. Most visual boxes
//! need no callbacks or persistent state.
use crate::interaction::{Region, Rules, Stage};
use crate::*;
use std::rc::Rc;
use taffy::Overflow;

#[derive(Default)]
pub struct Div {
    id: Option<ElementId>,
    pub(crate) style: StyleRefinement,
    children: Vec<AnyElement>,
    rules: Option<Box<Rules>>,
    variation: Vec<(Condition, Restyle)>,
    group: Option<SharedString>,
    pub(crate) semantics: Option<Box<access::Semantics>>,
}
pub(crate) type Restyle = Box<dyn FnOnce(StyleRefinement) -> StyleRefinement>;
enum Condition {
    Hovered,
    Focus,
    FocusVisible,
    Group(SharedString),
}
pub fn div() -> Div {
    Div::default()
}
impl Styled for Div {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
impl ParentElement for Div {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(children);
    }
}

macro_rules! event_method {
    ($name:ident, $kind:ident,$event:ty) => {
        pub fn $name(mut self, f: impl Fn(&$event, &mut Window, &mut App) + 'static) -> Self {
            self.rules().add(Stage::$kind, f);
            self
        }
    };
}
macro_rules! button_method {
    ($name:ident, $kind:ident,$event:ty) => {
        pub fn $name(
            mut self,
            button: MouseButton,
            f: impl Fn(&$event, &mut Window, &mut App) + 'static,
        ) -> Self {
            self.rules()
                .add(Stage::$kind, move |event: &$event, w, cx| {
                    if event.button == button {
                        f(event, w, cx)
                    }
                });
            self
        }
    };
}
impl Div {
    fn rules(&mut self) -> &mut Rules {
        self.rules.get_or_insert_with(Default::default)
    }
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
    #[cfg(feature = "test-support")]
    pub fn debug_selector(mut self, make: impl FnOnce() -> String) -> Self {
        self.rules().debug = Some(make().into());
        self
    }
    #[cfg(not(feature = "test-support"))]
    pub fn debug_selector(self, _: impl FnOnce() -> String) -> Self {
        self
    }
    pub fn key_context(mut self, context: impl Into<SharedString>) -> Self {
        let value = context.into();
        if !value.is_empty() {
            self.rules().context = Some(KeyContext(value));
        }
        self
    }
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.rules().focus = Some(focus.clone());
        self
    }
    pub fn focusable(mut self) -> Self {
        self.rules().focusable = true;
        self
    }
    pub fn tab_stop(mut self, value: bool) -> Self {
        self.rules().tab = Some(value);
        self
    }
    pub fn tab_index(mut self, order: i32) -> Self {
        self.rules().order = order;
        self.tab_stop(true)
    }
    pub fn track_scroll(mut self, h: &ScrollHandle) -> Self {
        self.rules().scroll = Some(h.clone());
        self
    }
    /// Reveal a newly focused descendant in this tracked scroll container.
    /// Manual scrolling stays in effect until focus actually changes.
    pub fn reveal_focus(mut self) -> Self {
        self.rules().reveal_focus = true;
        self
    }
    pub fn occlude(mut self) -> Self {
        self.rules().cover = true;
        self
    }
    pub fn window_control_area(mut self, area: WindowControlArea) -> Self {
        self.rules().drag_window = area == WindowControlArea::Drag;
        self
    }
    pub fn group(mut self, name: impl Into<SharedString>) -> Self {
        self.group = Some(name.into());
        self.rules().hover = true;
        self
    }
    pub fn hover(
        mut self,
        style: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
    ) -> Self {
        self.rules().hover = true;
        self.variation.push((Condition::Hovered, Box::new(style)));
        self
    }
    pub fn focus_visible(
        mut self,
        style: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
    ) -> Self {
        self.variation
            .push((Condition::FocusVisible, Box::new(style)));
        self
    }
    pub fn focus(
        mut self,
        style: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
    ) -> Self {
        self.variation.push((Condition::Focus, Box::new(style)));
        self
    }
    pub fn group_hover(
        mut self,
        group: impl Into<SharedString>,
        style: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
    ) -> Self {
        self.variation
            .push((Condition::Group(group.into()), Box::new(style)));
        self
    }
    pub fn on_hover(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.rules().hover = true;
        self.rules().add(Stage::Bubble, f);
        self
    }
    pub fn on_drag<T: 'static, V: Render>(
        mut self,
        value: T,
        f: impl Fn(&T, Point<Pixels>, &mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Self {
        self.rules().drag(value, f);
        self
    }
    pub fn on_drop<T: 'static>(mut self, f: impl Fn(&T, &mut Window, &mut App) + 'static) -> Self {
        self.rules().add(Stage::Drop, f);
        self
    }
    pub fn on_drag_move<T: 'static>(
        mut self,
        f: impl Fn(&DragMoveEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.rules().on_drag_move::<T>(f);
        self
    }
    pub fn on_action<A: Action>(mut self, f: impl Fn(&A, &mut Window, &mut App) + 'static) -> Self {
        self.rules().add(Stage::Action, f);
        self
    }
    pub fn capture_action<A: Action>(
        mut self,
        f: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.rules().add(Stage::BeforeAction, f);
        self
    }
    pub fn tooltip(mut self, f: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.rules().tooltip = Some(Box::new(f));
        self.rules().hover = true;
        self
    }
    event_method!(on_click, Bubble, ClickEvent);
    event_method!(on_mouse_move, Bubble, MouseMoveEvent);
    event_method!(on_scroll_wheel, Bubble, ScrollWheelEvent);
    event_method!(on_key_down, Bubble, KeyDownEvent);
    event_method!(on_key_up, Bubble, KeyUpEvent);
    event_method!(on_pinch, Bubble, PinchEvent);
    event_method!(capture_key_down, Capture, KeyDownEvent);
    event_method!(capture_any_mouse_down, Capture, MouseDownEvent);
    event_method!(on_mouse_exit, Outside, MouseExitEvent);
    event_method!(on_file_drop_exit, Outside, FileDropExitEvent);
    button_method!(on_mouse_down, Bubble, MouseDownEvent);
    button_method!(on_mouse_up, Bubble, MouseUpEvent);
    button_method!(on_mouse_up_out, Outside, MouseUpEvent);

    fn resolve_style(&mut self, w: &mut Window, key: u64) {
        let focus = if let Some(rules) = self.rules.as_mut() {
            if rules.focusable || rules.tab == Some(true) {
                rules.focus.get_or_insert_with(|| FocusHandle::auto(key));
            }
            rules.focus.as_ref().is_some_and(|f| f.is_focused(w))
        } else {
            false
        };
        for (when, change) in self.variation.drain(..) {
            let applies = match when {
                Condition::Hovered => w.input.hovered.contains_key(&key),
                Condition::Focus => focus,
                Condition::FocusVisible => focus && w.input.keyboard,
                Condition::Group(group) => w.input.in_group(&group),
            };
            if applies {
                self.style = change(std::mem::take(&mut self.style));
            }
        }
    }
    fn clip(&self, b: Bounds<Pixels>, w: &Window) -> Option<ContentMask<Pixels>> {
        let overflow = self.style.layout.overflow;
        let mut rect = b;
        if overflow.x == Overflow::Visible {
            if overflow.y == Overflow::Visible {
                return None;
            }
            rect.origin.x = w.mask.bounds.origin.x;
            rect.size.width = w.mask.bounds.size.width;
        }
        if overflow.y == Overflow::Visible {
            rect.origin.y = w.mask.bounds.origin.y;
            rect.size.height = w.mask.bounds.size.height;
        }
        Some(ContentMask { bounds: rect })
    }
}
pub struct BoxLayout {
    id: LayoutId,
    key: u64,
    text: TextStyle,
}
impl Element for Div {
    type Layout = BoxLayout;
    type Geometry = ();
    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, BoxLayout) {
        let key = if self.id.is_some() {
            w.scope
        } else {
            w.auto_id()
        };
        self.resolve_style(w, key);
        let overflow = self.style.layout.overflow;
        if (overflow.x == Overflow::Scroll || overflow.y == Overflow::Scroll)
            && self.rules().scroll.is_none()
        {
            let state = w.use_keyed_state(("scroll", key), cx, |_, _| ScrollHandle::new());
            self.rules().scroll = Some(state.read(cx).clone());
        }
        if let Some(group) = self.group.as_ref() {
            w.input
                .groups
                .push((group.clone(), w.input.hovered.contains_key(&key)));
        }
        let inherited = self.style.text.cascade(&w.typography);
        let old = std::mem::replace(&mut w.typography, inherited);
        let mut children = Vec::with_capacity(self.children.len());
        for child in &mut self.children {
            children.push(child.request_layout(w, cx));
        }
        let text = std::mem::replace(&mut w.typography, old);
        if self.group.is_some() {
            w.input.groups.pop();
        }
        let id = w.container(self.style.layout.clone(), &children);
        (id, BoxLayout { id, key, text })
    }
    fn prepaint(&mut self, b: Bounds<Pixels>, data: &mut BoxLayout, w: &mut Window, cx: &mut App) {
        if self.style.layout.display == Display::None {
            return;
        }
        let scroll = self.rules.as_ref().and_then(|r| r.scroll.as_ref());
        let delta = scroll.map_or_else(Point::default, |scroll| {
            let items = self
                .children
                .iter()
                .map(|child| w.layout_bounds(child.layout_id()));
            scroll.place(
                b,
                w.content_size(data.id),
                self.style.layout.overflow,
                items,
            )
        });
        let clip = self.clip(b, w);
        let old = std::mem::replace(&mut w.typography, data.text.clone());
        w.with_content_mask(clip, |w| {
            w.with_element_offset(delta, |w| {
                for child in &mut self.children {
                    child.prepaint(w, cx);
                }
            })
        });
        w.typography = old;
    }
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        data: &mut BoxLayout,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if !self.style.visible || self.style.layout.display == Display::None {
            return;
        }
        let old = std::mem::replace(&mut w.typography, data.text.clone());
        let clip = self.clip(bounds, w);
        let parent = w.frame.parent;
        let owner = w.current_view();
        let mut position = None;
        let a11y = w.access.enabled && self.semantics.is_some();
        if self.style.cursor.is_some() || a11y || self.rules.as_ref().is_some_and(|r| r.needed()) {
            let mut rules = self.rules.take().unwrap_or_default();
            rules.control = self.semantics.as_ref().is_some_and(|s| s.is_control());
            let rules: Rc<Rules> = Rc::from(rules);
            position = Some(w.frame.regions.len());
            w.frame.parent = position;
            w.frame.regions.push(Region {
                owner,
                parent,
                key: data.key,
                bounds,
                clipped: bounds.intersect(&w.mask.bounds),
                rules,
                cursor: self.style.cursor,
            });
        }
        if a11y {
            w.access
                .push(self.semantics.as_ref().unwrap(), bounds, w.scope, position);
        }
        w.with_opacity(self.style.opacity, |w| {
            w.paint_box(bounds, &self.style);
            w.with_content_mask(clip, |w| {
                for child in &mut self.children {
                    child.paint(w, cx);
                }
            });
        });
        if a11y {
            w.access.pop();
        }
        w.frame.parent = parent;
        w.typography = old;
    }
}
