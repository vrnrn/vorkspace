//! Shared native control behavior; callers retain their surface-specific styling.
use vorkspace_ui::radius;
pub mod page;
pub mod tab_drag;

use vorkspace_ui::theme::{accent_color, content};
use vorkui::{
    Bounds, Context, Div, ElementId, IntoElement, Pixels, Render, Role, SharedString, Window, div,
    prelude::*, px,
};

/// Only the two ramps need before/after textures. Include one device pixel
/// for fractional boundaries. Overlapping ramps must be blended together.
pub(crate) fn paint_vertical_fade(
    bounds: Bounds<Pixels>,
    begin: bool,
    top: f32,
    bottom: f32,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let mut paint = |region, top: f32, bottom: f32| {
        let marker = vorkui::render::edge_fade(begin, top * scale, bottom * scale);
        window.paint_quad(vorkui::fill(region, vorkui::black()).effect(marker));
    };
    let guard = 1. / scale;
    if bounds.size.height <= px(top + bottom + 2. * guard) {
        paint(bounds, top, bottom);
        return;
    }
    if top > 0. {
        let mut band = bounds;
        band.size.height = px(top + guard);
        paint(band, top, 0.);
    }
    if bottom > 0. {
        let mut band = bounds;
        band.size.height = px(bottom + guard);
        band.origin.y = bounds.bottom() - band.size.height;
        paint(band, 0., bottom);
    }
}

/// VorkUI routes Return/Space releases and accessibility clicks through `on_click`.
/// Do not add a second key handler: it would activate the same command twice.
/// `enabled` admits keyboard focus; callers own disabled styling and callback guards.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Div {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.into())
        .aria_disabled(!enabled)
        .when(enabled, |d| {
            d.focusable()
                .tab_stop(true)
                // Adding keyboard access must not steal an input's focus on click.
                .on_mouse_down(vorkui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .focus_visible(|s| s.bg(content(0.15)).border_color(accent_color()))
        })
}

/// The common 24px icon action frame. Ink, cursor and hover remain caller-owned.
pub fn icon_button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Div {
    let label = label.into();
    button(id, label.clone(), enabled)
        .size(px(24.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::CONTROL))
        .tooltip(move |_, cx| cx.new_entity(|_| Tooltip(label.clone())).into())
}

pub fn rail_icon_button(id: &'static str, label: &'static str, icon: &'static str) -> Div {
    vorkspace_ui::theme::icon_button(id, label, icon)
        .debug_selector(move || id.into())
        .size(px(32.))
        .tooltip(move |_, cx| cx.new_entity(|_| Tooltip(label.into())).into())
}

/// A 36×20 settings switch. Disabled presentation belongs to its containing row.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    enabled: bool,
) -> Div {
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label.into())
        .aria_toggled(if on {
            vorkui::Toggled::True
        } else {
            vorkui::Toggled::False
        })
        .relative()
        .w(px(36.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded(px(vorkspace_ui::fluid::SWITCH_RADIUS))
        // A solid accent track when on, a flat tint when off.
        .bg(if on {
            accent_color()
        } else {
            vorkspace_ui::fluid::switch_off()
        })
        .when(enabled, |d| {
            d.focusable()
                .tab_stop(true)
                .on_mouse_down(vorkui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .focus_visible(move |s| {
                    // A focus fill does not change the track or knob geometry.
                    s.bg(if on {
                        accent_color().opacity(0.65)
                    } else {
                        content(0.4)
                    })
                })
        })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if on { 18. } else { 2. }))
                .size(px(16.))
                // knob: a rounded square in the pill.
                .rounded(px(3.))
                .bg(vorkspace_ui::fluid::knob(on)),
        )
}

/// The existing visual-artifact tooltip, shared by compact icon actions.
pub struct Tooltip(pub SharedString);
impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        vorkspace_ui::fluid::tip()
            .max_w((window.viewport_size().width - px(8.)).clamp(px(1.), px(400.)))
            .debug_selector(|| "control-tooltip".into())
            .child(self.0.clone())
    }
}

/// VorkUI's simulate_keystrokes emits only key-down; native buttons click on key-up.
#[cfg(any(test, feature = "test-support"))]
pub fn press_key(visual: &mut vorkui::VisualTestContext, key: &str) {
    use vorkui::InputEvent as _;
    visual.update(|window, cx| {
        let keystroke = vorkui::Keystroke::parse(key).unwrap();
        window.dispatch_event(
            vorkui::KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(vorkui::KeyUpEvent { keystroke }.to_platform_input(), cx);
    });
    visual.run_until_parked();
    visual.refresh().unwrap();
}

#[cfg(test)]
mod tests;

/// A secondary (outlined) button.
pub fn secondary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    danger: bool,
    disabled: bool,
) -> Div {
    button_base(id, label, !disabled).map(|d| {
        if disabled {
            d.opacity(0.4)
                .text_color(if danger { red(1.) } else { content(0.7) })
        } else if danger {
            d.cursor_pointer().text_color(red(1.)).hover(|s| {
                s.border_color(red(0.4))
                    .bg(vorkspace_ui::fluid::wash(red(0.1)))
            })
        } else {
            d.cursor_pointer().text_color(content(0.7)).hover(|s| {
                s.bg(vorkspace_ui::fluid::hover(0.1))
                    .text_color(content(1.))
            })
        }
    })
}

fn button_base(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Div {
    button(id, label, enabled)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.))
        .rounded(px(radius::CONTROL))
        .border_1()
        .border_color(content(0.1))
        .px(px(10.))
        .py_1()
        .text_size(px(12.))
        .line_height(px(16.))
        .whitespace_nowrap()
}

/// The later clicks of a double-click. An action that grants something must
/// ignore them: the first click may already have brought up another request
/// under the pointer.
pub fn repeated(event: &vorkui::ClickEvent) -> bool {
    event.click_count() > 1
}

pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
) -> Div {
    let ink = vorkspace_ui::fluid::on_ink();
    button_base(id, label, !disabled)
        .border_0()
        .bg(content(1.))
        .text_color(ink)
        .font_weight(vorkui::FontWeight::MEDIUM)
        .map(|d| {
            if disabled {
                d.opacity(0.4)
            } else {
                d.cursor_pointer()
                    .hover(move |s| s.bg(content(0.85)).text_color(ink))
            }
        })
}

pub fn red(alpha: f32) -> vorkui::Hsla {
    vorkspace_ui::theme::status(vorkspace_ui::theme::StatusColor::Danger, alpha)
}

pub fn bot_button(id: impl Into<vorkui::ElementId>, label: impl Into<SharedString>) -> Div {
    let label = label.into();
    crate::controls::button(id, label.clone(), true)
        .cursor(vorkui::CursorStyle::Arrow)
        .flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1p5()
        .rounded(px(radius::CONTROL))
        .text_size(px(12.))
        .text_color(content(0.8))
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.08))
                .text_color(content(1.))
        })
        .child(label)
}
