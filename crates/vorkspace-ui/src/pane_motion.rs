//! Frame-driven pane motion. A critically damped spring gives a quick response
//! and a quiet finish, retaining velocity when an in-progress slide reverses.
use crate::clock::Instant;
use std::cell::Cell;

pub struct PaneSlide {
    from: f32,
    pub to: f32,
    velocity: f32,
    frequency: f32,
    pixels_per_unit: f32,
    limits: (f32, f32),
    start: Cell<Option<Instant>>,
    #[cfg(any(test, feature = "test-support"))]
    fixed_elapsed: Cell<Option<std::time::Duration>>,
}

impl PaneSlide {
    pub fn new(from: f32, to: f32, distance: f32) -> Self {
        let pace = (distance.abs() / 360.).sqrt().clamp(1., 1.35);
        let opening = to > from;
        Self {
            from,
            to,
            velocity: (to - from) * if opening { 12. } else { 13.5 } / pace,
            frequency: if opening { 34. } else { 40. } / pace,
            pixels_per_unit: if (to - from).abs() > f32::EPSILON {
                (distance / (to - from)).abs().max(1.)
            } else {
                1.
            },
            limits: (from.min(to), from.max(to)),
            start: Cell::new(None),
            #[cfg(any(test, feature = "test-support"))]
            fixed_elapsed: Cell::new(None),
        }
    }

    pub fn opening(&self) -> bool {
        self.to > self.from
    }

    pub fn retarget(&self, to: f32, now: Instant) -> Self {
        let (from, velocity, _) = self.sample(now);
        let distance = (to - from) * self.pixels_per_unit;
        let mut next = Self::new(from, to, distance);
        next.velocity = if distance.abs() < 0.2 { 0. } else { velocity };
        next.pixels_per_unit = self.pixels_per_unit;
        next.limits = (self.limits.0.min(to), self.limits.1.max(to));
        next
    }

    pub fn at(&self, now: Instant) -> (f32, bool) {
        let (value, _, done) = self.sample(now);
        (value, done)
    }

    fn sample(&self, now: Instant) -> (f32, f32, bool) {
        // Starting at first paint prevents construction/loading time from
        // skipping the opening frames. No timer competes with display refresh.
        let start = self.start.get().unwrap_or(now);
        self.start.set(Some(start));
        let t = now.saturating_duration_since(start).as_secs_f32();
        #[cfg(any(test, feature = "test-support"))]
        let t = self
            .fixed_elapsed
            .get()
            .map_or(t, |elapsed| elapsed.as_secs_f32());
        let displacement = self.from - self.to;
        let c = self.velocity + self.frequency * displacement;
        let decay = (-self.frequency * t).exp();
        let value = self.to + (displacement + c * t) * decay;
        let velocity = (self.velocity - self.frequency * c * t) * decay;
        let done = (value - self.to).abs() * self.pixels_per_unit < 0.2
            && velocity.abs() * self.pixels_per_unit < 5.;
        if done {
            return (self.to, 0., true);
        }
        if value < self.limits.0 {
            return (self.limits.0, velocity.max(0.), false);
        }
        if value > self.limits.1 {
            return (self.limits.1, velocity.min(0.), false);
        }
        (value, velocity, false)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn elapsed(&self, elapsed: std::time::Duration) {
        self.fixed_elapsed.set(None);
        self.start.set(Some(Instant::now() - elapsed));
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn freeze_elapsed(&self, elapsed: std::time::Duration) {
        self.fixed_elapsed.set(Some(elapsed));
    }
}

#[derive(Default)]
pub struct PaneReveal {
    start: Cell<Option<Instant>>,
}
impl PaneReveal {
    pub fn opacity(&self, now: Instant) -> (f32, bool) {
        let start = self.start.get().unwrap_or(now);
        self.start.set(Some(start));
        let t = (now.saturating_duration_since(start).as_secs_f32() / 0.14).clamp(0., 1.);
        (1. - (1. - t).powi(3), t >= 1.)
    }
}

/// A resize that hits its limit mid-drag knocks a few pixels past it and
/// springs back, while the pointer is still held.
pub struct ResizeSettle {
    from: f32,
    to: f32,
    velocity: f32,
    pixels_per_unit: f32,
    start: Cell<Option<Instant>>,
}

impl ResizeSettle {
    const FREQUENCY: f32 = 26.;
    const DAMPING: f32 = 0.5;

    fn damped() -> f32 {
        Self::FREQUENCY * (1. - Self::DAMPING * Self::DAMPING).sqrt()
    }

    /// Kicks from `limit` so the edge peaks `overshoot` units past it.
    pub fn hit(limit: f32, overshoot: f32, pixels_per_unit: f32) -> Self {
        // A kick from rest peaks at `velocity / damped * peak`.
        let decay = Self::DAMPING * Self::FREQUENCY;
        let peak_at = (Self::damped() / decay).atan() / Self::damped();
        let peak = (-decay * peak_at).exp() * (Self::damped() * peak_at).sin();
        Self {
            from: limit,
            to: limit,
            velocity: overshoot * Self::damped() / peak,
            pixels_per_unit: pixels_per_unit.max(f32::EPSILON),
            start: Cell::new(None),
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn at(&self, now: Instant) -> (f32, bool) {
        let start = self.start.get().unwrap_or(now);
        self.start.set(Some(start));
        let t = now.saturating_duration_since(start).as_secs_f32();
        let decay = Self::DAMPING * Self::FREQUENCY;
        let damped = Self::damped();
        let d = self.from - self.to;
        let s = (self.velocity + decay * d) / damped;
        let envelope = (-decay * t).exp();
        if t > 0. && envelope * (d.abs() + s.abs()) * self.pixels_per_unit < 0.25 {
            return (self.to, true);
        }
        let wave = d * (damped * t).cos() + s * (damped * t).sin();
        (self.to + envelope * wave, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn executor_clock_drives_first_paint_retargeting_and_completion() {
        let cx = &mut vorkui::TestAppContext::new();
        crate::clock::use_test_clock(cx);
        let slide = PaneSlide::new(0., 360., 360.);
        // Construction is not first paint, even if loading takes a long time.
        cx.executor().advance_clock(Duration::from_secs(60));
        assert_eq!(slide.at(Instant::now()), (0., false));
        for _ in 0..1000 {
            assert_eq!(slide.at(Instant::now()), (0., false));
        }
        cx.executor().advance_clock(Duration::from_millis(70));
        let (position, velocity, done) = slide.sample(Instant::now());
        assert!(position > 0. && position < 360. && !done);
        let reversed = slide.retarget(0., Instant::now());
        assert_eq!(reversed.sample(Instant::now()), (position, velocity, false));
        cx.executor().advance_clock(Duration::from_secs(1));
        assert_eq!(reversed.at(Instant::now()), (0., true));

        let reveal = PaneReveal::default();
        assert_eq!(reveal.opacity(Instant::now()), (0., false));
        cx.executor().advance_clock(Duration::from_millis(70));
        let (opacity, done) = reveal.opacity(Instant::now());
        assert!(opacity > 0. && opacity < 1. && !done);
        cx.executor().advance_clock(Duration::from_millis(70));
        assert_eq!(reveal.opacity(Instant::now()), (1., true));
    }

    #[test]
    fn starts_at_first_frame_and_settles_without_overshoot_at_any_refresh_rate() {
        for hz in [60, 90, 120, 144] {
            for distance in [220., 360., 640.] {
                for opening in [true, false] {
                    let (from, to) = if opening {
                        (0., distance)
                    } else {
                        (distance, 0.)
                    };
                    let slide = PaneSlide::new(from, to, distance);
                    let start = Instant::now() + Duration::from_secs(1);
                    assert_eq!(slide.at(start), (from, false));
                    let mut previous = from;
                    let mut finished = false;
                    for frame in 1..hz {
                        let (value, done) =
                            slide.at(start + Duration::from_secs_f32(frame as f32 / hz as f32));
                        assert!((0. ..=distance).contains(&value));
                        assert!(if opening {
                            value >= previous
                        } else {
                            value <= previous
                        });
                        previous = value;
                        if done {
                            assert_eq!(value, to);
                            finished = true;
                            break;
                        }
                    }
                    assert!(finished);
                }
            }
        }
    }

    #[test]
    fn reversal_keeps_position_and_velocity_then_settles() {
        let slide = PaneSlide::new(0., 360., 360.);
        let start = Instant::now();
        slide.at(start);
        let now = start + Duration::from_millis(70);
        let (position, velocity, _) = slide.sample(now);
        let reversed = slide.retarget(0., now);
        let (next, next_velocity, _) = reversed.sample(now);
        assert!((next - position).abs() < 0.001);
        assert!((next_velocity - velocity).abs() < 0.001);
        assert_eq!(reversed.at(now + Duration::from_secs(1)), (0., true));
        let reopened = reversed.retarget(360., now + Duration::from_millis(40));
        assert_eq!(
            reopened.at(now + Duration::from_secs(2)),
            (reopened.from, false)
        );
        assert_eq!(reopened.at(now + Duration::from_secs(3)), (360., true));
    }

    #[test]
    fn normalized_splits_have_the_same_pixel_motion_as_sidebars() {
        let pixels = PaneSlide::new(0., 480., 480.);
        let ratio = PaneSlide::new(0., 0.5, 480.);
        let start = Instant::now();
        for ms in [0, 16, 50, 100, 180, 300, 450] {
            let now = start + Duration::from_millis(ms);
            let (p, done) = pixels.at(now);
            let (r, ratio_done) = ratio.at(now);
            assert!((p - r * 960.).abs() < 0.001);
            assert_eq!(done, ratio_done);
        }
    }

    #[test]
    fn closing_before_first_paint_stays_closed_and_body_reveal_waits_for_paint() {
        let now = Instant::now();
        let slide = PaneSlide::new(0., 360., 360.);
        assert_eq!(slide.retarget(0., now).at(now), (0., true));
        let reveal = PaneReveal::default();
        let first = now + Duration::from_secs(1);
        assert_eq!(reveal.opacity(first), (0., false));
        assert_eq!(
            reveal.opacity(first + Duration::from_millis(140)),
            (1., true)
        );
    }

    #[test]
    fn hitting_a_limit_knocks_past_it_and_springs_back() {
        let bounce = ResizeSettle::hit(560., 6., 1.);
        let start = Instant::now();
        assert_eq!(bounce.at(start), (560., false));
        let mut peak = f32::MIN;
        for ms in (8..800).step_by(8) {
            let (value, done) = bounce.at(start + Duration::from_millis(ms));
            peak = peak.max(value);
            if done {
                assert_eq!(value, 560.);
                assert!((peak - 566.).abs() < 0.3);
                return;
            }
        }
        panic!("bounce never settled");
    }
}
