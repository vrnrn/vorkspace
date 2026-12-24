//! Animation time. Production reads the monotonic system clock. UI tests bind
//! VorkUI's executor clock: reads are stable and `advance_clock` moves both timers
//! and animations together. No transition is skipped or aged at first paint.
#[cfg(any(test, feature = "test-support"))]
pub use fake::Instant;
#[cfg(not(any(test, feature = "test-support")))]
pub use std::time::Instant;

#[cfg(any(test, feature = "test-support"))]
pub trait TestClockContext {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor;
}
#[cfg(any(test, feature = "test-support"))]
impl TestClockContext for vorkui::App {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor {
        self.background_executor().clone()
    }
}
#[cfg(any(test, feature = "test-support"))]
impl<T> TestClockContext for vorkui::Context<'_, T> {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor {
        self.background_executor().clone()
    }
}
#[cfg(any(test, feature = "test-support"))]
impl TestClockContext for vorkui::TestAppContext {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor {
        self.executor()
    }
}
#[cfg(any(test, feature = "test-support"))]
impl TestClockContext for vorkui::HeadlessAppContext {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor {
        self.background_executor().clone()
    }
}
#[cfg(any(test, feature = "test-support"))]
impl TestClockContext for vorkui::VisualTestContext {
    fn animation_executor(&self) -> vorkui::BackgroundExecutor {
        self.executor()
    }
}
#[cfg(any(test, feature = "test-support"))]
pub fn use_test_clock(cx: &impl TestClockContext) {
    fake::EXECUTOR.with(|executor| *executor.borrow_mut() = Some(cx.animation_executor()));
}

/// Paint the initial state, then finish a finite pane transition and its body
/// reveal on separate frames. Geometry assertions call this after their action;
/// installing a clock alone never settles an animation.
#[cfg(any(test, feature = "test-support"))]
pub fn settle_animations(
    window: impl Into<vorkui::AnyWindowHandle>,
    cx: &mut vorkui::TestAppContext,
) {
    use_test_clock(cx);
    let window = window.into();
    for elapsed in [
        std::time::Duration::ZERO,
        std::time::Duration::from_secs(1),
        std::time::Duration::from_secs(1),
    ] {
        cx.executor().advance_clock(elapsed);
        cx.update_window(window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

/// The same paint/advance lifecycle for the opt-in offscreen capture tests.
#[cfg(any(test, feature = "test-support"))]
pub fn settle_headless_animations(
    window: impl Into<vorkui::AnyWindowHandle>,
    cx: &mut vorkui::HeadlessAppContext,
) {
    use_test_clock(cx);
    let window = window.into();
    for elapsed in [
        std::time::Duration::ZERO,
        std::time::Duration::from_secs(1),
        std::time::Duration::from_secs(1),
    ] {
        cx.advance_clock(elapsed);
        cx.update_window(window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[cfg(any(test, feature = "test-support"))]
mod fake {
    use std::{
        cell::RefCell,
        ops::{Add, AddAssign, Sub, SubAssign},
        time::Duration,
    };

    thread_local! {
        pub(super) static EXECUTOR: RefCell<Option<vorkui::BackgroundExecutor>> = const { RefCell::new(None) };
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(std::time::Instant);

    impl Instant {
        pub fn now() -> Self {
            Self(EXECUTOR.with(|executor| {
                executor
                    .borrow()
                    .as_ref()
                    .map_or_else(std::time::Instant::now, vorkui::BackgroundExecutor::now)
            }))
        }
        pub fn elapsed(&self) -> Duration {
            Self::now().duration_since(*self)
        }
        pub fn checked_sub(self, duration: Duration) -> Option<Self> {
            self.0.checked_sub(duration).map(Self)
        }
        pub fn duration_since(&self, earlier: Self) -> Duration {
            self.0.duration_since(earlier.0)
        }
        pub fn saturating_duration_since(&self, earlier: Self) -> Duration {
            self.0.saturating_duration_since(earlier.0)
        }
    }
    impl Add<Duration> for Instant {
        type Output = Self;
        fn add(self, rhs: Duration) -> Self {
            Self(self.0 + rhs)
        }
    }
    impl Sub<Duration> for Instant {
        type Output = Self;
        fn sub(self, rhs: Duration) -> Self {
            Self(self.0 - rhs)
        }
    }
    impl Sub for Instant {
        type Output = Duration;
        fn sub(self, rhs: Self) -> Duration {
            self.0.duration_since(rhs.0)
        }
    }
    impl AddAssign<Duration> for Instant {
        fn add_assign(&mut self, rhs: Duration) {
            self.0 += rhs;
        }
    }
    impl SubAssign<Duration> for Instant {
        fn sub_assign(&mut self, rhs: Duration) {
            self.0 -= rhs;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reads_are_stable_and_only_executor_advancement_changes_time() {
        let cx = &mut vorkui::TestAppContext::new();
        use_test_clock(cx);
        let start = Instant::now();
        for _ in 0..1000 {
            assert_eq!(Instant::now(), start);
            assert_eq!(start.elapsed(), Duration::ZERO);
        }
        cx.executor().advance_clock(Duration::from_millis(37));
        for _ in 0..1000 {
            assert_eq!(Instant::now(), start + Duration::from_millis(37));
            assert_eq!(start.elapsed(), Duration::from_millis(37));
        }
    }
}
