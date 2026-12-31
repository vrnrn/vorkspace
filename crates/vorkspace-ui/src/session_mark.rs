//! A session's provider, activity, outcome or attention mark in rows and tabs.
use crate::theme::*;
use std::f32::consts::TAU;
use vorkui::{AnyElement, Context, Hsla, Render, Role, Window, div, prelude::*, px, rgb};

pub struct ProgressDots;
vorkui::component!(ProgressDots);
impl RenderOnce for ProgressDots {
    fn render(self, window: &mut Window, cx: &mut vorkui::App) -> impl IntoElement {
        dots(None, Some(window.pulse(cx)))
    }
}
/// One wave across the grid.
const CYCLE_SECS: f32 = 1.2;
/// Slate, peach and pink, top row to bottom.
const ROWS: [u32; 3] = [0x6f84a3, 0xe8b583, 0xe47fa6];

/// The 12px grid uses a diagonal traveling wave for working sessions.
/// Without elapsed time the dots are solid and still.
fn dots(color: Option<u32>, elapsed_ms: Option<u64>) -> vorkui::Div {
    let phase = elapsed_ms.map(|ms| (ms % 1_200) as f32 / 1000. / CYCLE_SECS * TAU);
    div()
        .size(px(12.))
        .flex()
        .flex_col()
        .children((0..3).map(move |row| {
            div().flex().children((0..3).map(move |col| {
                let (alpha, scale) = match phase {
                    Some(phase) => {
                        let wave =
                            (0.5 - 0.5 * (phase - (col + row) as f32 * 0.9).cos()).powf(3.52);
                        let peak = 0.93 * (1. - 0.65 * (col as f32 - row as f32).abs() / 2.);
                        (0.07 + peak * wave, 0.89 + 0.11 * peak * wave)
                    }
                    None => (0.9, 1.),
                };
                let mut color: Hsla = rgb(color.unwrap_or(ROWS[row])).into();
                color.a = alpha;
                div()
                    .size(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(2.5 * scale)).rounded_full().bg(color))
            }))
        }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Done,
    Failed,
    Unconfirmed,
}

impl Completion {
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let side = self.side;
        let mark: AnyElement = match self.state {
            State::Idle => provider_icon(&self.provider, side).into_any_element(),
            State::Working => dots(self.color, Some(window.pulse(cx)))
                .id("session-working")
                .role(Role::Image)
                .aria_label("Working")
                .into_any_element(),
            State::Finished(result) => {
                let (id, glyph) = match result {
                    Completion::Done => ("session-done", "check-circle-2"),
                    Completion::Failed => ("session-failed", "circle-x"),
                    Completion::Unconfirmed => ("session-unconfirmed", "circle-alert"),
                };
                div()
                    .id(id)
                    .role(Role::Image)
                    .aria_label(result.label())
                    .child(icon(glyph, 14.).text_color(result.color()))
                    .into_any_element()
            }
            State::Attention => div()
                .id("session-attention")
                .role(Role::Image)
                .aria_label("Needs approval")
                .child(icon("alert-circle", 14.).text_color(rgb(0xfbbf24)))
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
