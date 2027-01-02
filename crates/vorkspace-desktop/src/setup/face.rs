//! Chief's face filling the window: the off-white ground, its two eyes, and
//! the moment it closes into the avatar above Chief's chat.
use crate::{avatar, popover::AnchorSlot};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use vorkspace_core::{bot::COLOR_CHIEF, project_appearance::auto_contrast_color};
use vorkspace_ui::{
    clock::Instant,
    reveal::{bezier, ease_entrance, ease_move},
};
use vorkui::{
    App, Bounds, Hsla, Pixels, Point, Size, Task, Window, canvas, fill, point, prelude::*, px, rgb,
};

/// The eyes stay shut for a moment, then open once.
const ASLEEP: Duration = Duration::from_millis(150);
const WAKING: Duration = Duration::from_millis(500);
const BLINK: Duration = Duration::from_millis(190);
pub(super) const BLINK_EVERY: Duration = Duration::from_millis(5400);
/// How long the eyes take to follow the pointer or change places.
const GLANCE: Duration = Duration::from_millis(280);
const MOVE: Duration = Duration::from_millis(320);
const CLOSING: Duration = Duration::from_millis(480);
/// The longest the face waits for a chat before it just goes.
pub(crate) const PATIENCE: Duration = Duration::from_millis(1500);
/// Closed lids, as a share of an open eye.
const LID: f32 = 0.06;
/// Each eye's distance from the middle, in radii.
const SPREAD: f32 = 2.;

pub(super) fn ground() -> Hsla {
    rgb(COLOR_CHIEF).into()
}
/// Near-black at an alpha, for everything drawn on the off-white.
pub(super) fn ink(alpha: f32) -> Hsla {
    let ink: Hsla = rgb(auto_contrast_color(COLOR_CHIEF)).into();
    ink.opacity(alpha)
}

/// The website's measure: one hundredth of the smaller side, letting a wide
/// window be a little taller than it is square.
pub(super) fn unit(window: Size<Pixels>) -> f32 {
    (window.width.as_f32() / 100.).min(window.height.as_f32() * 1.65 / 100.)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Eyes {
    pub center: Point<Pixels>,
    pub radius: f32,
}

fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}
fn mix_point(from: Point<Pixels>, to: Point<Pixels>, t: f32) -> Point<Pixels> {
    from + (to - from) * t
}
fn share(since: Instant, length: Duration) -> f32 {
    (since.elapsed().as_secs_f32() / length.as_secs_f32()).min(1.)
}

/// Where the eyes are, and what they are in the middle of doing.
#[derive(Default)]
struct State {
    window: Size<Pixels>,
    drawn: Option<Eyes>,
    target: Option<Eyes>,
    moving: Option<(Eyes, Instant)>,
    opening: Option<Instant>,
    blinking: Option<Instant>,
    look: Point<Pixels>,
    looking: Option<(Point<Pixels>, Point<Pixels>, Instant)>,
}

impl State {
    /// A change of layout moves the eyes there. A resized window just has them
    /// in their place.
    fn place(&mut self, target: Eyes, window: Size<Pixels>, still: bool) -> Eyes {
        if self.target != Some(target) {
            self.moving = self
                .drawn
                .filter(|_| self.window == window && !still)
                .map(|from| (from, Instant::now()));
            self.target = Some(target);
        }
        self.window = window;
        let mut eyes = target;
        if let Some((from, since)) = self.moving {
            let t = share(since, MOVE);
            if t < 1. && !still {
                let t = ease_move(t);
                eyes = Eyes {
                    center: mix_point(from.center, target.center, t),
                    radius: mix(from.radius, target.radius, t),
                };
            } else {
                self.moving = None;
            }
        }
        self.drawn = Some(eyes);
        eyes
    }

    fn open(&mut self, still: bool) -> f32 {
        if still {
            // Eyes nobody saw open are simply open, now and afterwards.
            self.opening = Some(Instant::now() - (ASLEEP + WAKING));
            self.blinking = None;
            return 1.;
        }
        let opening = *self.opening.get_or_insert_with(Instant::now);
        let awake = opening.elapsed();
        if awake < ASLEEP + WAKING {
            let t = awake.saturating_sub(ASLEEP).as_secs_f32() / WAKING.as_secs_f32();
            return mix(LID, 1., bezier(t, 0.3, 1.4, 0.5, 1.));
        }
        match self.blinking.map(|since| share(since, BLINK)) {
            Some(t) if t < 1. => mix(1., LID, 1. - (2. * t - 1.).abs()),
            _ => {
                self.blinking = None;
                1.
            }
        }
    }

    fn looking(&mut self, still: bool) -> Point<Pixels> {
        if let Some((from, to, since)) = self.looking {
            let t = share(since, GLANCE);
            self.look = mix_point(from, to, ease_entrance(t));
            if t >= 1. || still {
                self.look = to;
                self.looking = None;
            }
        }
        self.look
    }

    fn busy(&self) -> bool {
        self.moving.is_some()
            || self.blinking.is_some()
            || self.looking.is_some()
            || self
                .opening
                .is_some_and(|since| since.elapsed() < ASLEEP + WAKING)
    }
}

/// Whether the face may move: it is on screen, in front, and motion is allowed.
pub(super) fn lively(window: &Window, cx: &App) -> bool {
    window.is_visible() && window.is_window_active() && !cx.reduce_motion()
}

#[derive(Clone, Default)]
pub(super) struct Face {
    /// The room the page leaves for the eyes.
    pub(super) slot: AnchorSlot,
    state: Rc<RefCell<State>>,
}

impl Face {
    pub(super) fn eyes(&self) -> Option<Eyes> {
        self.state.borrow().drawn
    }
    pub(super) fn blink(&self) {
        self.state.borrow_mut().blinking = Some(Instant::now());
    }
    /// Look toward the pointer. Returns whether that is worth a frame.
    pub(super) fn glance(&self, pointer: Point<Pixels>) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(eyes) = state.drawn else {
            return false;
        };
        let away = pointer - eyes.center;
        let reach = eyes.radius * 2. * 0.17;
        let distance = away
            .x
            .as_f32()
            .hypot(away.y.as_f32())
            .max(state.window.width.as_f32() * 0.35)
            .max(1.);
        let to = away * (reach / distance);
        let now = state.looking.map_or(state.look, |(_, to, _)| to);
        if (to.x - now.x).as_f32().hypot((to.y - now.y).as_f32()) < 0.5 {
            return false;
        }
        state.looking = Some((state.look, to, Instant::now()));
        true
    }

    /// Paints behind the page, after the page has laid out the room for it.
    pub(super) fn paint(&self) -> impl IntoElement + use<> {
        let face = self.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.paint_quad(fill(bounds, ground()));
                let Some(room) = face.slot.get() else {
                    return;
                };
                let still = !lively(window, cx);
                let mut state = face.state.borrow_mut();
                let target = Eyes {
                    center: room.center(),
                    radius: room.size.height.as_f32() / 2.,
                };
                let eyes = state.place(target, bounds.size, still);
                let open = state.open(still);
                let look = state.looking(still);
                let busy = !still && state.busy();
                drop(state);
                draw(eyes, look, open, window);
                if busy {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .size_full()
    }
}

fn draw(eyes: Eyes, look: Point<Pixels>, open: f32, window: &mut Window) {
    // Whole device pixels, or a side of these large circles is shaved flat.
    let scale = window.scale_factor();
    let snap = |value: f32| (value * scale).round() / scale;
    let radius = snap(eyes.radius);
    let center = eyes.center + look;
    avatar::paint_eyes(
        window,
        point(px(snap(center.x.as_f32())), px(snap(center.y.as_f32()))),
        px(radius),
        px(radius * SPREAD),
        open,
        ink(1.),
    );
}

/// The face closing into the avatar pinned above Chief's chat. It ends as the
/// same hexagon with the same eyes, so nothing changes when it is taken away.
pub(crate) struct Arrival {
    from: Eyes,
    started: Cell<Option<Instant>>,
    /// Ends a wait that nothing else does. It goes with the arrival.
    _patience: Task<()>,
}

impl Arrival {
    pub(crate) fn new(from: Eyes, patience: Task<()>) -> Self {
        Self {
            from,
            started: Cell::new(None),
            _patience: patience,
        }
    }
    pub(crate) fn waiting(&self) -> bool {
        self.started.get().is_none()
    }
    /// Cover everything until the chat underneath is ready to be seen.
    pub(crate) fn ready(&self) {
        if self.started.get().is_none() {
            self.started.set(Some(Instant::now()));
        }
    }
    pub(crate) fn done(&self) -> bool {
        self.started
            .get()
            .is_some_and(|since| since.elapsed() >= CLOSING)
    }

    /// `side` is the avatar's, and `at` finds its center once it is laid out.
    pub(crate) fn paint<F: Fn() -> Option<Point<Pixels>> + 'static>(
        &self,
        side: f32,
        at: F,
    ) -> impl IntoElement + use<F> {
        let (from, started) = (self.from, self.started.get());
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                if started.is_some() {
                    window.request_animation_frame();
                }
                let (Some(since), Some(to)) = (started, at()) else {
                    window.paint_quad(fill(bounds, ground()));
                    draw(from, Point::default(), 1., window);
                    return;
                };
                let t = bezier(share(since, CLOSING), 0.5, 0., 0.2, 1.);
                // Large enough to reach past every corner, then shrinking evenly.
                let cover = covering(bounds, from.center);
                let size = (cover.ln() + (side.ln() - cover.ln()) * t).exp();
                // Everything keeps step with the size, so the eyes stay on the
                // face and the avatar it ends on stays under it.
                let left = (size - side) / (cover - side);
                let center = mix_point(to, from.center, left);
                avatar::paint_hexagon(window, center, px(size), ground());
                avatar::paint_eyes(
                    window,
                    center,
                    px(mix(side * avatar::EYE_RADIUS, from.radius, left)),
                    px(mix(side * avatar::EYE_OFFSET, from.radius * SPREAD, left)),
                    1.,
                    ink(1.),
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

/// The side of a hexagon around `center` with no corner of `bounds` outside it.
fn covering(bounds: Bounds<Pixels>, center: Point<Pixels>) -> f32 {
    let x = (center.x - bounds.left()).max(bounds.right() - center.x);
    let y = (center.y - bounds.top()).max(bounds.bottom() - center.y);
    let far = point(x, y);
    // A hexagon's flat sides are nearer than its points by this much.
    far.x.as_f32().hypot(far.y.as_f32()) / 0.866 / avatar::BODY_RADIUS
}
