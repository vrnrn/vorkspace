//! Shared motion curves and disclosure animation.
use crate::clock::Instant;
use std::time::Duration;
use vorkui::{
    AnyElement, App, AvailableSpace, Bounds, Element, IntoElement, LayoutId, Pixels, Style, Window,
    size,
};

/// Measure the expanded child at the current width before interpolating height.
/// Estimates or heights from an earlier width cause a snap when motion finishes.
pub struct Disclosure {
    child: AnyElement,
    width: Pixels,
    progress: f32,
}
impl Disclosure {
    pub fn new(child: impl IntoElement, width: Pixels, progress: f32) -> Self {
        Self {
            child: child.into_any_element(),
            width,
            progress,
        }
    }
}
impl Element for Disclosure {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let natural = self.child.layout_as_root(
            size(
                AvailableSpace::Definite(self.width),
                AvailableSpace::MinContent,
            ),
            window,
            cx,
        );
        let mut style = Style::default();
        style.size.width = self.width.into();
        style.size.height = (natural.height * self.progress).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.prepaint_at(bounds.origin, window, cx);
    }
    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Shared motion curves; the general solver remains for distinct transitions.
pub fn ease_entrance(t: f32) -> f32 {
    bezier(t, 0.16, 1., 0.3, 1.)
}
pub fn ease_move(t: f32) -> f32 {
    bezier(t, 0.22, 1., 0.36, 1.)
}
pub fn ease_out(t: f32) -> f32 {
    bezier(t, 0., 0., 0.58, 1.)
}
pub fn bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    let f = |s: f32, a: f32, b: f32| {
        3. * (1. - s) * (1. - s) * s * a + 3. * (1. - s) * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..12 {
        let middle = (low + high) * 0.5;
        if f(middle, x1, x2) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    f((low + high) * 0.5, y1, y2)
}

#[derive(Clone)]
pub struct Motion {
    pub start: Instant,
    pub opening: bool,
    pub duration: Duration,
    pub group: Option<usize>,
    opacity_duration: Duration,
    rotation_duration: Duration,
    rotation_from: f32,
    from: (f32, f32),
}
impl Motion {
    pub fn new(opening: bool, now: Instant) -> Self {
        Self {
            start: now,
            opening,
            group: None,
            from: if opening { (0., 0.) } else { (1., 1.) },
            duration: Duration::from_millis(340),
            opacity_duration: Duration::from_millis(340),
            rotation_duration: Duration::from_millis(200),
            rotation_from: if opening { 0. } else { 1. },
        }
    }
    /// .zen-phase-body: the whole body reveals over 320ms, with an
    /// independent 220ms CSS `ease` fade.
    pub fn phase(group: usize, opening: bool, now: Instant) -> Self {
        Self {
            group: Some(group),
            duration: Duration::from_millis(320),
            opacity_duration: Duration::from_millis(220),
            ..Self::new(opening, now)
        }
    }
    pub fn value(&self, now: Instant) -> (f32, f32) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0., 1.);
        let value = ease_move(t);
        let fade = if self.group.is_some() {
            let t = (now.saturating_duration_since(self.start).as_secs_f32()
                / self.opacity_duration.as_secs_f32())
            .clamp(0., 1.);
            bezier(t, 0.25, 0.1, 0.25, 1.)
        } else {
            value
        };
        let target = if self.opening { 1. } else { 0. };
        (
            self.from.0 + (target - self.from.0) * value,
            self.from.1 + (target - self.from.1) * fade,
        )
    }
    pub fn rotation(&self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.rotation_duration.as_secs_f32())
        .clamp(0., 1.);
        let target = if self.opening { 1. } else { 0. };
        self.rotation_from + (target - self.rotation_from) * bezier(t, 0.4, 0., 0.2, 1.)
    }
    pub fn finished(&self, now: Instant) -> bool {
        let duration = self
            .duration
            .max(self.opacity_duration)
            .max(if self.group.is_some() {
                self.rotation_duration
            } else {
                Duration::ZERO
            });
        now.saturating_duration_since(self.start) >= duration
    }
    pub fn redirect(&self, opening: bool, now: Instant) -> Self {
        let from = self.value(now);
        let target = if opening { 1. } else { 0. };
        let height_seconds = if self.group.is_some() { 0.32 } else { 0.34 };
        let duration =
            Duration::from_secs_f32((height_seconds * (target - from.0).abs()).max(0.06));
        Self {
            start: now,
            opening,
            group: self.group,
            from,
            rotation_from: self.rotation(now),
            rotation_duration: Duration::from_secs_f32(
                (0.2 * (target - self.rotation(now)).abs()).max(0.06),
            ),
            duration,
            opacity_duration: if self.group.is_some() {
                Duration::from_secs_f32((0.22 * (target - from.1).abs()).max(0.06))
            } else {
                duration
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_curves_preserve_the_established_bezier_values() {
        for step in 0..=1000 {
            let t = step as f32 / 1000.;
            assert_eq!(ease_entrance(t), bezier(t, 0.16, 1., 0.3, 1.));
            assert_eq!(ease_move(t), bezier(t, 0.22, 1., 0.36, 1.));
            assert_eq!(ease_out(t), bezier(t, 0., 0., 0.58, 1.));
        }
    }
    #[test]
    fn phase_matches_react_height_fade_and_chevron_timings_in_both_directions() {
        let start = Instant::now();
        for opening in [true, false] {
            let motion = Motion::phase(7, opening, start);
            let mid = motion.value(start + Duration::from_millis(110));
            let height = bezier(110. / 320., 0.22, 1., 0.36, 1.);
            let fade = bezier(0.5, 0.25, 0.1, 0.25, 1.);
            assert_eq!(
                mid,
                if opening {
                    (height, fade)
                } else {
                    (1. - height, 1. - fade)
                }
            );
            let target = if opening { 1. } else { 0. };
            assert_eq!(motion.rotation(start + Duration::from_millis(200)), target);
            assert_eq!(motion.value(start + Duration::from_millis(220)).1, target);
            assert!(!motion.finished(start + Duration::from_millis(319)));
            assert!(motion.finished(start + Duration::from_millis(320)));
            assert_eq!(
                motion.value(start + Duration::from_millis(320)),
                (target, target)
            );
            let now = start + Duration::from_millis(70);
            let reversed = motion.redirect(!opening, now);
            assert_eq!(reversed.value(now), motion.value(now));
            assert_eq!(reversed.rotation(now), motion.rotation(now));
            assert_eq!(reversed.group, Some(7));
        }
    }
    #[test]
    fn reversing_a_disclosure_keeps_its_current_height_and_opacity() {
        let start = Instant::now();
        let opening = Motion::new(true, start);
        let now = start + Duration::from_millis(70);
        let before = opening.value(now);
        let closing = opening.redirect(false, now);
        assert_eq!(closing.value(now), before);
        assert_eq!(closing.value(now + closing.duration), (0., 0.));
        let later = now + Duration::from_millis(25);
        let reopened = closing.redirect(true, later);
        assert_eq!(reopened.value(later), closing.value(later));
        assert_eq!(reopened.value(later + reopened.duration), (1., 1.));
    }
}
