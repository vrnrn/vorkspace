//! Timing hooks for work performed synchronously on the application's thread.
//! The observer sees static labels, with no access to event or view data.
use std::{
    cell::RefCell,
    panic::Location,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub enum Work {
    Task(&'static Location<'static>),
    Input(&'static str),
    Action(&'static str),
    View(&'static str),
    Frame,
    Layout,
    Prepaint,
    Paint,
    Present,
}

pub enum Event {
    Start(Work, Instant),
    End(Instant),
    Presented,
}

type Observer = Box<dyn FnMut(Event)>;

#[derive(Default)]
struct Counters {
    observer: Option<Observer>,
    depth: usize,
    stalled: Duration,
}

#[derive(Clone, Default)]
pub(crate) struct Clock(Rc<RefCell<Counters>>);

impl Clock {
    pub fn measure<T>(&self, work: Work, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        {
            let mut state = self.0.borrow_mut();
            state.depth += 1;
            if let Some(observer) = state.observer.as_mut() {
                observer(Event::Start(work, start));
            }
        }
        let result = f();
        let end = Instant::now();
        let mut state = self.0.borrow_mut();
        if let Some(observer) = state.observer.as_mut() {
            observer(Event::End(end));
        }
        state.depth -= 1;
        // Count a slow foreground poll once, even if several views rendered
        // inside it. The pressure sampler can read this without a heartbeat.
        if state.depth == 0 && end - start > Duration::from_millis(100) {
            state.stalled += end - start;
        }
        result
    }

    pub fn emit(&self, event: Event) {
        if let Some(observer) = self.0.borrow_mut().observer.as_mut() {
            observer(event);
        }
    }

    pub fn stop(&self) {
        self.0.borrow_mut().observer.take();
    }
}

impl crate::ForegroundExecutor {
    pub fn take_stall_time(&self) -> Duration {
        std::mem::take(&mut self.1.0.borrow_mut().stalled)
    }
}

impl crate::App {
    pub fn observe_foreground(&self, observer: impl FnMut(Event) + 'static) {
        self.executor.1.0.borrow_mut().observer = Some(Box::new(observer));
    }
}
