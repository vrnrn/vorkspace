//! Composer dock motion: move the first submitted composer's painted surface
//! from its empty-session slot to the dock, without moving the transcript layout.
use crate::clock::Instant;
use std::{cell::RefCell, rc::Rc, time::Duration};
use vorkui::{
    AnyElement, App, Bounds, Element, IntoElement, LayoutId, Pixels, Point, Window, point, px,
};

const DURATION: Duration = Duration::from_millis(480);
const LAUNCH_WINDOW: Duration = Duration::from_millis(1500);

struct Launch {
    from: Bounds<Pixels>,
    captured: Instant,
    animation: Option<(Instant, Point<Pixels>)>,
}
#[derive(Clone, Default)]
pub struct ComposerMotion(Rc<RefCell<Option<Launch>>>);
impl ComposerMotion {
    pub fn capture(&self, from: Option<Bounds<Pixels>>) {
        *self.0.borrow_mut() = from.map(|from| Launch {
            from,
            captured: Instant::now(),
            animation: None,
        });
    }
    pub fn wrap(&self, child: impl IntoElement) -> impl IntoElement {
        Slide {
            motion: self.clone(),
            child: child.into_any_element(),
        }
    }
    fn offset(&self, to: Bounds<Pixels>, now: Instant) -> (Point<Pixels>, bool) {
        let mut state = self.0.borrow_mut();
        let Some(launch) = state.as_mut() else {
            return (Point::default(), false);
        };
        if launch.animation.is_none() && now.duration_since(launch.captured) > LAUNCH_WINDOW {
            *state = None;
            return (Point::default(), false);
        }
        let (started, delta) = *launch.animation.get_or_insert_with(|| {
            (
                now,
                point(
                    launch.from.center().x - to.center().x,
                    launch.from.top() - to.top(),
                ),
            )
        });
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= DURATION || (delta.x.abs() < px(1.) && delta.y.abs() < px(1.)) {
            *state = None;
            return (Point::default(), false);
        }
        let t = elapsed.as_secs_f32() / DURATION.as_secs_f32();
        let remaining = 1. - crate::reveal::ease_move(t);
        (delta * remaining, true)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn elapsed(&self, elapsed: Duration) {
        if let Some(launch) = self.0.borrow_mut().as_mut()
            && let Some((started, _)) = launch.animation.as_mut()
        {
            *started = Instant::now() - elapsed;
        }
    }
}

struct Slide {
    motion: ComposerMotion,
    child: AnyElement,
}
impl Element for Slide {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(&mut self, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let (offset, active) = self.motion.offset(bounds, Instant::now());
        if active {
            window.request_animation_frame();
        }
        // Prepaint moves paint bounds, hitboxes, the caret and IME together.
        self.child.prepaint_at(bounds.origin + offset, window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use vorkui::size;

    #[test]
    fn launch_matches_reacts_translation_and_easing_then_settles() {
        let motion = ComposerMotion::default();
        let from = Bounds::new(point(px(100.), px(300.)), size(px(600.), px(150.)));
        let to = Bounds::new(point(px(50.), px(700.)), size(px(700.), px(100.)));
        motion.capture(Some(from));
        let start = Instant::now();
        assert_eq!(motion.offset(to, start), (point(px(0.), px(-400.)), true));
        let (middle, active) = motion.offset(to, start + DURATION / 2);
        assert!(active && middle.y > px(-100.) && middle.y < px(0.));
        assert_eq!(
            motion.offset(to, start + DURATION),
            (Point::default(), false)
        );
    }
    #[test]
    fn history_and_stale_launches_dock_without_motion() {
        let motion = ComposerMotion::default();
        let from = Bounds::new(point(px(0.), px(300.)), size(px(600.), px(100.)));
        let to = Bounds::new(point(px(0.), px(700.)), from.size);
        assert!(!motion.offset(to, Instant::now()).1);
        motion.capture(Some(from));
        assert!(
            !motion
                .offset(
                    to,
                    Instant::now() + LAUNCH_WINDOW + Duration::from_millis(1)
                )
                .1
        );
        motion.capture(Some(to));
        assert!(!motion.offset(to, Instant::now()).1);
    }
}
