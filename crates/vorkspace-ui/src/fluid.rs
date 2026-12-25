//! Vorkspace's shared surfaces, typography and motion.
use crate::theme::{black, content};
use vorkui::{App, Background, Global};

pub(crate) const LONGEST_STEP: f64 = 1. / 30.;
pub(crate) const GLIDE: f64 = 38.;

pub(crate) struct Spring {
    pub position: f64,
    pub target: f64,
    velocity: f64,
    rate: f64,
}
impl Spring {
    pub fn new(rate: f64, position: f64) -> Self {
        Self {
            position,
            target: position,
            velocity: 0.,
            rate,
        }
    }
    pub fn landed(&self) -> bool {
        (self.position - self.target).abs() < 0.01 && self.velocity.abs() < 0.1
    }
    // Closed-form critically damped motion. Reversing mid-flight preserves velocity.
    pub fn step(&mut self, dt: f64) -> bool {
        let offset = self.position - self.target;
        let decay = (-self.rate * dt).exp();
        let change = (self.velocity + self.rate * offset) * dt;
        self.position = self.target + (offset + change) * decay;
        self.velocity = (self.velocity - self.rate * change) * decay;
        if self.landed() {
            self.position = self.target;
            self.velocity = 0.;
            true
        } else {
            false
        }
    }
}

/// A hover wash: a flat tint of content ink.
pub fn hover(weight: f32) -> Background {
    content(weight).into()
}

/// A hover wash in a color of its own (danger red, the accent, ink on a
/// colored fill). Flat, like `hover`.
pub fn wash(tint: vorkui::Hsla) -> Background {
    tint.into()
}

/// The screen behind a dialog: a flat dim at `weight`.
pub fn scrim(weight: f32) -> Background {
    black(weight).into()
}

/// A keyboard shortcut on a tinted pill. Obel Mono has no macOS key symbols
/// (⌘ ⇧ ⌥ ⌫ …), whose fallback prints at a fraction of the size, so a chip
/// carrying one uses the system font, which draws them at text size.
pub fn kbd(keys: impl Into<vorkui::SharedString>) -> vorkui::Div {
    use vorkui::{ParentElement, Styled, px};
    let keys = keys.into();
    let font = if keys.is_ascii() {
        MONO
    } else {
        crate::fonts::UI
    };
    vorkui::div()
        .flex_none()
        .min_w(px(20.))
        .flex()
        .justify_center()
        .px(px(5.))
        .rounded_full()
        .bg(content(0.07))
        .text_color(content(0.55))
        .font_family(font)
        .text_size(px(11.))
        .line_height(px(16.))
        .child(keys)
}

/// The working label's brightness at x, with the band centred in line coordinates.
pub fn shimmer_sweep(x: f32, center: f32) -> f32 {
    let distance = ((x - center) / 0.32).abs();
    if distance >= 1. {
        return 0.;
    }
    0.5 + 0.5 * (distance * std::f32::consts::PI).cos()
}

/// Keyboard hints for a picker or field: each key as a `kbd` chip beside
/// what it does, in one quiet row.
pub fn key_hints(hints: &[(&'static str, &'static str)]) -> vorkui::Div {
    use vorkui::{ParentElement, Styled, px};
    vorkui::div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .text_size(px(11.))
        .text_color(content(0.4))
        .children(hints.iter().map(|&(keys, what)| {
            vorkui::div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(kbd(keys))
                .child(what)
        }))
}

/// A short status label, as `Badge`: a square cell carries the
/// tone so the label itself stays at full contrast.
pub fn badge(label: impl Into<vorkui::SharedString>, tone: vorkui::Hsla) -> vorkui::Div {
    use vorkui::{ParentElement, Styled, px};
    vorkui::div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .px(px(7.))
        .rounded(px(4.))
        .bg(content(0.07))
        .text_color(content(0.9))
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(vorkui::FontWeight::MEDIUM)
        .child(vorkui::div().flex_none().size(px(6.)).bg(tone))
        .child(label.into())
}

/// Whether a table cell reads as a number (`42`, `-3.5`, `1,204`, `85%`,
/// `$12`), so it can be set in Obel Mono with tabular digits, as
/// tables set their numeric columns.
pub fn is_numeric(text: &str) -> bool {
    let text = text.trim();
    let text = text
        .strip_suffix('%')
        .unwrap_or(text)
        .trim_start_matches(['+', '-', '\u{2212}', '$', '\u{20ac}', '\u{a3}']);
    !text.is_empty()
        && text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '_'))
}

/// An upright slider thumb. Position it absolutely,
/// centred on the value and on the track.
pub fn thumb(color: vorkui::Hsla) -> vorkui::Div {
    use vorkui::{Styled, px};
    vorkui::div()
        .absolute()
        .w(px(THUMB_WIDTH))
        .h(px(THUMB_HEIGHT))
        .rounded(px(3.))
        .bg(color)
}

pub(crate) const THUMB_WIDTH: f32 = 8.;
pub(crate) const THUMB_HEIGHT: f32 = 16.;

/// A switch's knob: white, as a knob reads on the solid accent and on the
/// flat off track; black only on an accent pale enough to lose it.
pub fn knob(on: bool) -> vorkui::Hsla {
    if on && crate::theme::accent_color().l > 0.8 {
        black(1.)
    } else {
        vorkui::white()
    }
}

/// A switch track's corners: a rounded square, as Switch, so the
/// square knob sits in a shape of its own kind rather than inside a pill.
pub const SWITCH_RADIUS: f32 = 5.;

/// A switch's off track: a flat tint.
pub fn switch_off() -> vorkui::Hsla {
    content(0.16)
}

/// Text and icons on a solid ink fill (a primary button, the submit): the
/// pane's paper, opaque, so it inverts with the theme.
pub fn on_ink() -> vorkui::Hsla {
    let mut paper = crate::theme::pane_fill();
    paper.a = 1.;
    paper
}

/// A tooltip's fill, as tips: solid ink, the theme inverted.
/// Opaque, so the text a tip covers never shows through it: 92% of the way
/// from the pane's paper to the ink.
pub fn tip_fill() -> vorkui::Hsla {
    let ink = content(1.);
    let mut paper = crate::theme::pane_fill();
    paper.a = 1.;
    vorkui::Hsla {
        h: ink.h,
        s: ink.s,
        l: paper.l + (ink.l - paper.l) * 0.92,
        a: 1.,
    }
}

/// Text on a tip: the pane's own color, so it reads as paper on ink in every
/// theme. `alpha` dims secondary lines.
pub fn tip_text(alpha: f32) -> vorkui::Hsla {
    let mut paper = crate::theme::pane_fill();
    paper.a = 1.;
    vorkui::Hsla { a: alpha, ..paper }
}

/// A tip's corners: a pill for one line, a soft card when it wraps.
pub const TIP_RADIUS: f32 = 14.;

/// A short tooltip: paper text on a solid ink pill.
pub fn tip() -> vorkui::Div {
    use vorkui::{Styled, px};
    vorkui::div()
        .px(px(9.))
        .py(px(4.))
        .rounded(px(TIP_RADIUS))
        .bg(tip_fill())
        .text_color(tip_text(1.))
        .text_size(px(11.))
        .line_height(px(16.))
}

/// A horizontal rule, for Markdown's `---`.
pub fn rule() -> vorkui::Div {
    use vorkui::{Styled, px};
    vorkui::div().w_full().h(px(1.)).bg(content(0.15))
}

/// Code, keyboard hints and numeric readouts. Prose and controls stay on the
/// system font; the source viewer keeps the fixed font.
pub(crate) const MONO: &str = crate::fonts::MONO;

struct Loaded;
impl Global for Loaded {}

/// Loads Obel Mono once per app. Safe to call from every window's root.
pub fn init(cx: &mut App) {
    if cx.has_global::<Loaded>() {
        return;
    }
    use vorkui::{FontStyle::*, FontWeight};
    for (weight, style, bytes) in [
        (
            FontWeight::NORMAL,
            Normal,
            &include_bytes!("../fonts/obel-mono/ObelMono-Regular.otf")[..],
        ),
        (
            FontWeight::MEDIUM,
            Normal,
            include_bytes!("../fonts/obel-mono/ObelMono-Medium.otf"),
        ),
        (
            FontWeight::SEMIBOLD,
            Normal,
            include_bytes!("../fonts/obel-mono/ObelMono-SemiBold.otf"),
        ),
        (
            FontWeight::BOLD,
            Normal,
            include_bytes!("../fonts/obel-mono/ObelMono-Bold.otf"),
        ),
        (
            FontWeight::NORMAL,
            Italic,
            include_bytes!("../fonts/obel-mono/ObelMono-Italic.otf"),
        ),
        (
            FontWeight::BOLD,
            Italic,
            include_bytes!("../fonts/obel-mono/ObelMono-BoldItalic.otf"),
        ),
    ] {
        cx.text_system().register(
            vorkui::Font {
                weight,
                style,
                ..vorkui::font(MONO)
            },
            bytes,
        );
    }
    cx.set_global(Loaded);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hovers_are_flat_tints() {
        for weight in [0.05_f32, 0.08, 0.1] {
            assert_eq!(hover(weight).as_solid(), Some(content(weight)));
        }
    }

    #[test]
    fn numbers_are_recognised_and_words_are_not() {
        for number in ["42", "-3.5", "1,204", "85%", "$12", "+7", ".5", "\u{2212}2"] {
            assert!(is_numeric(number), "{number}");
        }
        for word in ["", "Mon", "v1.2", "1.2.3a", "%", "-", "12 ms", "N/A"] {
            assert!(!is_numeric(word), "{word}");
        }
    }

    #[test]
    fn spring_lands_on_its_target() {
        let mut spring = Spring::new(GLIDE, 0.);
        spring.target = 100.;
        let mut landed = false;
        for _ in 0..120 {
            landed = spring.step(1. / 60.);
            if landed {
                break;
            }
        }
        assert!(landed);
        assert_eq!(spring.position, 100.);
    }
}
