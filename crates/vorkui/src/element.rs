//! Vorkspace controls describe a tree once per update. A typed widget stays
//! in one allocation through layout, geometry collection and drawing. Its
//! transient data dies with the frame. Stored state belongs to the window.
use crate::*;
use std::{
    any::Any,
    hash::{Hash, Hasher},
    rc::Rc,
};

pub type LayoutId = taffy::NodeId;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub struct ElementId(SharedString, u64);
impl From<SharedString> for ElementId {
    fn from(name: SharedString) -> Self {
        Self(name, 0)
    }
}
impl From<String> for ElementId {
    fn from(name: String) -> Self {
        Self(name.into(), 0)
    }
}
impl From<&str> for ElementId {
    fn from(name: &str) -> Self {
        Self(name.into(), 0)
    }
}
impl From<usize> for ElementId {
    fn from(n: usize) -> Self {
        Self(SharedString::default(), n as u64)
    }
}
impl From<EntityId> for ElementId {
    fn from(id: EntityId) -> Self {
        Self("view".into(), id.as_u64())
    }
}
impl<K: Into<ElementId>, V: Hash> From<(K, V)> for ElementId {
    fn from((key, id): (K, V)) -> Self {
        let mut key = key.into();
        key.1 = fingerprint((key.1, id));
        key
    }
}
pub(crate) fn fingerprint(value: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

pub trait Render: 'static {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement
    where
        Self: Sized;
}
pub trait RenderOnce: 'static {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement;
}
pub trait IntoElement: 'static + Sized {
    fn into_any_element(self) -> AnyElement;
    fn into_any(self) -> AnyElement {
        self.into_any_element()
    }
}
pub trait ParentElement: Sized {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>);
    fn child(mut self, child: impl IntoElement) -> Self {
        self.extend([child.into_any_element()]);
        self
    }
    fn children<E: IntoElement>(mut self, children: impl IntoIterator<Item = E>) -> Self {
        self.extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }
}

pub trait Element: 'static {
    type Layout: 'static;
    type Geometry: 'static;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, Self::Layout);
    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        layout: &mut Self::Layout,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::Geometry;
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        layout: &mut Self::Layout,
        geometry: &mut Self::Geometry,
        window: &mut Window,
        cx: &mut App,
    );
    fn a11y_role(&self) -> Option<Role> {
        None
    }
    fn a11y_synthetic_children(&mut self, _: &mut Self::Geometry, _: &mut A11ySubtreeBuilder) {}
}

trait FrameNode {
    fn key(&self) -> Option<ElementId>;
    fn measure(&mut self, w: &mut Window, cx: &mut App) -> LayoutId;
    fn place(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App);
    fn draw(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App);
}
struct Node<E: Element> {
    item: E,
    layout: Option<E::Layout>,
    geometry: Option<E::Geometry>,
}
impl<E: Element> FrameNode for Node<E> {
    fn key(&self) -> Option<ElementId> {
        self.item.id()
    }
    fn measure(&mut self, w: &mut Window, cx: &mut App) -> LayoutId {
        let (layout, data) = self.item.request_layout(w, cx);
        self.layout = Some(data);
        layout
    }
    fn place(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let mut data = self
            .item
            .prepaint(bounds, self.layout.as_mut().unwrap(), w, cx);
        if let Some(role) = self.item.a11y_role()
            && w.access.enabled
        {
            let mut extra = A11ySubtreeBuilder::new(w.scope);
            self.item.a11y_synthetic_children(&mut data, &mut extra);
            w.access.insert_group(role, bounds, extra);
        }
        self.geometry = Some(data);
    }
    fn draw(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        self.item.paint(
            bounds,
            self.layout.as_mut().unwrap(),
            self.geometry.as_mut().unwrap(),
            w,
            cx,
        );
    }
}

pub struct AnyElement {
    node: Box<dyn FrameNode>,
    layout: Option<LayoutId>,
    bounds: Bounds<Pixels>,
    scope: u64,
}
impl<E: Element> IntoElement for E {
    fn into_any_element(self) -> AnyElement {
        AnyElement {
            node: Box::new(Node {
                item: self,
                layout: None,
                geometry: None,
            }),
            layout: None,
            bounds: Bounds::default(),
            scope: 0,
        }
    }
}
impl IntoElement for AnyElement {
    fn into_any_element(self) -> Self {
        self
    }
}
impl AnyElement {
    pub(crate) fn layout_id(&self) -> LayoutId {
        self.layout.unwrap()
    }
    pub fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> LayoutId {
        let parent = w.scope;
        self.scope = self
            .node
            .key()
            .map_or(parent, |key| fingerprint((parent, key)));
        w.scope = self.scope;
        let layout = self.node.measure(w, cx);
        self.layout = Some(layout);
        w.scope = parent;
        layout
    }
    pub fn layout_as_root(
        &mut self,
        available: Size<AvailableSpace>,
        w: &mut Window,
        cx: &mut App,
    ) -> Size<Pixels> {
        let id = self.request_layout(w, cx);
        w.compute_layout(id, available)
    }
    pub fn prepaint_at(&mut self, origin: Point<Pixels>, w: &mut Window, cx: &mut App) {
        let measured = w.layout_bounds(self.layout.expect("measure before placement"));
        self.bounds = Bounds::new(origin, measured.size);
        let scope = std::mem::replace(&mut w.scope, self.scope);
        let parent = std::mem::replace(&mut w.parent, origin);
        self.node.place(self.bounds, w, cx);
        w.parent = parent;
        w.scope = scope;
    }
    pub fn prepaint(&mut self, w: &mut Window, cx: &mut App) {
        let pos = w
            .layout_bounds(self.layout.expect("measure before placement"))
            .origin;
        self.prepaint_at(pos, w, cx);
    }
    pub fn paint(&mut self, w: &mut Window, cx: &mut App) {
        let scope = std::mem::replace(&mut w.scope, self.scope);
        let parent = std::mem::replace(&mut w.parent, self.bounds.origin);
        self.node.draw(self.bounds, w, cx);
        w.parent = parent;
        w.scope = scope;
    }
}
pub struct Component<T>(pub Option<T>);
#[macro_export]
macro_rules! component {
    ($name:ident) => {
        impl $crate::IntoElement for $name {
            fn into_any_element(self) -> $crate::AnyElement {
                $crate::IntoElement::into_any_element($crate::Component(Some(self)))
            }
        }
    };
}
impl<T: RenderOnce> Element for Component<T> {
    type Layout = AnyElement;
    type Geometry = ();
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        let mut child = self.0.take().unwrap().render(w, cx).into_any_element();
        (child.request_layout(w, cx), child)
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        child: &mut AnyElement,
        w: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint_at(b.origin, w, cx)
    }
    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        child.paint(w, cx)
    }
}

trait ViewState: Any {
    fn entity(&self) -> &dyn Any;
    fn id(&self) -> EntityId;
    fn render(&self, w: &mut Window, cx: &mut App) -> AnyElement;
}
impl<T: Render> ViewState for Entity<T> {
    fn entity(&self) -> &dyn Any {
        self
    }
    fn id(&self) -> EntityId {
        self.entity_id()
    }
    fn render(&self, w: &mut Window, app: &mut App) -> AnyElement {
        app.executor
            .1
            .clone()
            .measure(timing::Work::View(std::any::type_name::<T>()), || {
                self.update(app, |view, cx| view.render(w, cx).into_any_element())
            })
    }
}
#[derive(Clone)]
pub struct AnyView(Rc<dyn ViewState>);
impl std::fmt::Debug for AnyView {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_tuple("AnyView").field(&self.entity_id()).finish()
    }
}
impl<T: Render> From<Entity<T>> for AnyView {
    fn from(handle: Entity<T>) -> Self {
        Self(Rc::new(handle))
    }
}
impl<T: Render> IntoElement for Entity<T> {
    fn into_any_element(self) -> AnyElement {
        AnyView::from(self).into_any_element()
    }
}
impl<T: Render> Entity<T> {
    pub fn cached(self, style: StyleRefinement) -> AnyElement {
        AnyView::from(self).cached(style)
    }
}
impl AnyView {
    pub fn entity_id(&self) -> EntityId {
        self.0.id()
    }
    pub fn downcast<T: 'static>(self) -> std::result::Result<Entity<T>, Self> {
        self.0.entity().downcast_ref().cloned().ok_or(self)
    }
    pub(crate) fn render(&self, w: &mut Window, cx: &mut App) -> AnyElement {
        self.0.render(w, cx)
    }
    pub fn cached(self, style: StyleRefinement) -> AnyElement {
        CachedView { view: self, style }.into_any_element()
    }
}
impl Element for AnyView {
    type Layout = AnyElement;
    type Geometry = ();
    fn id(&self) -> Option<ElementId> {
        Some(self.entity_id().into())
    }
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        // A fresh render replaces this view's old animation request.
        w.pulse_views.remove(&self.entity_id());
        w.with_view(self.entity_id(), cx, |w, cx| {
            let mut content = self.render(w, cx);
            (content.request_layout(w, cx), content)
        })
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        child: &mut AnyElement,
        w: &mut Window,
        cx: &mut App,
    ) {
        w.with_view(self.entity_id(), cx, |w, cx| {
            child.prepaint_at(b.origin, w, cx)
        })
    }
    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        w.with_view(self.entity_id(), cx, |w, cx| child.paint(w, cx))
    }
}

pub struct Empty;
impl Element for Empty {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (w.request_layout(Style::default(), [], cx), ())
    }
    fn prepaint(&mut self, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(&mut self, _: Bounds<Pixels>, _: &mut (), _: &mut (), _: &mut Window, _: &mut App) {}
}
pub struct EmptyView;
impl Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

type Prepare<S> = Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> S>;
type Draw<S> = Box<dyn FnOnce(Bounds<Pixels>, S, &mut Window, &mut App)>;

pub struct Canvas<S> {
    style: StyleRefinement,
    prepare: Option<Prepare<S>>,
    draw: Option<Draw<S>>,
}
pub fn canvas<S: 'static>(
    prepare: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> S + 'static,
    draw: impl FnOnce(Bounds<Pixels>, S, &mut Window, &mut App) + 'static,
) -> Canvas<S> {
    Canvas {
        style: Default::default(),
        prepare: Some(Box::new(prepare)),
        draw: Some(Box::new(draw)),
    }
}
impl<S> Styled for Canvas<S> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
impl<S: 'static> Element for Canvas<S> {
    type Layout = ();
    type Geometry = Option<S>;
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (w.request_layout(self.style.layout.clone(), [], cx), ())
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Option<S> {
        self.prepare.take().map(|f| f(b, w, cx))
    }
    fn paint(
        &mut self,
        b: Bounds<Pixels>,
        _: &mut (),
        state: &mut Option<S>,
        w: &mut Window,
        cx: &mut App,
    ) {
        if let (Some(draw), Some(data)) = (self.draw.take(), state.take())
            && self.style.visible
        {
            w.with_opacity(self.style.opacity, |w| draw(b, data, w, cx));
        }
    }
}
