//! The test driver supplies a controllable clock and offscreen window. Input,
//! layout, text and (when requested) Metal rendering are the production paths.
use crate::app::Store;
use crate::*;
use anyhow::{Result, anyhow};
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
    time::Duration,
};

#[derive(Clone)]
pub struct TestAppContext {
    state: Store,
    foreground: ForegroundExecutor,
}
impl Default for TestAppContext {
    fn default() -> Self {
        Self::new()
    }
}
impl TestAppContext {
    pub fn new() -> Self {
        Self::create(None)
    }
    pub fn to_async(&self) -> AsyncApp {
        self.inspect(App::to_async)
    }
    fn create(assets: Option<Arc<dyn AssetSource>>) -> Self {
        let executor = BackgroundExecutor::simulated();
        let state = App::create(executor.clone(), assets, true);
        let foreground = state.borrow().foreground_executor().clone();
        Self { state, foreground }
    }
    pub fn update<R>(&mut self, work: impl FnOnce(&mut App) -> R) -> R {
        self.transact(work)
    }
    pub fn update_window<R>(
        &mut self,
        handle: AnyWindowHandle,
        work: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R> {
        handle.update(self, work)
    }
    pub fn executor(&self) -> BackgroundExecutor {
        self.foreground.0.clone()
    }
    pub fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground.clone()
    }
    pub fn background_executor(&self) -> BackgroundExecutor {
        self.executor()
    }
    pub fn advance_clock(&self, d: Duration) {
        self.executor().advance_clock(d);
    }
    pub fn add_window<T: Render>(
        &mut self,
        create: impl FnOnce(&mut Window, &mut Context<T>) -> T,
    ) -> WindowHandle<T> {
        let target = self.transact(|app| {
            app.open_window(WindowOptions::default(), |w, cx| {
                cx.new_entity(|cx| create(w, cx))
            })
            .unwrap()
        });
        self.run_until_parked();
        target
    }
    pub fn add_window_view<T: Render>(
        &mut self,
        create: impl FnOnce(&mut Window, &mut Context<T>) -> T,
    ) -> (Entity<T>, VisualTestContext) {
        let target = self.add_window(create);
        (
            target.root(self).unwrap(),
            VisualTestContext::from_window(target.into(), self),
        )
    }
    pub fn run_until_parked(&mut self) {
        for _ in 0..128 {
            self.executor().run_until_parked();
            // Keep presentation in creation order. When a window opens, the
            // previous key window loses focus before the new one draws.
            let pending = self.inspect(|app| {
                app.windows()
                    .into_iter()
                    .filter(|handle| app.windows.get(&handle.id).is_some_and(Window::needs_frame))
                    .collect::<Vec<_>>()
            });
            if pending.is_empty() {
                return;
            }
            for handle in pending {
                let _ = handle.update(self, |_, w, cx| w.draw_pending(cx));
            }
        }
        panic!("the window did not settle after 128 redraws");
    }
    pub fn refresh(&mut self) -> Result<()> {
        for w in self.inspect(App::windows) {
            w.update(self, |_, w, cx| {
                w.draw(cx);
            })?;
        }
        Ok(())
    }
    pub fn simulate_window_resize(&mut self, h: AnyWindowHandle, size: Size<Pixels>) {
        h.update(self, |_, w, cx| {
            w.resize(size);
            w.signals.bounds.snapshot().for_each(|f| f(w, cx));
        })
        .unwrap();
        self.run_until_parked();
    }
    pub fn simulate_input(&mut self, h: AnyWindowHandle, text: &str) {
        self.run_until_parked();
        h.update(self, |_, w, cx| {
            w.edit_text(editing::Edit::Insert(None, text.into()), cx);
        })
        .unwrap();
        self.run_until_parked();
    }
    pub fn simulate_keystrokes(&mut self, h: AnyWindowHandle, text: &str) {
        self.run_until_parked();
        for spec in text.split_whitespace() {
            let key = Keystroke::parse(spec).unwrap();
            h.update(self, |_, w, cx| {
                if !w.dispatch_keystroke(key.clone(), cx)
                    && !key.modifiers.platform
                    && !key.modifiers.control
                    && let Some(ch) = key.key_char
                {
                    w.edit_text(editing::Edit::Insert(None, ch), cx);
                }
            })
            .unwrap();
            self.run_until_parked();
        }
    }
    pub fn has_pending_prompt(&self) -> bool {
        self.inspect(|app| !app.dialogs.pending.is_empty())
    }
    pub fn pending_prompt(&self) -> Option<(String, Vec<String>)> {
        self.inspect(|app| {
            app.dialogs
                .pending
                .front()
                .map(|(title, opts, _)| (title.clone(), opts.clone()))
        })
    }
    pub fn simulate_prompt_answer(&mut self, name: &str) {
        self.transact(|app| {
            let (_, buttons, tx) = app.dialogs.pending.pop_front().expect("missing prompt");
            let index = buttons
                .iter()
                .position(|label| label == name)
                .unwrap_or_else(|| panic!("missing button {name} in {buttons:?}"));
            let _ = tx.send(index);
        });
        self.run_until_parked();
    }
    pub fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.inspect(App::read_from_clipboard)
    }
    pub fn condition<'a, T: 'static>(
        &'a self,
        value: &'a Entity<T>,
        predicate: impl Fn(&T, &App) -> bool + 'a,
    ) -> impl Future<Output = ()> + 'a {
        futures::future::poll_fn(move |cx| {
            if value.read_with(self, |v, app| predicate(v, app)) {
                std::task::Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        })
    }
}
impl Drop for TestAppContext {
    fn drop(&mut self) {
        if std::rc::Rc::strong_count(&self.state) == 1 {
            self.executor().close();
        }
    }
}
impl AppContext for TestAppContext {
    fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let mut app = self.state.borrow_mut();
        let result = f(&mut app);
        app.finish();
        result
    }
    fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        f(&self.state.borrow())
    }
}
impl Window {
    pub fn simulate_next_frame(&mut self, cx: &mut App) -> usize {
        let count = self.animation.len() + self.next_frame.len();
        if self.begin_frame(cx) { count } else { 0 }
    }
    pub fn simulate_mouse_move(&mut self, position: Point<Pixels>, cx: &mut App) {
        self.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }),
            cx,
        );
    }
    pub fn logical_to_platform_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        bounds.map(|v| v * self.ui_scale())
    }
    pub fn platform_scale_factor(&self) -> f32 {
        self.scale
    }
    pub fn window_bounds(&self) -> Size<Pixels> {
        self.extent
    }
}

pub struct VisualTestContext {
    pub cx: TestAppContext,
    pub window: AnyWindowHandle,
}
impl VisualTestContext {
    pub fn from_window(window: AnyWindowHandle, cx: &mut TestAppContext) -> Self {
        cx.run_until_parked();
        Self {
            window,
            cx: cx.clone(),
        }
    }
    pub fn update<R>(&mut self, work: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.window
            .update(&mut self.cx, |_, w, app| work(w, app))
            .unwrap()
    }
    pub fn debug_bounds(&self, selector: &str) -> Option<Bounds<Pixels>> {
        self.inspect(|app| app.windows.get(&self.window.id)?.debug_bounds(selector))
    }
    pub fn cursor_style(&self) -> CursorStyle {
        self.inspect(|app| app.windows.get(&self.window.id)?.cursor_style())
            .unwrap_or_default()
    }
    pub fn refresh(&mut self) -> Result<()> {
        self.window.update(&mut self.cx, |_, w, cx| {
            w.draw(cx);
        })
    }
    pub fn simulate_event(&mut self, event: impl InputEvent) {
        self.update(|w, cx| w.dispatch_event(event.to_platform_input(), cx));
        self.run_until_parked();
    }
    pub fn simulate_click(&mut self, position: Point<Pixels>, modifiers: Modifiers) {
        self.simulate_mouse_down(position, MouseButton::Left, modifiers);
        self.simulate_mouse_up(position, MouseButton::Left, modifiers);
    }
    pub fn simulate_mouse_down(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseDownEvent {
            position,
            modifiers,
            button,
            click_count: 1,
        });
    }
    pub fn simulate_mouse_up(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseUpEvent {
            position,
            modifiers,
            button,
            click_count: 1,
        });
    }
    pub fn simulate_mouse_move(
        &mut self,
        position: Point<Pixels>,
        pressed_button: impl Into<Option<MouseButton>>,
        modifiers: Modifiers,
    ) {
        self.simulate_event(MouseMoveEvent {
            position,
            modifiers,
            pressed_button: pressed_button.into(),
        });
    }
    pub fn simulate_keystrokes(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(self.window, keys);
    }
    pub fn simulate_input(&mut self, s: &str) {
        self.cx.simulate_input(self.window, s);
    }
    pub fn simulate_resize(&mut self, size: Size<Pixels>) {
        self.cx.simulate_window_resize(self.window, size);
    }
    pub fn simulate_scale_factor_change(&mut self, factor: f32) {
        self.update(|w, cx| {
            w.scale = factor;
            w.refresh();
            w.signals.bounds.snapshot().for_each(|f| f(w, cx));
        });
        self.run_until_parked();
    }
    pub fn deactivate_window(&mut self) {
        self.update(|w, _| w.active = false);
        self.run_until_parked();
    }
    pub fn simulate_window_visibility(&mut self, visible: bool) {
        self.update(|w, _| w.visible = visible);
        self.run_until_parked();
    }
    pub fn dispatch_action(&mut self, a: impl Action) {
        self.update(|w, cx| w.dispatch_action(Box::new(a), cx));
        self.run_until_parked();
    }
    pub fn activate_accessibility(&mut self) {
        self.update(|w, _| {
            w.access.enabled = true;
            w.refresh();
        });
        self.run_until_parked();
    }
    pub fn simulate_accessibility_action(&mut self, req: accesskit::ActionRequest) {
        self.update(|w, cx| w.accessibility_action(req, cx));
    }
}
pub struct HeadlessAppContext(TestAppContext);
impl HeadlessAppContext {
    pub fn new(assets: impl AssetSource) -> Self {
        Self(TestAppContext::create(Some(Arc::new(assets))))
    }
    pub fn open_window<T: Render>(
        &mut self,
        size: Size<Pixels>,
        create: impl FnOnce(&mut Window, &mut App) -> Entity<T>,
    ) -> Result<WindowHandle<T>> {
        let handle = self.transact(|app| {
            app.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        size,
                    ))),
                    ..Default::default()
                },
                create,
            )
        })?;
        self.run_until_parked();
        Ok(handle)
    }
    pub fn capture_screenshot(&mut self, handle: AnyWindowHandle) -> Result<image::RgbaImage> {
        self.run_until_parked();
        handle.update(self, |_, w, cx| {
            if w.renderer.is_none() {
                w.renderer = Some(render::Renderer::new(None, cx.text.clone())?);
            }
            let size = w
                .extent
                .map(|p| DevicePixels((p.0 * w.scale).round() as i32));
            w.renderer
                .as_mut()
                .ok_or_else(|| anyhow!("missing Metal device"))?
                .capture(&w.frame.scene, size, true)
        })?
    }
}

macro_rules! driver {
    ($context:ty,$member:tt) => {
        impl Deref for $context {
            type Target = TestAppContext;
            fn deref(&self) -> &Self::Target {
                &self.$member
            }
        }
        impl DerefMut for $context {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.$member
            }
        }
        impl AppContext for $context {
            fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
                self.$member.transact(f)
            }
            fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R {
                self.$member.inspect(f)
            }
        }
    };
}
driver!(VisualTestContext, cx);
driver!(HeadlessAppContext, 0);
