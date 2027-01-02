//! Logical geometry becomes device coordinates at the paint boundary.
//! A group effect is explicit. No color or alpha value is a renderer command.
use crate::*;
use anyhow::{Result, ensure};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Effect {
    #[default]
    None,
    Blur(f32),
    EdgeFade {
        begin: bool,
        top: f32,
        bottom: f32,
    },
    HorizontalFade {
        begin: bool,
        width: f32,
    },
    Radial {
        begin: bool,
        inner: f32,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct PaintQuad {
    pub bounds: Bounds<Pixels>,
    pub corner_radii: Corners<Pixels>,
    pub background: Background,
    pub border_widths: Edges<Pixels>,
    pub border_color: Hsla,
    pub effect: Effect,
}
pub fn fill(bounds: Bounds<Pixels>, color: impl Into<Background>) -> PaintQuad {
    PaintQuad {
        bounds,
        background: color.into(),
        corner_radii: Default::default(),
        border_widths: Default::default(),
        border_color: transparent_black(),
        effect: Effect::None,
    }
}
impl PaintQuad {
    pub fn corner_radii(mut self, values: impl Into<Corners<Pixels>>) -> Self {
        self.corner_radii = values.into();
        self
    }
    pub fn border_widths(mut self, values: impl Into<Edges<Pixels>>) -> Self {
        self.border_widths = values.into();
        self
    }
    pub fn border_color(mut self, ink: impl Into<Hsla>) -> Self {
        self.border_color = ink.into();
        self
    }
    pub fn effect(mut self, effect: Effect) -> Self {
        self.effect = effect;
        self
    }

    fn scaled(self, scale: f32, clip: Bounds<ScaledPixels>, opacity: f32) -> Quad {
        Quad {
            bounds: self.bounds.scale(scale),
            content_mask: ContentMask { bounds: clip },
            background: self.background.opacity(opacity),
            border_color: self.border_color.opacity(opacity),
            border_widths: self.border_widths.scale(scale),
            corner_radii: self.corner_radii.scale(scale),
            effect: self.effect,
        }
    }
}
impl Background {
    pub fn opacity(self, alpha: f32) -> Self {
        if alpha == 1. {
            return self;
        }
        match self {
            Self::Solid(c) => Self::Solid(c.opacity(alpha)),
            Self::Linear {
                degrees,
                mut start,
                mut end,
            } => {
                start.color = start.color.opacity(alpha);
                end.color = end.color.opacity(alpha);
                Self::Linear {
                    degrees,
                    start,
                    end,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Quad {
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub border_widths: Edges<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub effect: Effect,
}
#[derive(Clone, Copy, Debug)]
pub struct Shadow {
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub blur_radius: ScaledPixels,
    pub corner_radii: Corners<ScaledPixels>,
    pub element_bounds: Bounds<ScaledPixels>,
    pub element_corner_radii: Corners<ScaledPixels>,
}
#[derive(Default)]
pub(crate) struct SpriteStyle {
    pub tint: Option<Hsla>,
    pub turns: f32,
}
#[derive(Clone)]
pub(crate) struct Sprite {
    pub image: Arc<RenderImage>,
    pub index: usize,
    pub dest: Bounds<ScaledPixels>,
    pub mask: Bounds<ScaledPixels>,
    pub clip: Bounds<ScaledPixels>,
    pub radius: Corners<ScaledPixels>,
    pub tint: Option<Hsla>,
    pub opacity: f32,
    pub turns: f32,
}
#[derive(Clone)]
pub(crate) struct Letter {
    pub origin: Point<ScaledPixels>,
    pub mask: Bounds<ScaledPixels>,
    pub color: Hsla,
    pub font: FontId,
    pub glyph: u16,
    pub size: ScaledPixels,
    pub emoji: bool,
}
#[derive(Clone)]
pub(crate) struct Drawing {
    pub points: Arc<[Point<ScaledPixels>]>,
    pub stroke: Option<ScaledPixels>,
    pub closed: bool,
    pub color: Background,
    pub clip: Bounds<ScaledPixels>,
}
#[derive(Clone)]
pub(crate) enum Primitive {
    Quad(Quad),
    Shadow(Shadow),
    Sprite(Sprite),
    Letter(Letter),
    Path(Drawing),
}

pub struct PathBuilder {
    vertices: Vec<Point<Pixels>>,
    stroke: Option<Pixels>,
    closed: bool,
}
pub struct Path {
    vertices: Vec<Point<Pixels>>,
    stroke: Option<Pixels>,
    closed: bool,
}
impl PathBuilder {
    pub fn fill() -> Self {
        Self {
            vertices: vec![],
            stroke: None,
            closed: false,
        }
    }
    pub fn stroke(width: Pixels) -> Self {
        Self {
            stroke: Some(width),
            ..Self::fill()
        }
    }
    pub fn move_to(&mut self, p: Point<Pixels>) {
        self.vertices.clear();
        self.vertices.push(p);
    }
    pub fn curve_to(&mut self, end: Point<Pixels>, control: Point<Pixels>) {
        let Some(&from) = self.vertices.last() else {
            return;
        };
        for step in 1..=12 {
            let t = step as f32 / 12.;
            let a = 1. - t;
            self.vertices
                .push(from * (a * a) + control * (2. * a * t) + end * (t * t));
        }
    }
    pub fn line_to(&mut self, p: Point<Pixels>) {
        self.vertices.push(p);
    }
    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn build(self) -> Result<Path> {
        ensure!(self.vertices.len() >= 2, "empty path");
        ensure!(
            self.vertices
                .iter()
                .all(|p| p.x.0.is_finite() && p.y.0.is_finite()),
            "non-finite path"
        );
        Ok(Path {
            vertices: self.vertices,
            stroke: self.stroke,
            closed: self.closed,
        })
    }
}
impl Path {
    pub(crate) fn scaled(
        self,
        scale: f32,
        color: Background,
        clip: Bounds<ScaledPixels>,
    ) -> Drawing {
        Drawing {
            points: self.vertices.into_iter().map(|p| p.scale(scale)).collect(),
            stroke: self.stroke.map(|x| x.scale(scale)),
            closed: self.closed,
            color,
            clip,
        }
    }
}
impl Window {
    pub fn paint_quad(&mut self, quad: PaintQuad) {
        if quad.bounds.is_empty() || !self.mask.bounds.intersects(&quad.bounds) {
            return;
        }
        let sc = self.scale_factor();
        self.frame.scene.push(Primitive::Quad(quad.scaled(
            sc,
            self.mask.bounds.scale(sc),
            self.opacity,
        )));
    }
    /// Animate within a fixed cell on the window's shared clock. The closure
    /// receives elapsed milliseconds and must not change layout or hit targets.
    pub fn paint_pulsing_quad(
        &mut self,
        cell: Bounds<Pixels>,
        draw: impl Fn(u64) -> PaintQuad + 'static,
    ) {
        let clip = self.mask.bounds.intersect(&cell);
        if self.opacity <= 0. || clip.is_empty() {
            return;
        }
        let scale = self.scale_factor();
        let clip = clip.scale(scale);
        let opacity = self.opacity;
        let quad = move |time| Primitive::Quad(draw(time).scaled(scale, clip, opacity));
        let index = self.frame.scene.len();
        self.frame.scene.push(quad(0));
        self.frame.pulse(index, move |time, item| {
            *item = quad(time);
            true
        });
    }

    /// Move the vertices of a filled polygon inside a fixed cell. Return
    /// false with the final shape to retire the pulse without another layout.
    pub fn paint_pulsing_polygon<const N: usize>(
        &mut self,
        cell: Bounds<Pixels>,
        color: Hsla,
        draw: impl Fn(u64) -> ([Point<Pixels>; N], bool) + 'static,
    ) {
        let clip = self.mask.bounds.intersect(&cell);
        if N < 3 || self.opacity <= 0. || clip.is_empty() {
            return;
        }
        let scale = self.scale_factor();
        let index = self.frame.scene.len();
        let (points, _) = draw(0);
        self.frame.scene.push(Primitive::Path(Drawing {
            points: points.map(|p| p.scale(scale)).into(),
            stroke: None,
            closed: true,
            color: Background::from(color).opacity(self.opacity),
            clip: clip.scale(scale),
        }));
        self.frame.pulse(index, move |time, item| {
            let Primitive::Path(path) = item else {
                return false;
            };
            let (points, running) = draw(time);
            for (vertex, p) in Arc::make_mut(&mut path.points).iter_mut().zip(points) {
                *vertex = p.scale(scale);
            }
            running
        });
    }
    pub(crate) fn paint_box(&mut self, bounds: Bounds<Pixels>, s: &StyleRefinement) {
        let sc = self.scale_factor();
        let clip = self.mask.bounds;
        for shadow in &s.shadow {
            let mut blur = bounds.inset(-shadow.spread_radius);
            blur.origin += shadow.offset;
            if !clip.intersects(&blur.inset(-shadow.blur_radius * 2.)) {
                continue;
            }
            self.frame.scene.push(Primitive::Shadow(Shadow {
                bounds: blur.scale(sc),
                content_mask: ContentMask {
                    bounds: clip.scale(sc),
                },
                color: shadow.color.opacity(self.opacity),
                blur_radius: shadow.blur_radius.scale(sc),
                corner_radii: s
                    .radius
                    .map(|r| (r + shadow.spread_radius).max(px(0.)))
                    .scale(sc),
                element_bounds: bounds.scale(sc),
                element_corner_radii: s.radius.scale(sc),
            }));
        }
        if s.fill.is_some() || s.widths != Edges::default() {
            self.paint_quad(
                fill(bounds, s.fill.unwrap_or_default())
                    .corner_radii(s.radius)
                    .border_color(s.stroke)
                    .border_widths(s.widths),
            );
        }
    }
    pub fn paint_path(&mut self, path: Path, color: impl Into<Background>) {
        let sc = self.scale_factor();
        let drawing = path.scaled(
            sc,
            color.into().opacity(self.opacity),
            self.mask.bounds.scale(sc),
        );
        self.frame.scene.push(Primitive::Path(drawing));
    }
    pub fn paint_glyph(
        &mut self,
        origin: Point<Pixels>,
        font: FontId,
        glyph: u16,
        size: Pixels,
        color: Hsla,
    ) -> Result<()> {
        self.letter(origin, font, glyph, size, color, false);
        Ok(())
    }
    /// Vary a glyph's ink without reshaping its line or rebuilding the view.
    pub fn paint_pulsing_glyph(
        &mut self,
        origin: Point<Pixels>,
        font: FontId,
        glyph: u16,
        size: Pixels,
        color: impl Fn(u64) -> Hsla + 'static,
    ) {
        let index = self.frame.scene.len();
        let opacity = self.opacity;
        self.letter(origin, font, glyph, size, white(), false);
        self.frame.pulse(index, move |time, item| {
            if let Primitive::Letter(letter) = item {
                letter.color = color(time).opacity(opacity);
            }
            true
        });
    }
    pub fn paint_emoji(
        &mut self,
        origin: Point<Pixels>,
        font: FontId,
        glyph: u16,
        size: Pixels,
    ) -> Result<()> {
        self.letter(origin, font, glyph, size, white(), true);
        Ok(())
    }
    pub(crate) fn letter(
        &mut self,
        origin: Point<Pixels>,
        font: FontId,
        glyph: u16,
        size: Pixels,
        color: Hsla,
        emoji: bool,
    ) {
        if self.opacity <= 0. || color.a <= 0. {
            return;
        }
        let b = self.mask.bounds;
        if origin.x < b.left() - size * 2.
            || origin.x > b.right() + size
            || origin.y < b.top() - size
            || origin.y > b.bottom() + size * 2.
        {
            return;
        }
        let sc = self.scale_factor();
        self.frame.scene.push(Primitive::Letter(Letter {
            origin: origin.scale(sc),
            mask: b.scale(sc),
            color: color.opacity(self.opacity),
            font,
            glyph,
            size: size.scale(sc),
            emoji,
        }));
    }
    pub(crate) fn sprite(
        &mut self,
        dest: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        radius: Corners<Pixels>,
        image: Arc<RenderImage>,
        index: usize,
        style: SpriteStyle,
    ) {
        if dest.is_empty() || !dest.intersects(&self.mask.bounds) {
            return;
        }
        let sc = self.scale_factor();
        self.frame.scene.push(Primitive::Sprite(Sprite {
            image,
            index,
            dest: dest.scale(sc),
            clip: clip.scale(sc),
            mask: self.mask.bounds.scale(sc),
            radius: radius.scale(sc),
            tint: style.tint,
            opacity: self.opacity,
            turns: style.turns,
        }));
    }
    #[cfg(feature = "test-support")]
    pub fn painted_glyph_colors(&self) -> Vec<Hsla> {
        self.frame
            .scene
            .iter()
            .filter_map(|p| match p {
                Primitive::Letter(glyph) if !glyph.emoji => Some(glyph.color),
                _ => None,
            })
            .collect()
    }
    #[cfg(feature = "test-support")]
    pub fn painted_quads(&self) -> Vec<Quad> {
        self.frame
            .scene
            .iter()
            .filter_map(|p| match p {
                Primitive::Quad(q) => Some(*q),
                _ => None,
            })
            .collect()
    }
}
