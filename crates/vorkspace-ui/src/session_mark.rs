//! A session's provider, activity, outcome or attention mark in rows and tabs.
use crate::theme::*;
use std::f32::consts::TAU;
use vorkui::{
    AnyElement, Bounds, Context, Hsla, Render, Role, Window, canvas, div, fill, point, prelude::*,
    px, rgb, size,
};

pub struct ProgressDots;
vorkui::component!(ProgressDots);
impl RenderOnce for ProgressDots {
    fn render(self, _: &mut Window, _: &mut vorkui::App) -> impl IntoElement {
        dots(None)
    }
}
/// One wave across the grid.
const CYCLE_SECS: f32 = 1.2;
/// Top row to bottom.
const ROWS: [u32; 3] = [DUSTY_BLUE, SAND, PINK];

/// The 12px grid uses a diagonal traveling wave for working sessions.
/// Without elapsed time the dots are solid and still.
fn dots(color: Option<u32>) -> vorkui::Div {
    div().size(px(12.)).child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                for (row, tint) in ROWS.into_iter().enumerate() {
                    let ink: Hsla = rgb(color.unwrap_or(tint)).into();
                    for col in 0..3 {
                        let cell = Bounds::new(
                            bounds.origin + point(px(4. * col as f32), px(4. * row as f32)),
                            size(px(4.), px(4.)),
                        );
                        let dot = move |alpha: f32, scale: f32| {
                            let radius = px(1.25 * scale);
                            let origin = cell.center() - point(radius, radius);
                            fill(
                                Bounds::new(origin, size(radius * 2., radius * 2.)),
                                ink.opacity(alpha),
                            )
                            .corner_radii(radius)
                        };
                        if cx.reduce_motion() {
                            window.paint_quad(dot(0.9, 1.));
                            continue;
                        }
                        let offset = (col + row) as f32 * 0.9;
                        let peak = 0.93 * (1. - 0.65 * (col as f32 - row as f32).abs() / 2.);
                        window.paint_pulsing_quad(cell, move |ms| {
                            let phase = (ms % 1_200) as f32 / 1000. / CYCLE_SECS * TAU;
                            let wave = (0.5 - 0.5 * (phase - offset).cos()).powf(3.52);
                            dot(0.07 + peak * wave, 0.89 + 0.11 * peak * wave)
                        });
                    }
                }
            },
        )
        .size_full(),
    )
}

/// Unread outcomes in display order, most urgent first. The workspace
/// retains the outcome even when the conversation is no longer loaded.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Completion {
    Failed,
    Unconfirmed,
    Done,
}

impl Completion {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Done => "check-circle-2",
            Self::Failed => "circle-x",
            Self::Unconfirmed => "circle-alert",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Unconfirmed => "Check result",
        }
    }

    pub fn color(self) -> Hsla {
        match self {
            Self::Done => success(),
            Self::Failed => danger(),
            Self::Unconfirmed => warning(),
        }
    }

    /// A saved result can be shown without loading a conversation or its live mark.
    pub fn mark(self) -> AnyElement {
        let id = match self {
            Self::Done => "session-done",
            Self::Failed => "session-failed",
            Self::Unconfirmed => "session-unconfirmed",
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Image)
            .aria_label(self.label())
            .child(icon(self.icon(), 14.).text_color(self.color()))
            .into_any_element()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Working,
    Finished(Completion),
    /// Waiting on an approval or a question.
    Attention,
}

/// A small cached view so animation leaves the conversation untouched.
pub struct SessionMark {
    side: f32,
    provider: String,
    /// The session's project colour, for its working grid.
    color: Option<u32>,
    state: State,
}
impl SessionMark {
    pub fn new(provider: String) -> Self {
        Self {
            side: 16.,
            provider,
            color: None,
            state: State::Idle,
        }
    }
    /// A title tab's mark. Tabs paint inside their own cached frame, so they
    /// can't share the sidebar's entity: a notify only repaints the cached
    /// views along the one path the entity was last drawn in.
    pub fn tab(provider: String) -> Self {
        Self {
            side: 14.,
            ..Self::new(provider)
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn state(&self) -> State {
        self.state
    }
    pub fn set_color(&mut self, color: u32, cx: &mut Context<Self>) {
        if self.color != Some(color) {
            self.color = Some(color);
            cx.notify();
        }
    }
    pub fn set(&mut self, provider: &str, state: State, cx: &mut Context<Self>) {
        if self.state == state && self.provider == provider {
            return;
        }
        self.provider = provider.to_owned();
        self.state = state;
        cx.notify();
    }
}
impl Render for SessionMark {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let side = self.side;
        let mark: AnyElement = match self.state {
            State::Idle => provider_icon(&self.provider, side).into_any_element(),
            State::Working => dots(self.color)
                .id("session-working")
                .role(Role::Image)
                .aria_label("Working")
                .into_any_element(),
            State::Finished(result) => result.mark(),
            State::Attention => div()
                .id("session-attention")
                .role(Role::Image)
                .aria_label("Needs approval")
                .child(icon("alert-circle", 14.).text_color(warning()))
                .into_any_element(),
        };
        div()
            .debug_selector(|| "session-provider-mark".into())
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .child(mark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_grid_keeps_its_geometry_and_stops_on_reduce_motion() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mark, mut visual) = cx.add_window_view(|_, _| SessionMark::new("codex".into()));
        mark.update(&mut visual, |mark, cx| {
            mark.set("codex", State::Working, cx)
        });
        visual.run_until_parked();
        let dots = |v: &mut vorkui::VisualTestContext| {
            v.update(|w, _| {
                w.painted_quads()
                    .into_iter()
                    .map(|q| (q.bounds.center(), q.background.as_solid().unwrap().a))
                    .collect::<Vec<_>>()
            })
        };
        let first = dots(&mut visual);
        assert_eq!(first.len(), 9);
        visual.advance_clock(std::time::Duration::from_millis(300));
        visual.run_until_parked();
        let next = dots(&mut visual);
        assert_eq!(first.len(), next.len());
        assert_ne!(first[0].1, next[0].1);
        for (a, b) in first.iter().zip(&next) {
            assert!((a.0.x.0 - b.0.x.0).abs() < 0.001);
            assert!((a.0.y.0 - b.0.y.0).abs() < 0.001);
        }
        vorkui::TestAppContext::update(&mut visual, |cx| cx.set_reduce_motion(true));
        visual.run_until_parked();
        assert!(!visual.update(|w, _| w.pulse_pending()));
        let still = dots(&mut visual);
        assert_eq!(still.len(), 9);
        assert!(still.iter().all(|(_, alpha)| *alpha == 0.9));
    }

    #[test]
    fn visible_spinners_rearm_the_shared_tick_and_completion_stops_it() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mark, mut visual) = cx.add_window_view(|_, _| SessionMark::new("codex".into()));
        let tick = std::time::Duration::from_millis(50);
        let mut render = |state: State| {
            mark.update(&mut visual, |mark, cx| mark.set("codex", state, cx));
            visual.run_until_parked();
            visual.advance_clock(tick);
            visual.run_until_parked();
            visual.update(|w, _| w.pulse_pending())
        };
        assert!(!render(State::Idle));
        assert!(render(State::Working));
        assert!(render(State::Working));
        for result in [
            Completion::Done,
            Completion::Failed,
            Completion::Unconfirmed,
        ] {
            assert!(!render(State::Finished(result)));
        }
    }
}
