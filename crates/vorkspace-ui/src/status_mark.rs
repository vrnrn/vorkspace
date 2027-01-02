//! The sidebar's logo. The letters never move; the underscore shows how the
//! work is going. It stretches while something runs and takes a status colour
//! when there is something to know. The open sidebar has room for `vorkspace_`,
//! and the collapsed one closes it to `v_`. Proportions come from
//! docs/branding/Logos.
use crate::theme::*;
use std::f32::consts::TAU;
use vorkui::{
    Bounds, Context, Hsla, PathBuilder, Render, Role, Window, canvas, div, point, prelude::*, px,
    size, svg,
};

/// The V's height in artwork units and in points. `v_` is as wide as the icons
/// under it.
const V_HEIGHT: f32 = 174.564;
const MARK_HEIGHT: f32 = 14.;
const NAME_HEIGHT: f32 = 11.;
/// The full name's artwork: its size, where the V starts, and how far its
/// underscore has slid from the V.
const NAME: (f32, f32) = (1723.739, 278.564);
const NAME_TOP: f32 = 52.;
const NAME_SLIDE: f32 = 1444.479;
const V: [(f32, f32); 7] = [
    (0., 24.),
    (41.569, 0.),
    (100.785, 102.564),
    (160., 0.),
    (201.569, 24.),
    (114.641, 174.564),
    (86.928, 174.564),
];
/// The slash runs along the V's arm, so the bar's left end is slanted.
const BAR_TOP: (f32, f32) = (160.829, 126.564);
const BAR_FOOT: (f32, f32) = (133.116, 174.564);
const REST: f32 = 279.26;
/// How far the bar stretches. The full name has more room beside it.
const REACH: f32 = 340.;
const NAME_REACH: f32 = 450.;
const STRETCH_MS: f32 = 4_000.;
const SETTLE_MS: f32 = 240.;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Status {
    pub working: bool,
    /// The most urgent thing to know. `None` keeps the bar in text ink.
    pub color: Option<Hsla>,
}

/// The bar animates directly in the painted scene, including inside cached views.
pub struct StatusMark {
    label: &'static str,
    full: bool,
    status: Status,
    motion: Motion,
}

#[derive(Clone, Copy)]
struct Motion {
    since: u64,
    from: f32,
    reach: f32,
    working: bool,
}

impl Default for StatusMark {
    fn default() -> Self {
        Self {
            label: "Vorkspace",
            full: true,
            status: Status::default(),
            motion: Motion {
                since: 0,
                from: REST,
                reach: NAME_REACH,
                working: false,
            },
        }
    }
}

impl StatusMark {
    pub fn set(&mut self, status: Status, label: &'static str, full: bool, cx: &mut Context<Self>) {
        if (self.status, self.label, self.full) == (status, label, full) {
            return;
        }
        self.status = status;
        self.label = label;
        self.full = full;
        cx.notify();
    }
}
impl Motion {
    /// The bar's right edge, moving on from wherever the last frame left it.
    fn end(self, now: u64) -> f32 {
        let elapsed = now.saturating_sub(self.since) as f32;
        let settle = (elapsed / SETTLE_MS).min(1.);
        let start = if settle == 1. {
            REST
        } else {
            self.from + (REST - self.from) * settle * (2. - settle)
        };
        let stretch = if self.working {
            (self.reach - REST) * (0.5 - 0.5 * (elapsed % STRETCH_MS / STRETCH_MS * TAU).cos())
        } else {
            0.
        };
        (start + stretch).min(self.reach)
    }
}

impl Render for StatusMark {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = window.pulse_time(cx);
        let reach = if self.full { NAME_REACH } else { REACH };
        let working = self.status.working && !cx.reduce_motion();
        if self.motion.working != working || self.motion.reach != reach || cx.reduce_motion() {
            let from = if cx.reduce_motion() {
                if self.status.working { reach } else { REST }
            } else {
                self.motion.end(now).min(reach)
            };
            self.motion = Motion {
                since: now,
                from,
                reach,
                working,
            };
        }
        let motion = self.motion;
        let end = motion.end(now);
        let animate = !cx.reduce_motion() && (working || end > REST);
        let ink = content(0.9);
        let bar = self.status.color.unwrap_or(ink);
        let full = self.full;
        let (height, artwork, slide, top) = if full {
            (NAME_HEIGHT, NAME, NAME_SLIDE, NAME_TOP)
        } else {
            (MARK_HEIGHT, (REST, V_HEIGHT), 0., 0.)
        };
        let unit = height / V_HEIGHT;
        div()
            .id("status-mark")
            .debug_selector(|| "status-mark".into())
            .role(Role::Image)
            .aria_label(self.label)
            .relative()
            // Sized at rest. The bar stretches past its own box.
            .w(px(artwork.0 * unit))
            .h(px(artwork.1 * unit))
            .flex_shrink_0()
            .when(full, |d| {
                d.child(svg().path("wordmark").size_full().text_color(ink))
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let mut shape = |points: &[(f32, f32)], slide: f32, color: Hsla| {
                            let mut path = PathBuilder::fill();
                            for (i, (x, y)) in points.iter().enumerate() {
                                let p = bounds.origin
                                    + point(px((x + slide) * unit), px((y + top) * unit));
                                if i == 0 {
                                    path.move_to(p);
                                } else {
                                    path.line_to(p);
                                }
                            }
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, color);
                            }
                        };
                        if !full {
                            shape(&V, 0., ink);
                        }
                        let bar_shape =
                            |end| [BAR_TOP, (end, BAR_TOP.1), (end, BAR_FOOT.1), BAR_FOOT];
                        if !animate {
                            shape(&bar_shape(end), slide, bar);
                            return;
                        }
                        // Include the overhang beyond the resting wordmark's layout box.
                        let cell = Bounds::new(
                            bounds.origin,
                            size(px((slide + reach) * unit), bounds.size.height),
                        );
                        window.paint_pulsing_polygon(cell, bar, move |time| {
                            let end = motion.end(time);
                            let points = bar_shape(end).map(|(x, y)| {
                                bounds.origin + point(px((x + slide) * unit), px((y + top) * unit))
                            });
                            (points, working || end > REST)
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_leaves_and_returns_to_rest_without_a_jump() {
        let mark = Motion {
            since: 1_000,
            working: true,
            from: REST,
            reach: NAME_REACH,
        };
        let mut last = mark.end(1_000);
        assert_eq!(last, REST);
        for now in (1_050..=6_400).step_by(50) {
            let end = mark.end(now);
            assert!(
                (REST..=NAME_REACH).contains(&end) && (end - last).abs() < 9.,
                "{last} to {end}"
            );
            last = end;
        }
        assert!(last > REST + 15.);
        // Work ends mid-stretch.
        let settling = Motion {
            since: 6_400,
            working: false,
            from: last,
            ..mark
        };
        assert_eq!(settling.end(6_400), last);
        assert_eq!(settling.end(6_400 + SETTLE_MS as u64), REST);
    }

    #[test]
    fn only_running_work_keeps_the_pulse_awake() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mark, mut visual) = cx.add_window_view(|_, _| StatusMark::default());
        let mut render = |working: bool, ms: u64| {
            mark.update(&mut visual, |mark, cx| {
                let color = Some(warning());
                mark.set(Status { working, color }, "Vorkspace, needs you", true, cx)
            });
            visual.run_until_parked();
            for _ in 0..ms / 50 {
                visual.advance_clock(std::time::Duration::from_millis(50));
                visual.run_until_parked();
            }
            visual.update(|w, _| w.pulse_pending())
        };
        assert!(!render(false, 100));
        assert!(render(true, 1_000));
        assert!(!render(false, 500), "a still mark must not keep drawing");
    }
}
