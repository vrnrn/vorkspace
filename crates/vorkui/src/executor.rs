//! UI futures run on the AppKit thread, background futures on the system's
//! worker pool. A parked future owns neither a thread nor a repeating timer.
use async_task::Runnable;
use futures::channel::oneshot;
use std::{
    ffi::c_void,
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};

pub use async_task::Task;

#[derive(Clone, Default)]
pub struct BackgroundExecutor {
    #[cfg(feature = "test-support")]
    test: Option<std::sync::Arc<simulated::Queue>>,
}
#[derive(Clone, Default)]
pub struct ForegroundExecutor(
    pub(crate) BackgroundExecutor,
    pub(crate) crate::timing::Clock,
);

type Job = Box<dyn FnOnce() + Send>;
unsafe extern "C" {
    fn vk_post(main: bool, data: *mut c_void, run: extern "C" fn(*mut c_void));
    fn vk_delay(
        nanos: u64,
        data: *mut c_void,
        run: extern "C" fn(*mut c_void),
        release: extern "C" fn(*mut c_void),
    ) -> *mut c_void;
    fn vk_cancel(token: *mut c_void);
}

extern "C" fn invoke(data: *mut c_void) {
    // vk_post transfers one owned job here and calls this trampoline exactly once.
    let job = unsafe { Box::from_raw(data.cast::<Job>()) };
    job();
}
pub(crate) fn on_queue(main: bool, f: impl FnOnce() + Send + 'static) {
    let job: Job = Box::new(f);
    unsafe {
        vk_post(main, Box::into_raw(Box::new(job)).cast(), invoke);
    }
}

struct Alarm(Option<oneshot::Sender<()>>);
extern "C" fn ring(data: *mut c_void) {
    // Delivery and destruction are serialized on the same dispatch queue.
    if let Some(tx) = unsafe { &mut *data.cast::<Alarm>() }.0.take() {
        let _ = tx.send(());
    }
}
extern "C" fn release_alarm(data: *mut c_void) {
    unsafe { drop(Box::from_raw(data.cast::<Alarm>())) }
}
struct AlarmHandle(usize);
impl Drop for AlarmHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { vk_cancel(self.0 as *mut c_void) }
        }
    }
}
pub struct Timer {
    rx: oneshot::Receiver<()>,
    _alarm: AlarmHandle,
    #[cfg(feature = "test-support")]
    _wake: Option<simulated::Wake>,
}
impl Future for Timer {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        Pin::new(&mut self.rx).poll(cx).map(|_| ())
    }
}

impl BackgroundExecutor {
    pub fn now(&self) -> Instant {
        #[cfg(feature = "test-support")]
        if let Some(q) = &self.test {
            return q.now();
        }
        Instant::now()
    }
    pub fn timer(&self, delay: Duration) -> Timer {
        let (tx, rx) = oneshot::channel();
        #[cfg(feature = "test-support")]
        if let Some(queue) = &self.test {
            return Timer {
                rx,
                _alarm: AlarmHandle(0),
                _wake: Some(queue.after(delay, tx)),
            };
        }
        let data = Box::into_raw(Box::new(Alarm(Some(tx))));
        let token = unsafe {
            vk_delay(
                delay.as_nanos().min(i64::MAX as u128) as u64,
                data.cast(),
                ring,
                release_alarm,
            )
        };
        Timer {
            rx,
            _alarm: AlarmHandle(token as usize),
            #[cfg(feature = "test-support")]
            _wake: None,
        }
    }
    fn enqueue(&self, runnable: Runnable, main: bool) {
        #[cfg(feature = "test-support")]
        if let Some(queue) = &self.test {
            queue.push(runnable);
            return;
        }
        on_queue(main, move || {
            runnable.run();
        });
    }
    pub fn spawn<F: Future + Send + 'static>(&self, future: F) -> Task<F::Output>
    where
        F::Output: Send + 'static,
    {
        let executor = self.clone();
        let (start, task) = async_task::spawn(future, move |job| executor.enqueue(job, false));
        start.schedule();
        task
    }
}
impl ForegroundExecutor {
    #[track_caller]
    pub fn spawn<F: Future + 'static>(&self, future: F) -> Task<F::Output>
    where
        F::Output: 'static,
    {
        let executor = self.0.clone();
        let location = std::panic::Location::caller();
        let clock = self.1.clone();
        let measured = async move {
            let mut pinned = std::pin::pin!(future);
            std::future::poll_fn(|cx| {
                clock.measure(crate::timing::Work::Task(location), || {
                    pinned.as_mut().poll(cx)
                })
            })
            .await
        };
        #[cfg(feature = "test-support")]
        if let Some(queue) = &executor.test {
            return queue.spawn_local(measured);
        }
        let (start, task) =
            async_task::spawn_local(measured, move |job| executor.enqueue(job, true));
        start.schedule();
        task
    }
}
#[cfg(feature = "test-support")]
mod simulated;
