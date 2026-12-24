//! One main-thread store. A native event, a future resuming, or a test action
//! is a transaction. Signals flush at its end before asking AppKit to paint.
use crate::state::{Listeners, State};
use crate::*;
use anyhow::{Result, anyhow};
use std::{
    any::TypeId,
    cell::RefCell,
    collections::{HashMap, HashSet},
    marker::PhantomData,
    rc::{Rc, Weak},
    sync::Arc,
};

pub struct Application {
    assets: Option<Arc<dyn AssetSource>>,
    reopen: RefCell<Option<Reopen>>,
}
type Reopen = Box<dyn FnMut(&mut App)>;
impl Application {
    pub fn new() -> Self {
        Self {
            assets: None,
            reopen: RefCell::new(None),
        }
    }
    pub fn with_assets(mut self, assets: impl AssetSource) -> Self {
        self.assets = Some(Arc::new(assets));
        self
    }
    pub fn on_reopen(&self, f: impl FnMut(&mut App) + 'static) {
        self.reopen.replace(Some(Box::new(f)));
    }
    pub fn run(self, launch: impl FnOnce(&mut App) + 'static) {
        let store = App::create(BackgroundExecutor::default(), self.assets, false);
        store.borrow_mut().reopen = self.reopen.into_inner();
        platform::run(store, Box::new(launch));
    }
}
impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) type Store = Rc<RefCell<App>>;
type ActionHandler = Rc<dyn Fn(&dyn Action, &mut App)>;
type WindowClosed = dyn FnMut(&mut App, WindowId);
type Interceptor = dyn FnMut(&KeyDownEvent, &mut Window, &mut App);

pub struct App {
    own: Weak<RefCell<Self>>,
    pub(crate) state: State,
    pub(crate) executor: ForegroundExecutor,
    pub(crate) text: Arc<MacText>,
    pub(crate) assets: Assets,
    pub(crate) windows: HashMap<WindowId, Window>,
    handles: Vec<AnyWindowHandle>,
    transaction_window: Option<AnyWindowHandle>,
    next_window: u64,
    pub(crate) active: Option<AnyWindowHandle>,
    closed: Listeners<WindowClosed>,
    pub(crate) reopen: Option<Reopen>,
    keys: Rc<RefCell<Keymap>>,
    actions: HashMap<TypeId, ActionHandler>,
    pub(crate) menu: Vec<Box<dyn Action>>,
    pub(crate) intercept: Listeners<Interceptor>,
    pub(crate) bubble: bool,
    pub(crate) drag: Option<Drag>,
    pub(crate) clipboard: Option<ClipboardItem>,
    #[cfg(feature = "test-support")]
    pub(crate) dialogs: Dialogs,
    reduce_motion: bool,
    testing: bool,
    quitting: bool,
}
impl App {
    pub(crate) fn create(
        executor: BackgroundExecutor,
        assets: Option<Arc<dyn AssetSource>>,
        testing: bool,
    ) -> Store {
        Rc::new_cyclic(move |weak| {
            RefCell::new(Self {
                own: weak.clone(),
                state: State::default(),
                executor: ForegroundExecutor(executor, Default::default()),
                text: Arc::new(MacText::new()),
                assets: Assets::new(assets),
                windows: HashMap::new(),
                handles: vec![],
                transaction_window: None,
                next_window: 1,
                active: None,
                closed: Listeners::default(),
                reopen: None,
                keys: Rc::default(),
                actions: HashMap::new(),
                menu: vec![],
                intercept: Listeners::default(),
                bubble: true,
                drag: None,
                clipboard: None,
                #[cfg(feature = "test-support")]
                dialogs: Default::default(),
                testing,
                reduce_motion: false,
                quitting: false,
            })
        })
    }
    pub fn is_test(&self) -> bool {
        self.testing
    }
    pub fn to_async(&self) -> AsyncApp {
        // Jobs started on our single surface keep its identity across awaits,
        // including during a transaction that has checked the window out.
        let window = self.transaction_window.or(match self.handles.as_slice() {
            [window] => Some(*window),
            _ => None,
        });
        AsyncApp {
            own: self.own.clone(),
            executor: self.executor.clone(),
            window,
        }
    }
    pub fn background_executor(&self) -> &BackgroundExecutor {
        &self.executor.0
    }
    pub fn foreground_executor(&self) -> &ForegroundExecutor {
        &self.executor
    }
    pub fn text_system(&self) -> &Arc<MacText> {
        &self.text
    }
    #[track_caller]
    pub fn spawn<R: 'static>(&self, f: impl AsyncFnOnce(&mut AsyncApp) -> R + 'static) -> Task<R> {
        let mut handle = self.to_async();
        self.executor.spawn(async move { f(&mut handle).await })
    }
    pub(crate) fn finish(&mut self) {
        self.process_changes();
        for window in self.windows.values_mut() {
            window.schedule_if_needed();
        }
    }
    pub(crate) fn invalidate(&mut self, id: EntityId) {
        for w in self.windows.values_mut() {
            w.invalidate(id);
        }
    }
    pub fn refresh_windows(&mut self) {
        for w in self.windows.values_mut() {
            w.refresh();
        }
    }
    pub fn windows(&self) -> Vec<AnyWindowHandle> {
        self.handles.clone()
    }
    pub fn active_window(&self) -> Option<AnyWindowHandle> {
        self.active
    }
    pub fn views_in_latest_frames(&self) -> Option<HashSet<EntityId>> {
        if self.handles.len() != self.windows.len() {
            return None;
        }
        Some(
            self.windows
                .values()
                .flat_map(|w| w.views.iter().copied())
                .collect(),
        )
    }
    pub fn open_window<T: Render>(
        &mut self,
        options: WindowOptions,
        create: impl FnOnce(&mut Window, &mut App) -> Entity<T>,
    ) -> Result<WindowHandle<T>> {
        let handle = AnyWindowHandle {
            id: WindowId(self.next_window),
            root: TypeId::of::<T>(),
        };
        self.next_window += 1;
        let mut window = Window::open(handle, options, self)?;
        self.handles.push(handle);
        let previous = self.transaction_window.replace(handle);
        let root = create(&mut window, self);
        self.transaction_window = previous;
        window.set_root(root.into());
        if window.is_window_active() {
            self.activate_handle(handle);
        }
        self.windows.insert(handle.id, window);
        Ok(WindowHandle(handle, PhantomData))
    }
    fn activate_handle(&mut self, target: AnyWindowHandle) {
        if let Some(previous) = self.active.replace(target)
            && previous != target
            && let Some(other) = self.windows.get_mut(&previous.id)
        {
            other.active = false;
            other.needs_paint = true;
        }
    }
    pub fn update_window<R>(
        &mut self,
        target: AnyWindowHandle,
        run: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R> {
        let mut window = self
            .windows
            .remove(&target.id)
            .ok_or_else(|| anyhow!("window is closed or in use"))?;
        let active = window.active;
        let visible = window.visible;
        let previous = self.transaction_window.replace(target);
        let result = run(window.root_view(), &mut window, self);
        if active != window.active {
            if window.active {
                self.activate_handle(target);
                window.refresh();
            } else if self.active == Some(target) {
                self.active = None;
            }
            if let Some(host) = &window.native {
                host.focus(window.active);
            }
            window
                .signals
                .active
                .snapshot()
                .for_each(|f| f(&mut window, self));
        }
        if visible != window.visible {
            window.enqueued = false;
            window.needs_paint |= window.visible;
            window
                .signals
                .visible
                .snapshot()
                .for_each(|f| f(&mut window, self));
        }
        self.transaction_window = previous;
        if window.removed {
            self.handles.retain(|h| h.id != target.id);
            if self.active == Some(target) {
                self.active = None;
            }
            drop(window);
            self.defer(move |app| app.closed.snapshot().for_each(|f| f(app, target.id)));
        } else {
            self.windows.insert(target.id, window);
        }
        Ok(result)
    }
    pub fn on_window_closed(&self, f: impl FnMut(&mut App, WindowId) + 'static) -> Subscription {
        self.closed.add(Box::new(f))
    }
    pub fn primary_display(&self) -> Option<Screen> {
        if self.testing {
            return Some(Screen(Bounds::new(
                Point::default(),
                size(px(1440.), px(900.)),
            )));
        }
        platform::screen()
    }
    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }
    pub fn set_reduce_motion(&mut self, value: bool) {
        if self.reduce_motion != value {
            self.reduce_motion = value;
            self.refresh_windows();
        }
    }
    pub fn stop_propagation(&mut self) {
        self.bubble = false;
    }
    pub fn propagate(&mut self) {
        self.bubble = true;
    }
    pub fn intercept_keystrokes(
        &self,
        f: impl FnMut(&KeyDownEvent, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.intercept.add(Box::new(f))
    }
    pub fn bind_keys(&mut self, keys: impl IntoIterator<Item = KeyBinding>) {
        self.keys.borrow_mut().0.extend(keys);
    }
    pub fn key_bindings(&self) -> Rc<RefCell<Keymap>> {
        self.keys.clone()
    }
    pub fn clear_key_bindings(&mut self) {
        self.keys.borrow_mut().0.clear();
    }
    pub fn on_action<A: Action>(&mut self, f: impl Fn(&A, &mut App) + 'static) {
        self.actions.insert(
            TypeId::of::<A>(),
            Rc::new(move |a, cx| f(a.downcast_ref().unwrap(), cx)),
        );
    }
    pub(crate) fn has_action(&self, a: &dyn Action) -> bool {
        self.actions.contains_key(&a.type_id())
    }
    pub fn dispatch_action(&mut self, a: &dyn Action) {
        if let Some(handler) = self.actions.get(&a.type_id()).cloned() {
            self.executor
                .1
                .clone()
                .measure(timing::Work::Action(a.name()), || handler(a, self))
        }
    }
    pub fn set_menus(&mut self, menus: Vec<Menu>) {
        if !self.testing {
            self.menu = platform::install_menu(menus, &self.keys.borrow());
        }
    }
    pub fn activate(&mut self, ignore_others: bool) {
        if !self.testing {
            platform::activate(ignore_others);
        }
    }
    pub fn hide(&mut self) {
        if !self.testing {
            platform::hide();
        }
    }
    pub fn hide_other_apps(&mut self) {
        if !self.testing {
            platform::hide_others();
        }
    }
    pub fn unhide_other_apps(&mut self) {
        if !self.testing {
            platform::show_others();
        }
    }
    pub fn open_url(&self, url: &str) {
        if !self.testing {
            platform::open_url(url);
        }
    }
    pub fn reveal_path(&self, path: &std::path::Path) {
        if !self.testing {
            platform::reveal(path);
        }
    }
    pub fn quit(&mut self) {
        if std::mem::replace(&mut self.quitting, true) {
            return;
        }
        let mut work = vec![];
        self.state.quit.snapshot().for_each(|f| work.push(f(self)));
        let testing = self.testing;
        let limit = self
            .background_executor()
            .timer(std::time::Duration::from_secs(3));
        self.foreground_executor()
            .spawn(async move {
                let _ = futures::future::select(futures::future::join_all(work), limit).await;
                if !testing {
                    platform::exit();
                }
            })
            .detach();
    }
}

#[derive(Clone)]
pub struct AsyncApp {
    own: Weak<RefCell<App>>,
    executor: ForegroundExecutor,
    pub(crate) window: Option<AnyWindowHandle>,
}
impl AsyncApp {
    pub fn background_executor(&self) -> &BackgroundExecutor {
        &self.executor.0
    }
    pub fn foreground_executor(&self) -> &ForegroundExecutor {
        &self.executor
    }
    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.transact(f)
    }
}
impl AppContext for AsyncApp {
    fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let store = self.own.upgrade().expect("application stopped");
        let mut cx = store.borrow_mut();
        let result = f(&mut cx);
        cx.finish();
        result
    }
    fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        let store = self.own.upgrade().expect("application stopped");
        f(&store.borrow())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct WindowId(pub(crate) u64);
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct AnyWindowHandle {
    pub(crate) id: WindowId,
    root: TypeId,
}
impl AnyWindowHandle {
    pub fn window_id(self) -> WindowId {
        self.id
    }
    pub fn downcast<T: 'static>(self) -> Option<WindowHandle<T>> {
        (self.root == TypeId::of::<T>()).then_some(WindowHandle(self, PhantomData))
    }
    pub fn update<R>(
        self,
        cx: &mut impl AppContext,
        run: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R> {
        cx.transact(|app| app.update_window(self, run))
    }
}
pub struct WindowHandle<T>(AnyWindowHandle, PhantomData<fn() -> T>);
impl<T> Copy for WindowHandle<T> {}
impl<T> Clone for WindowHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> From<WindowHandle<T>> for AnyWindowHandle {
    fn from(w: WindowHandle<T>) -> Self {
        w.0
    }
}
impl<T> std::fmt::Debug for WindowHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl<T: 'static> WindowHandle<T> {
    #[cfg(feature = "test-support")]
    pub fn is_active(self, cx: &App) -> Option<bool> {
        cx.windows
            .contains_key(&self.0.id)
            .then(|| cx.active_window() == Some(self.0))
    }
    pub fn update<R>(
        self,
        cx: &mut impl AppContext,
        run: impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R,
    ) -> Result<R> {
        self.0.update(cx, |root, w, cx| {
            root.downcast::<T>()
                .map(|value| value.update(cx, |data, cx| run(data, w, cx)))
                .map_err(|_| anyhow!("unexpected window root"))
        })?
    }
    #[cfg(feature = "test-support")]
    pub fn root(self, cx: &impl AppContext) -> Result<Entity<T>> {
        cx.inspect(|app| {
            app.windows
                .get(&self.0.id)
                .and_then(|w| w.root::<T>())
                .ok_or_else(|| anyhow!("no window"))
        })
    }
    #[cfg(feature = "test-support")]
    pub fn read_with<R>(self, cx: &impl AppContext, run: impl FnOnce(&T, &App) -> R) -> Result<R> {
        self.root(cx).map(|root| root.read_with(cx, run))
    }
}
