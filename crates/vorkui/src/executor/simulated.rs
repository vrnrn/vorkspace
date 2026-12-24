//! Deterministic host for application tests. The queue runs futures on the
//! test thread and advances the same monotonic clock the product reads.
use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Condvar, Mutex, Weak},
};

type Ticket = (Instant, u64);
struct State {
    now: Instant,
    next: u64,
    ready: VecDeque<Runnable>,
    local: BTreeMap<u64, std::task::Waker>,
    timers: BTreeMap<Ticket, oneshot::Sender<()>>,
    closed: bool,
}
pub(super) struct Queue {
    state: Mutex<State>,
    ready: Condvar,
}
pub(super) struct Wake {
    queue: Weak<Queue>,
    id: Ticket,
}
impl Drop for Wake {
    fn drop(&mut self) {
        if let Some(q) = self.queue.upgrade() {
            let pending = q.state.lock().unwrap().timers.remove(&self.id);
            drop(pending);
        }
    }
}
// A parked, detached UI future can outlive the last test handle. Retain
// a way to collect it on this thread even if a database worker owns its wakeup.
struct Local {
    queue: Arc<Queue>,
    id: u64,
}
impl Drop for Local {
    fn drop(&mut self) {
        let removed = self.queue.state.lock().unwrap().local.remove(&self.id);
        drop(removed);
    }
}
impl Queue {
    pub(super) fn spawn_local<F: Future + 'static>(self: &Arc<Self>, f: F) -> Task<F::Output>
    where
        F::Output: 'static,
    {
        let mut st = self.state.lock().unwrap();
        let id = st.next;
        st.next += 1;
        let guard = Local {
            queue: self.clone(),
            id,
        };
        let q = self.clone();
        let (start, task) = async_task::spawn_local(
            async move {
                let _guard = guard;
                f.await
            },
            move |job| q.push(job),
        );
        st.local.insert(id, start.waker());
        drop(st);
        start.schedule();
        task
    }
    pub(super) fn push(&self, runnable: Runnable) {
        let mut st = self.state.lock().unwrap();
        if st.closed {
            drop(st);
            drop(runnable);
            return;
        }
        st.ready.push_back(runnable);
        self.ready.notify_one();
    }
    pub(super) fn now(&self) -> Instant {
        self.state.lock().unwrap().now
    }
    pub(super) fn after(self: &Arc<Self>, duration: Duration, tx: oneshot::Sender<()>) -> Wake {
        let mut st = self.state.lock().unwrap();
        let id = (st.now + duration, st.next);
        st.next += 1;
        if duration.is_zero() {
            drop(st);
            let _ = tx.send(());
        } else {
            st.timers.insert(id, tx);
        }
        Wake {
            queue: Arc::downgrade(self),
            id,
        }
    }
    fn close(&self) {
        let mut st = self.state.lock().unwrap();
        while !st.local.is_empty() {
            let wake = st.local.values().cloned().collect::<Vec<_>>();
            drop(st);
            for w in wake {
                w.wake();
            }
            st = self.state.lock().unwrap();
            // Another thread may already be about to enqueue one of these.
            while st.ready.is_empty() && !st.local.is_empty() {
                st = self.ready.wait(st).unwrap();
            }
            let runnables = std::mem::take(&mut st.ready);
            drop(st);
            drop(runnables);
            st = self.state.lock().unwrap();
        }
        st.closed = true;
        let tasks = std::mem::take(&mut st.ready);
        let timers = std::mem::take(&mut st.timers);
        drop(st);
        drop((tasks, timers));
    }
}
impl BackgroundExecutor {
    pub(crate) fn simulated() -> Self {
        Self {
            test: Some(Arc::new(Queue {
                state: Mutex::new(State {
                    now: Instant::now(),
                    next: 0,
                    ready: VecDeque::new(),
                    local: BTreeMap::new(),
                    timers: BTreeMap::new(),
                    closed: false,
                }),
                ready: Condvar::new(),
            })),
        }
    }
    fn queue(&self) -> &Queue {
        self.test.as_deref().expect("real clock cannot be advanced")
    }
    pub(crate) fn close(&self) {
        self.queue().close();
    }
    pub fn tick(&self) -> bool {
        let runnable = self.queue().state.lock().unwrap().ready.pop_front();
        if let Some(job) = runnable {
            job.run();
            true
        } else {
            false
        }
    }
    pub fn run_until_parked(&self) {
        let mut polls = 0usize;
        while self.tick() {
            polls += 1;
            assert!(polls < 1_000_000, "a task did not yield to the test clock");
        }
    }
    pub fn advance_clock(&self, delta: Duration) {
        self.run_until_parked();
        let end = self.now() + delta;
        loop {
            let mut st = self.queue().state.lock().unwrap();
            let Some((&(deadline, _), _)) = st.timers.first_key_value().filter(|(k, _)| k.0 <= end)
            else {
                st.now = end;
                return;
            };
            st.now = deadline;
            let (_, tx) = st.timers.pop_first().unwrap();
            drop(st);
            let _ = tx.send(());
            self.run_until_parked();
        }
    }
}
impl ForegroundExecutor {
    pub fn block_test<T>(&self, wait: impl Future<Output = T>) -> T {
        let mut fut = std::pin::pin!(wait);
        let q = self.0.queue();
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let mut context = Context::from_waker(std::task::Waker::noop());
            if let Poll::Ready(result) = fut.as_mut().poll(&mut context) {
                return result;
            }
            if self.0.tick() {
                continue;
            }
            assert!(Instant::now() < end, "test condition stalled");
            let state = q.state.lock().unwrap();
            if state.ready.is_empty() {
                if let Some((&(time, _), _)) = state.timers.first_key_value() {
                    let advance = time.saturating_duration_since(state.now);
                    drop(state);
                    self.0.advance_clock(advance);
                } else {
                    drop(
                        q.ready
                            .wait_timeout(state, Duration::from_millis(1))
                            .unwrap(),
                    );
                }
            }
        }
    }
}
