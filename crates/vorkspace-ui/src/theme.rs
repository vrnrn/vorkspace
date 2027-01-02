use crate::radius;
use vorkui::{CursorStyle, Div, Hsla, Role, Svg, div, img, prelude::*, px, rgb, svg};
// Shared appearance tokens. Interaction fills use translucent content ink
// rather than opaque replacement greys.
pub const TEXT: u32 = 0xebebeb;
pub const ACCENT: u32 = 0x4da3f5;
/// The brand's soft colours. See docs/branding/Guide.html.
pub const DUSTY_BLUE: u32 = 0x6f84a3;
pub const SAND: u32 = 0xe8b583;
pub const PINK: u32 = 0xe37fa6;
pub const SAGE: u32 = 0x82c298;
pub const COLUMN: f32 = 832.;
pub const TITLE_BAR_HEIGHT: f32 = 40.;
// AppKit points, independent of VorkUI UI zoom and display DPI. Keep the
// renderer's safe inset and the native constraints on the same geometry.
pub const TRAFFIC_LIGHTS: vorkui::TrafficLights = vorkui::TrafficLights {
    bar_height: TITLE_BAR_HEIGHT,
    diameter: 14.,
    margin: 12.,
    spacing: 6.,
};
const TRAFFIC_LIGHT_SAFE_INSET: f32 =
    2. * TRAFFIC_LIGHTS.margin + 3. * TRAFFIC_LIGHTS.diameter + 2. * TRAFFIC_LIGHTS.spacing;
pub const NO_TRAFFIC_LIGHTS: f32 = 10.;

pub fn traffic_light_inset(ui_scale: f32, fullscreen: bool) -> f32 {
    if !fullscreen {
        TRAFFIC_LIGHT_SAFE_INSET / ui_scale
    } else {
        NO_TRAFFIC_LIGHTS
    }
}
pub const TITLE_TAB_TEXT_SIZE: f32 = 13.;
pub const TITLE_TAB_MAX_WIDTH: f32 = 224.;
pub const PANE_HEADER_HEIGHT: f32 = 36.;
/// Shared height for title and file tab plates.
pub const TAB_PLATE_HEIGHT: f32 = 27.;

/// Attachment previews keep a fixed crop, independent of image dimensions.
pub fn attachment_thumbnail(source: impl Into<vorkui::ImageSource>) -> vorkui::AnyElement {
    div()
        .size(px(36.))
        .min_w(px(36.))
        .min_h(px(36.))
        .max_w(px(36.))
        .max_h(px(36.))
        .flex_shrink_0()
        .rounded(px(radius::CONTAINER))
        .overflow_hidden()
        .child(
            img(source)
                .size(px(36.))
                .aspect_square()
                .flex_shrink_0()
                .rounded(px(radius::CONTAINER))
                .object_fit(vorkui::ObjectFit::Cover),
        )
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
struct SurfaceFills {
    shell: Hsla,
    pane: Hsla,
}

const SURFACE_LIGHTNESS: f32 = 0.09;
const SHELL_OPACITY: f32 = 0.85;
const GLASS_PANE_OPACITY: f32 = 0.28;

thread_local! {
    static SURFACES: std::cell::Cell<Option<SurfaceFills>> = const { std::cell::Cell::new(None) };
}

fn surface(alpha: f32) -> Hsla {
    vorkui::hsla(0., 0., SURFACE_LIGHTNESS, alpha)
}

pub fn configure(p: &crate::preferences::Preferences) -> bool {
    let fills = SurfaceFills {
        shell: surface(p.sidebar_opacity.clamp(15, 100) as f32 / 100.),
        pane: surface(if p.body_glass { GLASS_PANE_OPACITY } else { 1. }),
    };
    SURFACES.with(|current| current.replace(Some(fills)) != Some(fills))
}

pub fn accent_color() -> Hsla {
    rgb(ACCENT).into()
}

pub fn content(alpha: f32) -> Hsla {
    let color: Hsla = rgb(TEXT).into();
    color.opacity(alpha)
}

/// Semantic state ink and translucent washes.
#[derive(Clone, Copy, Debug)]
pub enum StatusColor {
    Danger,
    Warning,
    Success,
}

pub fn status(role: StatusColor, alpha: f32) -> Hsla {
    let value = match role {
        StatusColor::Danger => PINK,
        StatusColor::Warning => SAND,
        StatusColor::Success => SAGE,
    };
    let color: Hsla = rgb(value).into();
    color.opacity(alpha)
}

/// Running work keeps to text ink. Blue belongs to things you can click.
pub fn working() -> Hsla {
    content(0.9)
}
pub fn danger() -> Hsla {
    status(StatusColor::Danger, 1.)
}
pub fn warning() -> Hsla {
    status(StatusColor::Warning, 1.)
}
pub fn success() -> Hsla {
    status(StatusColor::Success, 1.)
}

pub fn floating_fill() -> Hsla {
    surface(1.)
}

/// The blur behind menus, dialogs and notices, in device pixels.
pub fn surface_blur(scale: f32) -> vorkui::Effect {
    vorkui::render::backdrop_blur(24. * scale)
}

pub fn text_selection() -> Hsla {
    accent_color().opacity(0.35)
}

pub fn user_bubble_fill() -> Hsla {
    content(0.1)
}

pub fn composer_fill() -> Hsla {
    content(0.03)
}

pub fn composer_blur() -> f32 {
    24.
}

pub fn composer_border(focused: bool) -> Hsla {
    content(if focused { 0.2 } else { 0.1 })
}

pub fn title_tab_fill(selected: bool, hovered: bool) -> Hsla {
    content(if selected {
        0.1
    } else if hovered {
        0.07
    } else {
        0.04
    })
}

/// The plate's fill: a flat tint of content ink.
pub fn title_tab_background(selected: bool, hovered: bool) -> vorkui::Background {
    title_tab_fill(selected, hovered).into()
}

/// A separate rounded highlight, centred in the title bar.
/// Headline ink owns inactive dimming; the plate never fades its children.
pub fn title_tab_plate(selected: bool, hovered: bool) -> Div {
    div()
        .h(px(TAB_PLATE_HEIGHT))
        .rounded(px(radius::CONTROL))
        .px_2()
        .flex()
        .items_center()
        .bg(title_tab_background(selected, hovered))
}
pub fn shell_fill() -> Hsla {
    SURFACES.with(|fills| {
        fills
            .get()
            .map_or_else(|| surface(SHELL_OPACITY), |fills| fills.shell)
    })
}

pub fn pane_fill() -> Hsla {
    SURFACES.with(|fills| {
        fills
            .get()
            .map_or_else(|| surface(GLASS_PANE_OPACITY), |fills| fills.pane)
    })
}
pub fn section_label(label: impl Into<vorkui::SharedString>) -> Div {
    div()
        .h(px(28.))
        .px_2()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(12.))
        .font_weight(vorkui::FontWeight::MEDIUM)
        .text_color(content(0.5))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}
pub fn icon(path: &'static str, side: f32) -> Svg {
    svg()
        .path(path)
        .size(px(side))
        .text_color(content(0.5))
        .flex_shrink_0()
}
pub fn provider_icon(provider: &str, side: f32) -> Div {
    let (path, monochrome) = match provider {
        "claude" => ("claude.svg", false),
        "omp" => ("omp.svg", false),
        _ => ("codex.svg", false),
    };
    // Like a CSS currentColor mask, VorkUI's SVG mask follows the theme.
    // Image rendering preserves brand colors but has no inherited currentColor.
    let mark = if monochrome {
        svg()
            .path(path)
            .size(px(side))
            .text_color(content(1.))
            .flex_shrink_0()
            .into_any_element()
    } else {
        img(path).size(px(side)).flex_shrink_0().into_any_element()
    };
    div()
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
}
pub fn icon_button(id: &'static str, label: &'static str, path: &'static str) -> Div {
    keyboard_reachable(div().id(id), true)
        .role(Role::Button)
        .aria_label(label)
        .group("chrome-button")
        .cursor(CursorStyle::Arrow)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(radius::CONTROL))
        .text_color(content(0.5))
        .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
        .child(
            icon(path, 14.)
                .text_color(content(0.5))
                .group_hover("chrome-button", |s| s.text_color(content(1.))),
        )
}

/// Puts a clickable element in the Tab order with the shared focus fill.
/// Enter and Space then click it. Unlike `keyboard_reachable` it leaves
/// mouse focus handling alone, so it suits rows and tiles as well as buttons.
pub fn tab_reachable(element: Div) -> Div {
    element
        .focusable()
        .tab_stop(true)
        .focus_visible(|style| style.bg(content(0.16)))
}

/// Keyboard activation leaves the composer focused on pointer presses.
pub fn keyboard_reachable(button: Div, enabled: bool) -> Div {
    button
        .aria_disabled(!enabled)
        .when(enabled, |button| {
            button
                .focusable()
                .tab_stop(true)
                .focus_visible(|style| style.bg(content(0.16)))
        })
        .on_mouse_down(vorkui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
}

// `.primary-action` paints with literal white and black, not theme ink.
pub fn white(alpha: f32) -> Hsla {
    vorkui::hsla(0., 0., 1., alpha)
}
pub fn black(alpha: f32) -> Hsla {
    vorkui::hsla(0., 0., 0., alpha)
}

pub fn syntax_color(kind: &str) -> Hsla {
    let value = match kind {
        "var(--syntax-keyword)" | "var(--syntax-tag)" => 0x569cd6,
        "var(--syntax-callable)" | "var(--syntax-meta)" => 0xdcdcaa,
        "var(--syntax-string)" => 0xce9178,
        "var(--syntax-type)" => 0x4ec9b0,
        "var(--syntax-number)" => 0xb5cea8,
        "var(--syntax-comment)" => 0x6a9955,
        "var(--syntax-property)" => 0x9cdcfe,
        "var(--syntax-invalid)" => 0xf44747,
        "var(--color-markdown-heading)" => 0xf9a8c9,
        _ => return content(1.),
    };
    rgb(value).into()
}

/// Resolve cached grammar colors through the editor palette.
pub fn highlight_color(color: u32) -> Hsla {
    let kind = match color {
        0x569cd6 | 0xc586c0 => "var(--syntax-keyword)",
        0xdcdcaa => "var(--syntax-callable)",
        0xce9178 | 0xd7ba7d => "var(--syntax-string)",
        0x4ec9b0 | 0xb8d7a3 => "var(--syntax-type)",
        0xb5cea8 => "var(--syntax-number)",
        0x6a9955 | 0x608b4e => "var(--syntax-comment)",
        0x9cdcfe => "var(--syntax-property)",
        0xd16969 | 0x646695 => "var(--syntax-meta)",
        0xf44747 => "var(--syntax-invalid)",
        _ => return content(0.92),
    };
    syntax_color(kind)
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_appearance(preferences: &crate::preferences::Preferences) -> impl Drop + use<> {
    struct Restore(Option<SurfaceFills>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SURFACES.with(|fills| fills.set(self.0));
        }
    }
    let restore = Restore(SURFACES.with(|fills| fills.get()));
    configure(preferences);
    restore
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_contrast(ink: Hsla, background: Hsla) -> f32 {
    let background = background.to_rgb();
    let foreground = background.blend(ink.to_rgb());
    let luminance = |color: vorkui::Rgba| {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (a, b) = (luminance(foreground), luminance(background));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod composer_tests;

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    use vorkui::{
        App, Context, EventEmitter, FocusHandle, Focusable, Modifiers, Render, TestAppContext,
        VisualTestContext, Window, px, size,
    };

    struct Surface {
        field: FocusHandle,
        clicks: Rc<Cell<usize>>,
        enabled: bool,
    }
    impl EventEmitter<()> for Surface {}
    impl Focusable for Surface {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.field.clone()
        }
    }
    impl Render for Surface {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            div()
                .size_full()
                .child(
                    div()
                        .id("field")
                        .track_focus(&self.field)
                        .tab_stop(true)
                        .size(px(40.)),
                )
                .child(
                    keyboard_reachable(div().id("action"), self.enabled)
                        .debug_selector(|| "action".into())
                        .size(px(40.))
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                )
        }
    }

    fn surface(
        cx: &mut TestAppContext,
        enabled: bool,
    ) -> (VisualTestContext, Rc<Cell<usize>>, FocusHandle) {
        let clicks = Rc::new(Cell::new(0));
        let shared = clicks.clone();
        let (view, mut cx) = cx.add_window_view(|_, cx| Surface {
            field: cx.focus_handle(),
            clicks: shared,
            enabled,
        });
        let field = view.read_with(&cx, |view, _| view.field.clone());
        cx.update(|window, cx| window.focus(&field, cx));
        cx.simulate_resize(size(px(200.), px(200.)));
        cx.run_until_parked();
        (cx, clicks, field)
    }

    #[test]
    fn a_click_runs_the_action_and_leaves_focus_in_the_field() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mut cx, clicks, field) = surface(cx, true);
        let bounds = cx.debug_bounds("action").unwrap();
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(clicks.get(), 1);
        cx.update(|window, _| assert!(field.is_focused(window)));
    }

    #[test]
    fn tab_reaches_the_action_and_enter_runs_it() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mut cx, clicks, field) = surface(cx, true);
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.update(|window, _| assert!(!field.is_focused(window)));
        // VorkUI clicks on release, once the press landed on the same focus.
        cx.simulate_keystrokes("enter");
        cx.simulate_event(vorkui::KeyUpEvent {
            keystroke: vorkui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    fn tab_skips_a_disabled_action() {
        let cx = &mut vorkui::TestAppContext::new();
        let (mut cx, _, field) = surface(cx, false);
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.update(|window, _| assert!(field.is_focused(window)));
    }
}
