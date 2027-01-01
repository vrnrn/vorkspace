//! Static Bot identity drawn from its shape and color.
use vorkspace_core::{
    bot::Bot,
    project_appearance::{auto_contrast_color, brightness},
};
use vorkspace_ui::theme::{warning, working};
use vorkui::{
    AnyElement, Bounds, Hsla, PathBuilder, Pixels, Window, canvas, div, fill, point, prelude::*,
    px, rgb, size,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BotLookConfig {
    pub shape: &'static str,
    pub color: u32,
}

impl BotLookConfig {
    pub fn from_bot(bot: &Bot) -> Self {
        Self {
            shape: bot.badge_shape(),
            color: bot.color,
        }
    }

    fn on_ink(mut self) -> Self {
        if brightness(self.color) > 0.8 {
            self.color = auto_contrast_color(self.color);
        }
        self
    }
}

fn rounded(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    width: f32,
    height: f32,
    vertical_offset: f32,
    radius: f32,
    color: Hsla,
) {
    let side = bounds.size.width;
    let center = bounds.center() + point(px(0.), side * vertical_offset);
    let at = center - point(side * (width / 2.), side * (height / 2.));
    let dimensions = size(side * width, side * height);
    window.paint_quad(fill(Bounds::new(at, dimensions), color).corner_radii(side * radius));
}

fn polygon(window: &mut Window, bounds: Bounds<Pixels>, sides: usize, rotation: f32, color: Hsla) {
    let mut path = PathBuilder::fill();
    let radius = bounds.size.width * 0.475;
    let center = bounds.center();
    for edge in 0..sides {
        let angle = rotation + std::f32::consts::TAU * (edge as f32 / sides as f32);
        let vertex = center + point(radius * angle.cos(), radius * angle.sin());
        if edge == 0 {
            path.move_to(vertex);
        } else {
            path.line_to(vertex);
        }
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn circle(window: &mut Window, center: vorkui::Point<Pixels>, radius: Pixels, color: Hsla) {
    let at = center - point(radius, radius);
    window.paint_quad(
        fill(Bounds::new(at, size(radius * 2., radius * 2.)), color).corner_radii(radius),
    );
}

pub fn bot_avatar(bot: &Bot, status: &str, side: f32) -> AnyElement {
    avatar_with_look(BotLookConfig::from_bot(bot), status, side)
}

/// A Bot on a solid ink button. A body as pale as the button would vanish and
/// leave two floating eyes, so it trades colors with them.
pub fn avatar_on_ink(bot: &Bot, side: f32) -> AnyElement {
    avatar_with_look(BotLookConfig::from_bot(bot).on_ink(), "idle", side)
}

/// A face waking up. `open` runs from closed eyes at 0 to the usual face at 1.
pub fn waking_avatar(bot: &Bot, open: f32, side: f32) -> AnyElement {
    face(BotLookConfig::from_bot(bot), "idle", open, side)
}

pub fn avatar_with_look(look: BotLookConfig, status: &str, side: f32) -> AnyElement {
    face(look, status, 1., side)
}

fn face(look: BotLookConfig, status: &str, open: f32, side: f32) -> AnyElement {
    let marker = match status {
        "needs-you" => Some(warning()),
        "working" => Some(working()),
        _ => None,
    };
    let body = rgb(look.color).into();
    let ink = rgb(auto_contrast_color(look.color)).into();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let side = bounds.size.width;
            let center = bounds.center();
            match look.shape {
                "circle" => circle(window, center, side * 0.47, body),
                "rounded" => rounded(window, bounds, 0.92, 0.92, 0., 0.22, body),
                "pill" => rounded(window, bounds, 0.94, 0.78, 0., 0.39, body),
                "hex" => polygon(window, bounds, 6, -std::f32::consts::FRAC_PI_2, body),
                "octagon" => polygon(window, bounds, 8, std::f32::consts::FRAC_PI_8, body),
                "ghost" => {
                    rounded(window, bounds, 0.84, 0.60, 0.13, 0.08, body);
                    circle(
                        window,
                        center - point(px(0.), side * 0.05),
                        side * 0.42,
                        body,
                    );
                }
                "tv" => rounded(window, bounds, 0.94, 0.74, 0., 0.13, body),
                _ => rounded(window, bounds, 0.92, 0.92, 0., 0.30, body),
            }
            for offset in [-0.16, 0.16] {
                let eye = center + point(side * offset, px(0.));
                if open >= 1. {
                    circle(window, eye, side * 0.085, ink);
                    continue;
                }
                // Closed lids are a line as wide as the open eye.
                let (width, height) = (side * 0.17, side * (0.03 + 0.14 * open.max(0.)));
                let at = eye - point(width / 2., height / 2.);
                window.paint_quad(
                    fill(Bounds::new(at, size(width, height)), ink).corner_radii(height / 2.),
                );
            }
            if let Some(color) = marker {
                let at = center + point(side * 0.33, -side * 0.33);
                circle(window, at, side * 0.125, rgb(0x141416).into());
                circle(window, at, side * 0.085, color);
            }
        },
    )
    .size(px(side))
    .flex_shrink_0()
    .into_any_element()
}

pub fn color_swatch(color: u32, side: f32) -> AnyElement {
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(color))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkspace_core::bot::{COLOR_CHIEF, COLORS_BOT};

    #[test]
    fn only_a_pale_body_changes_color_on_a_solid_ink_button() {
        let look = |color| BotLookConfig {
            shape: "hex",
            color,
        };
        let chief = look(COLOR_CHIEF).on_ink();
        assert!(brightness(chief.color) < 0.1);
        assert!(brightness(auto_contrast_color(chief.color)) > 0.9);
        for color in COLORS_BOT {
            assert_eq!(look(color).on_ink(), look(color));
        }
    }
}
