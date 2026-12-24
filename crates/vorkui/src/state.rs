//! Values live in the UI thread's store. Handles keep only a lease. Finishing
//! the last lease queues disposal, so dropping a view during a callback cannot
//! reenter another callback with a mutable borrow still outstanding.
use crate::{App, AsyncApp, Task, Window};
use anyhow::{Result, anyhow};
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fmt::{self, Debug},
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct EntityId(u64);
impl EntityId {
    pub fn as_u64(self) -> u64 {
        self.0
    }
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
type Retired = Mutex<Vec<EntityId>>;
struct Lease {
    id: EntityId,
    owner: Weak<Retired>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.lock().unwrap().push(self.id)
        }
    }
}

pub struct Entity<T>(Arc<Lease>, PhantomData<fn() -> T>);
pub struct WeakEntity<T>(Weak<Lease>, EntityId, PhantomData<fn() -> T>);
impl<T> Clone for Entity<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}
impl<T> Clone for WeakEntity<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1, PhantomData)
    }
}
impl<T> Debug for Entity<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.entity_id().fmt(f)
    }
}
impl<T> Debug for WeakEntity<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.1.fmt(f)
    }
}
impl<T> PartialEq for Entity<T> {
    fn eq(&self, b: &Self) -> bool {
        self.0.id == b.0.id
    }
}
impl<T> Eq for Entity<T> {}
impl<T> Hash for Entity<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.id.hash(h)
    }
}
impl<T> PartialEq for WeakEntity<T> {
    fn eq(&self, b: &Self) -> bool {
        self.1 == b.1
    }
}
impl<T> Eq for WeakEntity<T> {}
impl<T> Hash for WeakEntity<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.1.hash(h)
    }
}
impl<T> Entity<T> {
    pub fn entity_id(&self) -> EntityId {
        self.0.id
    }
    pub fn downgrade(&self) -> WeakEntity<T> {
        WeakEntity(Arc::downgrade(&self.0), self.entity_id(), PhantomData)
    }
}
impl<T> WeakEntity<T> {
    pub fn upgrade(&self) -> Option<Entity<T>> {
        Some(Entity(self.0.upgrade()?, PhantomData))
    }
}

pub trait Global: 'static {}
pub trait EventEmitter<E: 'static> {}
pub trait AppContext {
    fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R;
    fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R;
    fn new_entity<T: 'static>(&mut self, create: impl FnOnce(&mut Context<T>) -> T) -> Entity<T> {
        self.transact(|app| {
            let id = EntityId::next();
            let value = Entity(
                Arc::new(Lease {
                    id,
                    owner: Arc::downgrade(&app.state.retired),
                }),
                PhantomData,
            );
            let data = create(&mut Context {
                app,
                handle: value.clone(),
            });
            app.state.values.insert(id, Box::new(data));
            value
        })
    }
}
pub struct Context<'a, T> {
    pub(crate) app: &'a mut App,
    handle: Entity<T>,
}
impl<T> Deref for Context<'_, T> {
    type Target = App;
    fn deref(&self) -> &App {
        self.app
    }
}
impl<T> DerefMut for Context<'_, T> {
    fn deref_mut(&mut self) -> &mut App {
        self.app
    }
}
impl<T> AppContext for Context<'_, T> {
    fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        f(self.app)
    }
    fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        f(self.app)
    }
}
impl AppContext for App {
    fn transact<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        f(self)
    }
    fn inspect<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        f(self)
    }
}

impl<T: 'static> Entity<T> {
    pub fn read<'a>(&self, app: &'a App) -> &'a T {
        let id = self.entity_id();
        app.track_read(id);
        self.peek(app)
    }
    /// For a view with a narrower, explicit subscription to this entity.
    pub fn peek<'a>(&self, app: &'a App) -> &'a T {
        let id = self.entity_id();
        app.state
            .values
            .get(&id)
            .and_then(|v| v.downcast_ref())
            .unwrap_or_else(|| {
                panic!(
                    "read of borrowed or disposed {} {id:?}",
                    std::any::type_name::<T>()
                )
            })
    }
    pub fn read_with<R>(&self, cx: &impl AppContext, f: impl FnOnce(&T, &App) -> R) -> R {
        cx.inspect(|app| f(self.read(app), app))
    }
    fn edit<R>(&self, app: &mut App, f: impl FnOnce(&mut T, &mut Context<T>) -> R) -> Result<R> {
        let id = self.entity_id();
        let Some(mut data) = app.state.values.remove(&id) else {
            return Err(anyhow!(
                "nested edit or disposed {} {id:?}",
                std::any::type_name::<T>()
            ));
        };
        let result = f(
            data.downcast_mut::<T>().expect("entity type"),
            &mut Context {
                app,
                handle: self.clone(),
            },
        );
        app.state.values.insert(id, data);
        Ok(result)
    }
    #[track_caller]
    pub fn update<R>(
        &self,
        cx: &mut impl AppContext,
        f: impl FnOnce(&mut T, &mut Context<T>) -> R,
    ) -> R {
        cx.transact(|app| self.edit(app, f).unwrap())
    }
}
impl<T: 'static> WeakEntity<T> {
    pub fn update<R>(
        &self,
        cx: &mut impl AppContext,
        f: impl FnOnce(&mut T, &mut Context<T>) -> R,
    ) -> Result<R> {
        let value = self.upgrade().ok_or_else(|| anyhow!("closed view"))?;
        cx.transact(|app| value.edit(app, f))
    }
    pub fn read_with<R>(&self, cx: &impl AppContext, f: impl FnOnce(&T, &App) -> R) -> Result<R> {
        let value = self.upgrade().ok_or_else(|| anyhow!("closed view"))?;
        Ok(value.read_with(cx, f))
    }
}

#[must_use = "store the subscription or detach it to listen for the source's lifetime"]
pub struct Subscription(Option<Box<dyn FnOnce()>>);
impl Subscription {
    pub fn detach(mut self) {
        self.0.take();
    }
    pub(crate) fn new(cancel: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(cancel)))
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            cancel()
        }
    }
}

// Copy a list of handles, never the user closures. A callback can remove the
// next subscription or register another one safely during dispatch.
type Entry<F> = Rc<RefCell<Option<Box<F>>>>;
pub(crate) struct Listeners<F: ?Sized> {
    next: Cell<u64>,
    slots: Rc<RefCell<BTreeMap<u64, Entry<F>>>>,
}
impl<F: ?Sized> Default for Listeners<F> {
    fn default() -> Self {
        Self {
            next: Cell::new(0),
            slots: Default::default(),
        }
    }
}
impl<F: ?Sized + 'static> Listeners<F> {
    pub fn add(&self, handler: Box<F>) -> Subscription {
        let id = self.next.get();
        self.next.set(id + 1);
        let slot = Rc::new(RefCell::new(Some(handler)));
        self.slots.borrow_mut().insert(id, slot);
        let slots = Rc::downgrade(&self.slots);
        Subscription::new(move || {
            if let Some(slots) = slots.upgrade() {
                let removed = slots.borrow_mut().remove(&id);
                if let Some(entry) = removed
                    && let Ok(mut f) = entry.try_borrow_mut()
                {
                    f.take();
                }
            }
        })
    }
    pub fn snapshot(&self) -> ListenerSnapshot<F> {
        ListenerSnapshot(self.slots.borrow().values().cloned().collect())
    }
}
pub(crate) struct ListenerSnapshot<F: ?Sized>(Vec<Entry<F>>);
impl<F: ?Sized> ListenerSnapshot<F> {
    pub fn for_each(self, mut run: impl FnMut(&mut F)) {
        for slot in self.0 {
            if let Some(f) = slot.borrow_mut().as_deref_mut() {
                run(f);
            }
        }
    }
}

type Event = dyn FnMut(&dyn Any, &mut App);
type QuitHandler = dyn FnMut(&mut App) -> std::pin::Pin<Box<dyn Future<Output = ()>>>;
type Released = dyn FnMut(&mut dyn Any, &mut App);
type Deferred = Box<dyn FnOnce(&mut App)>;
#[derive(Debug, Hash, PartialEq, Eq, Clone, Copy)]
enum Topic {
    Changed(EntityId),
    Event(EntityId, TypeId),
    Global(TypeId),
}
#[derive(Default)]
pub(crate) struct State {
    values: HashMap<EntityId, Box<dyn Any>>,
    retired: Arc<Retired>,
    globals: HashMap<TypeId, Box<dyn Any>>,
    observers: HashMap<Topic, Listeners<Event>>,
    release: HashMap<EntityId, Listeners<Released>>,
    signals: VecDeque<Deferred>,
    pending: HashSet<EntityId>,
    pub(crate) quit: Listeners<QuitHandler>,
    pub(crate) rendering: RefCell<Option<HashSet<EntityId>>>,
}

impl App {
    pub(crate) fn track_read(&self, id: EntityId) {
        if let Some(set) = self.state.rendering.borrow_mut().as_mut() {
            set.insert(id);
        }
    }
    pub fn defer(&mut self, f: impl FnOnce(&mut App) + 'static) {
        self.state.signals.push_back(Box::new(f));
    }
    fn deliver(&mut self, key: Topic, data: &dyn Any) {
        if let Some(callbacks) = self.state.observers.get(&key).map(Listeners::snapshot) {
            callbacks.for_each(|callback| callback(data, self));
        }
    }
    pub fn notify(&mut self, id: EntityId) {
        if self.state.pending.insert(id) {
            self.defer(move |app| {
                app.state.pending.remove(&id);
                app.invalidate(id);
                app.deliver(Topic::Changed(id), &());
            });
        }
    }
    pub(crate) fn process_changes(&mut self) {
        loop {
            while let Some(f) = self.state.signals.pop_front() {
                f(self);
            }
            let dead = {
                let mut items = self.state.retired.lock().unwrap();
                if items.is_empty() {
                    break;
                }
                std::mem::take(&mut *items)
            };
            for id in dead {
                if let Some(mut data) = self.state.values.remove(&id)
                    && let Some(on_release) = self.state.release.remove(&id)
                {
                    on_release.snapshot().for_each(|f| f(data.as_mut(), self));
                }
                self.state.observers.remove(&Topic::Changed(id));
                self.state
                    .observers
                    .retain(|key, _| !matches!(key,Topic::Event(source,_) if *source==id));
            }
        }
    }
    pub fn observe<T: 'static>(
        &mut self,
        source: &Entity<T>,
        mut f: impl FnMut(Entity<T>, &mut App) + 'static,
    ) -> Subscription {
        let key = Topic::Changed(source.entity_id());
        let weak = source.downgrade();
        self.state
            .observers
            .entry(key)
            .or_default()
            .add(Box::new(move |_, app| {
                if let Some(value) = weak.upgrade() {
                    f(value, app)
                }
            }))
    }
    pub fn subscribe<T: EventEmitter<E> + 'static, E: 'static>(
        &mut self,
        source: &Entity<T>,
        mut f: impl FnMut(Entity<T>, &E, &mut App) + 'static,
    ) -> Subscription {
        let key = Topic::Event(source.entity_id(), TypeId::of::<E>());
        let weak = source.downgrade();
        self.state
            .observers
            .entry(key)
            .or_default()
            .add(Box::new(move |ev, app| {
                if let Some(value) = weak.upgrade() {
                    f(value, ev.downcast_ref().unwrap(), app)
                }
            }))
    }
    pub fn global<T: Global>(&self) -> &T {
        self.try_global()
            .unwrap_or_else(|| panic!("missing {}", std::any::type_name::<T>()))
    }
    pub fn try_global<T: Global>(&self) -> Option<&T> {
        self.state.globals.get(&TypeId::of::<T>())?.downcast_ref()
    }
    pub fn has_global<T: Global>(&self) -> bool {
        self.try_global::<T>().is_some()
    }
    fn global_changed<T: Global>(&mut self) {
        let key = Topic::Global(TypeId::of::<T>());
        if self.state.observers.contains_key(&key) {
            self.defer(move |app| app.deliver(key, &()));
        }
    }
    pub fn global_mut<T: Global>(&mut self) -> &mut T {
        self.global_changed::<T>();
        self.state
            .globals
            .get_mut(&TypeId::of::<T>())
            .expect("missing global")
            .downcast_mut()
            .unwrap()
    }
    pub fn default_global<T: Global + Default>(&mut self) -> &mut T {
        self.global_changed::<T>();
        self.state
            .globals
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::<T>::default())
            .downcast_mut()
            .unwrap()
    }
    pub fn set_global<T: Global>(&mut self, t: T) {
        self.state.globals.insert(TypeId::of::<T>(), Box::new(t));
        self.global_changed::<T>();
    }
    pub fn remove_global<T: Global>(&mut self) -> T {
        *self
            .state
            .globals
            .remove(&TypeId::of::<T>())
            .expect("missing global")
            .downcast::<T>()
            .unwrap()
    }
    pub fn update_global<T: Global, R>(&mut self, f: impl FnOnce(&mut T, &mut App) -> R) -> R {
        let mut data = self.remove_global::<T>();
        let result = f(&mut data, self);
        self.set_global(data);
        result
    }
    pub fn on_app_quit<F: Future<Output = ()> + 'static>(
        &mut self,
        mut f: impl FnMut(&mut App) -> F + 'static,
    ) -> Subscription {
        self.state.quit.add(Box::new(move |app| Box::pin(f(app))))
    }
}

impl<T: 'static> Context<'_, T> {
    pub fn entity(&self) -> Entity<T> {
        self.handle.clone()
    }
    pub fn weak_entity(&self) -> WeakEntity<T> {
        self.handle.downgrade()
    }
    pub fn entity_id(&self) -> EntityId {
        self.handle.entity_id()
    }
    pub fn notify(&mut self) {
        self.app.notify(self.entity_id())
    }
    pub fn emit<E: 'static>(&mut self, event: E)
    where
        T: EventEmitter<E>,
    {
        let key = Topic::Event(self.entity_id(), TypeId::of::<E>());
        if let Some(callbacks) = self.app.state.observers.get(&key).map(Listeners::snapshot) {
            self.app
                .defer(move |app| callbacks.for_each(|callback| callback(&event, app)));
        }
    }
    pub fn observe<U: 'static>(
        &mut self,
        source: &Entity<U>,
        mut f: impl FnMut(&mut T, Entity<U>, &mut Context<T>) + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        self.app.observe(source, move |source, app| {
            let _ = owner.update(app, |this, cx| f(this, source, cx));
        })
    }
    pub fn observe_global<G: Global>(
        &mut self,
        mut f: impl FnMut(&mut T, &mut Context<T>) + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        self.app
            .state
            .observers
            .entry(Topic::Global(TypeId::of::<G>()))
            .or_default()
            .add(Box::new(move |_, app| {
                let _ = owner.update(app, |this, cx| f(this, cx));
            }))
    }
    pub fn subscribe<U: EventEmitter<E> + 'static, E: 'static>(
        &mut self,
        source: &Entity<U>,
        mut f: impl FnMut(&mut T, Entity<U>, &E, &mut Context<T>) + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        self.app.subscribe(source, move |source, event, app| {
            let _ = owner.update(app, |this, cx| f(this, source, event, cx));
        })
    }
    pub fn subscribe_in<U: EventEmitter<E> + 'static, E: 'static>(
        &mut self,
        source: &Entity<U>,
        w: &Window,
        mut f: impl FnMut(&mut T, Entity<U>, &E, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        let window = w.window_handle();
        self.app.subscribe(source, move |src, event, app| {
            let _ = window.update(app, |_, w, app| {
                owner.update(app, |this, cx| f(this, src, event, w, cx))
            });
        })
    }
    pub fn on_release(&mut self, mut f: impl FnMut(&mut T, &mut App) + 'static) -> Subscription {
        let id = self.entity_id();
        self.app
            .state
            .release
            .entry(id)
            .or_default()
            .add(Box::new(move |data, app| {
                f(data.downcast_mut().unwrap(), app)
            }))
    }
    pub fn on_app_quit<F: Future<Output = ()> + 'static>(
        &mut self,
        mut f: impl FnMut(&mut T, &mut Context<T>) -> F + 'static,
    ) -> Subscription {
        let owner = self.weak_entity();
        self.app.on_app_quit(move |app| {
            let work = owner.update(app, |this, cx| f(this, cx));
            async move {
                if let Ok(done) = work {
                    done.await;
                }
            }
        })
    }
    pub fn listener<
        E: ?Sized + 'static,
        F: Fn(&mut T, &E, &mut Window, &mut Context<T>) + 'static,
    >(
        &self,
        f: F,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static + use<T, E, F> {
        let owner = self.weak_entity();
        move |event, w, app| {
            let _ = owner.update(app, |this, cx| f(this, event, w, cx));
        }
    }
    #[track_caller]
    pub fn spawn<R: 'static>(
        &self,
        f: impl AsyncFnOnce(WeakEntity<T>, &mut AsyncApp) -> R + 'static,
    ) -> Task<R> {
        let owner = self.weak_entity();
        let mut handle = self.app.to_async();
        self.app
            .foreground_executor()
            .spawn(async move { f(owner, &mut handle).await })
    }
    #[track_caller]
    pub fn spawn_in<R: 'static>(
        &self,
        w: &Window,
        f: impl AsyncFnOnce(WeakEntity<T>, &mut AsyncApp) -> R + 'static,
    ) -> Task<R> {
        let owner = self.weak_entity();
        let mut handle = self.app.to_async();
        handle.window = Some(w.window_handle());
        self.app
            .foreground_executor()
            .spawn(async move { f(owner, &mut handle).await })
    }
}
impl<T: 'static> WeakEntity<T> {
    pub fn update_in<R>(
        &self,
        cx: &mut AsyncApp,
        f: impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R,
    ) -> Result<R> {
        let w = cx.window.ok_or_else(|| anyhow!("missing window"))?;
        w.update(cx, |_, window, app| {
            self.update(app, |this, cx| f(this, window, cx))
        })?
    }
}
