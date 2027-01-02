//! Each window owns a layout arena and the last complete, interactive frame.
//! Frames have no periodic driver. Input, data changes and explicit motion
//! requests are the only reasons for a visible window to schedule another one.
use crate::*;
use crate::{cache::ViewCache, platform::NativeWindow, state::Listeners};
use anyhow::Result;
use raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle};
use std::{
    any::{Any, TypeId},
    collections::{HashMap, HashSet},
    rc::Rc,
};
use taffy::{AvailableSpace as Space, Size as TSize, TaffyTree};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum WindowBackgroundAppearance {
    #[default]
    Opaque,
    Transparent,
    Blurred,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowBounds {
    Windowed(Bounds<Pixels>),
}
#[derive(Clone, Copy)]
pub struct Screen(pub(crate) Bounds<Pixels>);
impl Screen {
    pub fn visible_bounds(self) -> Bounds<Pixels> {
        self.0
    }
}
impl Bounds<Pixels> {
    pub fn centered(screen: Option<Screen>, size: Size<Pixels>, cx: &App) -> Self {
        let Some(screen) = screen.or_else(|| cx.primary_display()) else {
            return Self::new(Default::default(), size);
        };
        let b = screen.0;
        let size = crate::size(size.width.min(b.size.width), size.height.min(b.size.height));
        Self::new(b.center() - Point::from(size) * 0.5, size)
    }
}
/// Button geometry stays in AppKit points. Only the title bar follows UI zoom.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrafficLights {
    pub bar_height: f32,
    pub diameter: f32,
    pub margin: f32,
    pub spacing: f32,
}

#[derive(Default)]
pub struct TitlebarOptions {
    pub title: Option<SharedString>,
    pub appears_transparent: bool,
    pub traffic_lights: Option<TrafficLights>,
}
pub struct WindowOptions {
    pub window_bounds: Option<WindowBounds>,
    pub window_min_size: Option<Size<Pixels>>,
    pub window_background: WindowBackgroundAppearance,
    pub titlebar: Option<TitlebarOptions>,
    pub app_owns_titlebar_drag: bool,
    pub show: bool,
}
impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            window_bounds: None,
            window_min_size: None,
            window_background: Default::default(),
            titlebar: None,
            app_owns_titlebar_drag: false,
            show: true,
        }
    }
}

type FrameJob = Box<dyn FnOnce(&mut Window, &mut App)>;
type CloseHandler = Box<dyn FnMut(&mut Window, &mut App) -> bool>;
type Measurement = Box<dyn FnMut(TSize<Option<f32>>, TSize<Space>) -> TSize<f32>>;
pub(crate) type Watchers = Listeners<dyn FnMut(&mut Window, &mut App)>;
#[derive(Default)]
pub(crate) struct Signals {
    pub active: Watchers,
    pub bounds: Watchers,
    pub visible: Watchers,
    pub lost: Watchers,
    pub focus: HashMap<FocusHandle, Watchers>,
    pub blur: HashMap<FocusHandle, Watchers>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameState {
    Idle,
    Scheduled,
    Submitted,
}

pub struct Window {
    opened: std::time::Instant,
    pulse: Option<Task<()>>,
    pulse_due: bool,
    handle: AnyWindowHandle,
    pub(crate) native: Option<NativeWindow>,
    root: Option<AnyView>,
    pub(crate) removed: bool,
    close: Option<CloseHandler>,
    ui_scale: f32,
    pub(crate) scale: f32,
    pub(crate) extent: Size<Pixels>,
    pub(crate) visible: bool,
    simulated_fullscreen: bool,
    pub(crate) active: bool,
    pub(crate) signals: Signals,
    pub(crate) needs_paint: bool,
    frame_state: FrameState,
    retrying_frame: bool,
    pub(crate) next_frame: Vec<FrameJob>,
    pub(crate) animation: HashSet<EntityId>,
    pub(crate) invalid: HashSet<EntityId>,
    pub(crate) views: HashSet<EntityId>,
    next_id: u64,
    pub(crate) cache: ViewCache,
    pub(crate) keyed: HashMap<u64, Box<dyn Any>>,
    pub(crate) pins: Vec<u64>,
    pub(crate) mounted: Vec<u64>,
    layout: TaffyTree<Measurement>,
    pub(crate) scope: u64,
    view: Option<EntityId>,
    pub(crate) parent: Point<Pixels>,
    pub(crate) mask: ContentMask<Pixels>,
    pub(crate) opacity: f32,
    rem: Pixels,
    pub(crate) typography: TextStyle,
    pub(crate) text: Rc<WindowTextSystem>,
    pub(crate) frame: Frame,
    pub(crate) overlays: Vec<overlay::Layer>,
    pub(crate) access: access::Tree,
    pub(crate) input: interaction::Input,
    pub(crate) renderer: Option<render::Renderer>,
}
impl Window {
    pub(crate) fn open(
        handle: AnyWindowHandle,
        options: WindowOptions,
        cx: &mut App,
    ) -> Result<Self> {
        let bounds = options
            .window_bounds
            .map(|WindowBounds::Windowed(b)| b)
            .unwrap_or_else(|| Bounds::centered(None, size(px(1440.), px(900.)), cx));
        let native = if cx.is_test() {
            None
        } else {
            Some(NativeWindow::new(handle.id, bounds, &options)?)
        };
        let scale = native.as_ref().map_or(2., NativeWindow::scale);
        let mut layout = TaffyTree::with_capacity(384);
        layout.disable_rounding();
        let mut w = Self {
            opened: cx.background_executor().now(),
            pulse: None,
            pulse_due: false,
            handle,
            native,
            root: None,
            removed: false,
            close: None,
            ui_scale: 1.,
            scale,
            extent: bounds.size,
            visible: false,
            simulated_fullscreen: false,
            active: false,
            signals: Default::default(),
            needs_paint: true,
            frame_state: FrameState::Idle,
            retrying_frame: false,
            next_frame: vec![],
            animation: HashSet::new(),
            invalid: HashSet::new(),
            views: HashSet::new(),
            next_id: 0,
            cache: Default::default(),
            keyed: HashMap::new(),
            pins: vec![],
            mounted: vec![],
            layout,
            scope: 0,
            view: None,
            parent: Point::default(),
            mask: ContentMask {
                bounds: Bounds::new(Point::default(), bounds.size),
            },
            opacity: 1.,
            rem: px(16.),
            typography: TextStyle::default(),
            text: Rc::new(WindowTextSystem::new(cx.text.clone())),
            frame: Default::default(),
            overlays: vec![],
            access: Default::default(),
            input: Default::default(),
            renderer: None,
        };
        if options.show {
            w.activate_window();
        }
        Ok(w)
    }
    pub(crate) fn set_root(&mut self, root: AnyView) {
        self.view = Some(root.entity_id());
        self.root = Some(root);
    }
    pub(crate) fn root_view(&self) -> AnyView {
        self.root.clone().expect("unmounted window")
    }
    #[cfg(feature = "test-support")]
    pub fn root<T: 'static>(&self) -> Option<Entity<T>> {
        self.root.clone()?.downcast().ok()
    }
    pub fn window_handle(&self) -> AnyWindowHandle {
        self.handle
    }
    pub fn viewport_size(&self) -> Size<Pixels> {
        self.extent / self.ui_scale
    }
    pub fn scale_factor(&self) -> f32 {
        self.scale * self.ui_scale
    }
    pub fn ui_scale(&self) -> f32 {
        self.ui_scale
    }
    pub fn set_ui_scale(&mut self, scale: f32, _: &mut App) {
        if scale.is_finite() && scale > 0. && self.ui_scale != scale {
            self.ui_scale = scale;
            if let Some(host) = &self.native {
                host.set_ui_scale(scale);
            }
            self.refresh();
        }
    }
    pub fn pixel_snap(&self, value: Pixels) -> Pixels {
        (value * self.scale_factor()).round() / self.scale_factor()
    }
    pub fn rem_size(&self) -> Pixels {
        self.rem
    }
    #[cfg(feature = "test-support")]
    pub fn set_rem_size(&mut self, size: Pixels) {
        self.rem = size;
    }
    pub fn text_system(&self) -> &Rc<WindowTextSystem> {
        &self.text
    }
    pub fn text_style(&self) -> TextStyle {
        self.typography.clone()
    }
    pub fn line_height(&self) -> Pixels {
        self.typography.height(self.rem)
    }
    pub fn current_view(&self) -> EntityId {
        self.view.expect("no current view")
    }
    pub(crate) fn with_view<R>(
        &mut self,
        id: EntityId,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut App) -> R,
    ) -> R {
        cx.track_read(id);
        let prev = self.view.replace(id);
        let result = f(self, cx);
        self.view = prev;
        result
    }
    pub fn use_keyed_state<T: 'static>(
        &mut self,
        id: impl Into<ElementId>,
        cx: &mut App,
        init: impl FnOnce(&mut Window, &mut Context<T>) -> T,
    ) -> Entity<T> {
        let key = fingerprint((
            self.scope,
            self.current_view(),
            id.into(),
            TypeId::of::<T>(),
        ));
        self.pins.push(key);
        let handle = if let Some(state) = self.keyed.get(&key) {
            state.downcast_ref::<Entity<T>>().unwrap().clone()
        } else {
            let value = cx.new_entity(|cx| init(self, cx));
            self.keyed.insert(key, Box::new(value.clone()));
            value
        };
        cx.track_read(handle.entity_id());
        handle
    }
    pub(crate) fn auto_id(&mut self) -> u64 {
        self.next_id += 1;
        fingerprint((self.scope, self.next_id))
    }
    pub(crate) fn container(&mut self, mut style: Style, children: &[LayoutId]) -> LayoutId {
        // A one-point inset can be fractional at user zoom. Snap it before
        // flex distribution so both edges consume the same number of pixels.
        if self.scale_factor().fract() != 0. {
            style.margin = style.margin.map(|value| {
                let raw = value.into_raw();
                if raw.tag() == taffy::style::CompactLength::LENGTH_TAG {
                    self.pixel_snap(px(raw.value())).into()
                } else {
                    value
                }
            });
            for rule in [&mut style.size, &mut style.min_size, &mut style.max_size] {
                *rule = rule.map(|value| {
                    value
                        .into_option()
                        .map_or(value, |v| self.pixel_snap(px(v)).into())
                });
            }
        }
        self.layout.new_with_children(style, children).unwrap()
    }
    pub fn request_layout(
        &mut self,
        style: Style,
        children: impl IntoIterator<Item = LayoutId>,
        _: &mut App,
    ) -> LayoutId {
        let mut kids = children.into_iter();
        let Some(first) = kids.next() else {
            return self.layout.new_leaf(style).unwrap();
        };
        let mut ids = Vec::with_capacity(1 + kids.size_hint().0);
        ids.push(first);
        ids.extend(kids);
        self.layout.new_with_children(style, &ids).unwrap()
    }
    pub fn measure_content(
        &mut self,
        style: Style,
        mut fit: impl FnMut(Option<Pixels>) -> Size<Pixels> + 'static,
    ) -> LayoutId {
        self.measure(style, move |known, available| {
            let width = known.width.or(match available.width {
                Space::Definite(value) => Some(value),
                Space::MinContent => Some(0.),
                Space::MaxContent => None,
            });
            let size = fit(width.map(|v| px(v.max(0.))));
            TSize {
                width: known.width.unwrap_or(size.width.0),
                height: known.height.unwrap_or(size.height.0),
            }
        })
    }
    pub(crate) fn measure(
        &mut self,
        style: Style,
        f: impl FnMut(TSize<Option<f32>>, TSize<Space>) -> TSize<f32> + 'static,
    ) -> LayoutId {
        self.layout
            .new_leaf_with_context(style, Box::new(f))
            .unwrap()
    }
    pub(crate) fn compute_layout(
        &mut self,
        id: LayoutId,
        available: Size<AvailableSpace>,
    ) -> Size<Pixels> {
        self.layout
            .compute_layout_with_measure(
                id,
                TSize {
                    width: available.width.into(),
                    height: available.height.into(),
                },
                |known, available, _, measure, _| match measure {
                    Some(f) => f(known, available),
                    None => TSize {
                        width: known.width.unwrap_or(0.),
                        height: known.height.unwrap_or(0.),
                    },
                },
            )
            .unwrap();
        self.layout_bounds(id).size
    }
    pub fn layout_bounds(&self, id: LayoutId) -> Bounds<Pixels> {
        let rect = self.layout.layout(id).unwrap();
        let pos = self.parent + point(px(rect.location.x), px(rect.location.y));
        let end = pos + point(px(rect.size.width), px(rect.size.height));
        let top_left = pos.map(|x| self.pixel_snap(x));
        Bounds::new(
            top_left,
            (end.map(|x| self.pixel_snap(x)) - top_left).into(),
        )
    }
    pub(crate) fn vertical_padding(&self, id: LayoutId) -> (Pixels, Pixels) {
        let p = self.layout.layout(id).unwrap().padding;
        (px(p.top), px(p.bottom))
    }
    pub(crate) fn content_size(&self, id: LayoutId) -> Size<Pixels> {
        let l = self.layout.layout(id).unwrap();
        size(
            px(l.content_size.width + l.padding.right),
            px(l.content_size.height + l.padding.bottom),
        )
    }
    pub fn with_element_offset<R>(
        &mut self,
        offset: Point<Pixels>,
        f: impl FnOnce(&mut Window) -> R,
    ) -> R {
        self.parent += offset;
        let value = f(self);
        self.parent -= offset;
        value
    }
    pub fn content_mask(&self) -> ContentMask<Pixels> {
        self.mask
    }
    pub fn with_content_mask<R>(
        &mut self,
        clip: Option<ContentMask<Pixels>>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let old = self.mask;
        if let Some(mask) = clip {
            self.mask.bounds = old.bounds.intersect(&mask.bounds);
        }
        let result = f(self);
        self.mask = old;
        result
    }
    pub fn paint_layer<R>(
        &mut self,
        bounds: Bounds<Pixels>,
        draw: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_content_mask(Some(ContentMask { bounds }), draw)
    }
    pub(crate) fn with_opacity<R>(&mut self, factor: f32, f: impl FnOnce(&mut Self) -> R) -> R {
        let old = self.opacity;
        self.opacity *= factor;
        let result = f(self);
        self.opacity = old;
        result
    }
    /// Timestamp used to start or retarget paint-only motion on the shared clock.
    pub fn pulse_time(&self, cx: &App) -> u64 {
        cx.background_executor()
            .now()
            .duration_since(self.opened)
            .as_millis() as u64
    }

    /// Only live paint in the current frame, including its cached segments,
    /// can keep this 20 Hz clock alive.
    fn sample_pulses(&mut self, cx: &App) {
        self.pulse_due = false;
        if !self.visible || !self.frame.has_pulses() {
            self.pulse = None;
            return;
        }
        if cx.reduce_motion() {
            self.frame.sample_pulses(0);
            self.pulse = None;
            return;
        }
        let elapsed = self.pulse_time(cx);
        self.frame.sample_pulses(elapsed);
        if !self.frame.has_pulses() {
            self.pulse = None;
            return;
        }
        if self.pulse.is_none() {
            const PULSE_MS: u64 = 50;
            let handle = self.handle;
            let opened = self.opened;
            let executor = cx.background_executor().clone();
            self.pulse = Some(cx.spawn(async move |cx| {
                loop {
                    let elapsed = executor.now().duration_since(opened).as_millis() as u64;
                    executor
                        .timer(std::time::Duration::from_millis(
                            PULSE_MS - elapsed % PULSE_MS,
                        ))
                        .await;
                    let keep_running = handle.update(cx, |_, w, cx| {
                        if !w.visible || cx.reduce_motion() || !w.frame.has_pulses() {
                            w.pulse_due = false;
                            w.pulse = None;
                            return false;
                        }
                        w.pulse_due = true;
                        true
                    });
                    if !keep_running.unwrap_or(false) {
                        break;
                    }
                }
            }));
        }
    }
    #[cfg(feature = "test-support")]
    pub fn pulse_pending(&self) -> bool {
        self.pulse.is_some()
    }
    pub fn request_animation_frame(&mut self) {
        self.animation.insert(self.current_view());
    }
    pub fn on_next_frame(&mut self, f: impl FnOnce(&mut Window, &mut App) + 'static) {
        self.next_frame.push(Box::new(f));
    }
    pub fn refresh(&mut self) {
        self.cache.clear();
        self.needs_paint = true;
    }
    pub(crate) fn invalidate(&mut self, id: EntityId) {
        if self.views.contains(&id) || Some(id) == self.view {
            self.invalid.insert(id);
            self.needs_paint = true;
        }
    }
    pub(crate) fn needs_frame(&self) -> bool {
        self.needs_paint || self.pulse_due
    }

    /// A full draw always wins if input arrived during a pulse. Only a full
    /// draw changes accessibility nodes, input routing and pinned resources.
    pub(crate) fn draw_pending(&mut self, cx: &mut App) -> bool {
        if self.needs_paint {
            self.draw(cx);
            true
        } else {
            cx.executor
                .1
                .measure(timing::Work::Paint, || self.sample_pulses(cx));
            false
        }
    }
    pub(crate) fn schedule_if_needed(&mut self) {
        if self.frame_state != FrameState::Idle || !self.visible || self.removed {
            return;
        }
        if let Some(host) = &self.native {
            if self.needs_frame() {
                self.frame_state = FrameState::Scheduled;
                host.invalidate();
            } else if !self.next_frame.is_empty() || !self.animation.is_empty() {
                self.frame_state = FrameState::Scheduled;
                host.animate();
            }
        }
    }
    // Occlusion can cancel a pending display tick. It cannot cancel work the
    // GPU already owns, even if the window becomes visible again immediately.
    pub(crate) fn clear_scheduled_frame(&mut self) {
        if self.frame_state == FrameState::Scheduled {
            self.frame_state = FrameState::Idle;
        }
    }
    pub(crate) fn begin_frame(&mut self, cx: &mut App) -> bool {
        self.clear_scheduled_frame();
        if !self.visible || self.frame_state == FrameState::Submitted {
            return false;
        }
        if !self.animation.is_empty() {
            self.invalid.extend(self.animation.drain());
            self.needs_paint = true;
        }
        for job in std::mem::take(&mut self.next_frame) {
            job(self, cx);
        }
        true
    }
    pub(crate) fn frame_submitted(&mut self) {
        self.frame_state = FrameState::Submitted;
    }
    pub(crate) fn frame_complete(&mut self, success: bool) {
        self.frame_state = FrameState::Idle;
        // A failed final frame would otherwise leave the old pixels on screen
        // until new input. Retry once on the next display tick, never in a loop.
        self.retrying_frame = !success && !self.retrying_frame;
        if self.retrying_frame {
            self.on_next_frame(|w, _| w.needs_paint = true);
        }
    }
    pub fn draw(&mut self, cx: &mut App) {
        self.needs_paint = false;
        self.layout.clear();
        self.frame.reset();
        self.pins.clear();
        self.mounted.clear();
        self.next_id = 0;
        self.scope = 0;
        self.parent = Point::default();
        self.opacity = 1.;
        self.typography = TextStyle::default();
        let viewport = self.viewport_size();
        self.mask.bounds = Bounds::new(Point::default(), viewport);
        self.access.start(self.mask.bounds, self.scale_factor());
        let mut dependencies = std::mem::take(&mut self.views);
        dependencies.clear();
        let parent = cx.state.rendering.replace(Some(dependencies));
        let clock = cx.executor.1.clone();
        let mut root = self.root_view().into_any_element();
        clock.measure(timing::Work::Layout, || {
            root.layout_as_root(viewport.map(AvailableSpace::Definite), self, cx)
        });
        clock.measure(timing::Work::Prepaint, || {
            root.prepaint_at(Point::default(), self, cx)
        });
        clock.measure(timing::Work::Paint, || {
            root.paint(self, cx);
            self.paint_overlays(cx);
        });
        self.views = cx.state.rendering.replace(parent).unwrap();
        self.sample_pulses(cx);
        self.invalid.clear();
        self.cache.retain(&self.mounted);
        self.pins.sort_unstable();
        self.keyed
            .retain(|key, _| self.pins.binary_search(key).is_ok());
        self.layout.clear();
        self.update_interaction(cx);
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn is_window_active(&self) -> bool {
        self.active
    }
    pub fn is_fullscreen(&self) -> bool {
        self.native
            .as_ref()
            .map_or(self.simulated_fullscreen, NativeWindow::fullscreen)
    }
    pub fn hide_window(&self) {
        if let Some(host) = &self.native {
            host.hide();
        }
    }
    /// Return keyboard input to the canvas after using an embedded native view.
    pub fn focus_content(&self) {
        if let Some(host) = &self.native {
            host.focus_content();
        }
    }
    /// Let macOS dictate into the active text client once its selection is ready.
    pub fn start_dictation(&mut self, editor: FocusHandle) {
        self.on_next_frame(move |window, _| {
            if editor.is_focused(window)
                && let Some(host) = &window.native
            {
                host.focus_content();
                host.start_dictation();
            }
        });
    }
    pub fn activate_window(&mut self) {
        if let Some(host) = &self.native {
            // Only AppKit can confirm that a requested window became key
            // and visible. Pre-setting either flag suppresses its observers.
            host.show();
        } else {
            self.active = true;
            self.visible = true;
        }
    }
    pub fn minimize_window(&mut self) {
        if let Some(host) = &self.native {
            host.minimize();
        }
    }
    pub fn zoom_window(&mut self) {
        if let Some(host) = &self.native {
            host.zoom();
        }
    }
    pub fn toggle_fullscreen(&mut self) {
        if let Some(host) = &self.native {
            host.toggle_fullscreen();
        } else {
            self.simulated_fullscreen = !self.simulated_fullscreen;
            self.refresh();
        }
    }
    pub fn titlebar_double_click(&mut self) {
        if let Some(host) = &self.native {
            host.double_click();
        }
    }
    pub fn start_window_move(&self) {
        if let Some(host) = &self.native {
            host.drag();
        }
    }
    /// Blur the desktop behind a see-through window. Returns whether it could.
    pub fn set_background_blur(&mut self, radius: u32) -> bool {
        self.native.as_ref().is_some_and(|host| host.blur(radius))
    }
    /// Draw the window buttons for a light page instead of a dark one.
    pub fn set_light_titlebar(&mut self, light: bool) {
        if let Some(host) = &self.native {
            host.light(light);
        }
    }
    pub fn set_background_appearance(&mut self, mode: WindowBackgroundAppearance) {
        if let Some(host) = &self.native {
            host.background(mode);
        }
    }
    #[cfg(feature = "test-support")]
    pub fn resize(&mut self, size: Size<Pixels>) {
        self.extent = size;
        self.refresh();
    }
    pub fn on_window_should_close(
        &mut self,
        _: &mut App,
        f: impl FnMut(&mut Window, &mut App) -> bool + 'static,
    ) {
        self.close = Some(Box::new(f));
    }
    pub(crate) fn close_requested(&mut self, cx: &mut App) {
        let mut handler = self.close.take();
        let allowed = handler.as_mut().is_none_or(|f| f(self, cx));
        self.close = handler;
        if allowed {
            self.remove_window();
        }
    }
    pub fn remove_window(&mut self) {
        self.removed = true;
    }
}
impl HasWindowHandle for Window {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        let host = self.native.as_ref().ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(host.view()));
        // NativeWindow holds the view for at least the lifetime of this borrow.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(all(test, feature = "test-support"))]
#[test]
fn input_and_accessibility_win_over_an_already_scheduled_pulse() {
    let mut app = TestAppContext::new();
    let window = app.add_window(|_, _| EmptyView);
    app.update_window(window.into(), |_, w, cx| {
        w.access.enabled = true;
        w.draw(cx);
        let before = w.debug_a11y_tree_json();
        w.pulse_due = true;
        assert!(w.needs_frame());
        assert!(!w.draw_pending(cx));
        assert_eq!(w.debug_a11y_tree_json(), before);
        assert!(!w.needs_frame());

        w.frame_submitted();
        w.pulse_due = true;
        w.refresh();
        assert!(!w.begin_frame(cx));
        w.frame_complete(true);
        assert!(w.begin_frame(cx));
        assert!(w.draw_pending(cx));
        assert!(!w.needs_frame());
    })
    .unwrap();
}

#[cfg(all(test, feature = "test-support"))]
#[test]
fn frame_completion_keeps_new_input_and_retries_a_lost_frame_only_once() {
    let mut app = TestAppContext::new();
    let window = app.add_window(|_, _| EmptyView);
    app.update_window(window.into(), |_, w, cx| {
        w.frame_submitted();
        w.refresh();
        w.frame_complete(true);
        assert!(w.needs_paint);
        assert_eq!(w.frame_state, FrameState::Idle);
        w.draw(cx);
        w.frame_complete(false);
        assert!(!w.needs_paint);
        assert!(w.begin_frame(cx));
        assert!(w.needs_paint);
        w.draw(cx);
        w.frame_complete(false);
        assert!(w.next_frame.is_empty() && !w.needs_paint);

        // An unrelated successful frame restores the next retry.
        w.frame_complete(true);
        w.frame_complete(false);
        assert_eq!(w.next_frame.len(), 1);
    })
    .unwrap();
}

#[cfg(all(test, feature = "test-support"))]
#[test]
fn hiding_a_window_only_cancels_a_frame_that_has_not_reached_the_gpu() {
    let mut app = TestAppContext::new();
    let window = app.add_window(|_, _| EmptyView);
    app.update_window(window.into(), |_, w, _| {
        w.frame_state = FrameState::Scheduled;
        w.visible = false;
    })
    .unwrap();
    app.update_window(window.into(), |_, w, _| {
        assert_eq!(w.frame_state, FrameState::Idle);
        w.visible = true;
    })
    .unwrap();
    app.update_window(window.into(), |_, w, _| {
        w.frame_submitted();
        w.visible = false;
        w.on_next_frame(|w, _| w.refresh());
    })
    .unwrap();
    app.update_window(window.into(), |_, w, _| w.visible = true)
        .unwrap();
    app.update_window(window.into(), |_, w, cx| {
        assert!(!w.begin_frame(cx));
        assert_eq!(w.next_frame.len(), 1);
        w.frame_complete(true);
        assert!(w.begin_frame(cx));
        assert!(w.needs_paint && w.next_frame.is_empty());
    })
    .unwrap();
}
