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
    /// Samples the original pixels at spaced intervals, leaving visible echoes.
    DistortedGlass {
        spacing: f32,
    },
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
    Artwork {
        begin: bool,
        empty: bool,
        haze: bool,
        opacity: f32,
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
}
impl Background {
    fn scaled(mut self, scale: f32) -> Self {
        match &mut self {
            Self::Field { pitch, .. } | Self::Dots { pitch, .. } => *pitch *= scale,
            _ => {}
        }
        self
    }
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
            Self::Field { ink, pitch } => Self::Field {
                ink: ink.opacity(alpha),
                pitch,
            },
            Self::Dots {
                ink,
                top,
                bottom,
                pitch,
            } => Self::Dots {
                ink: ink.opacity(alpha),
                top,
                bottom,
                pitch,
            },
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
        self.frame.scene.push(Primitive::Quad(Quad {
            bounds: quad.bounds.scale(sc),
            content_mask: ContentMask {
                bounds: self.mask.bounds.scale(sc),
            },
            background: quad.background.scaled(sc).opacity(self.opacity),
            border_color: quad.border_color.opacity(self.opacity),
            border_widths: quad.border_widths.scale(sc),
            corner_radii: quad.corner_radii.scale(sc),
            effect: quad.effect,
        }));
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
            color.into().scaled(sc).opacity(self.opacity),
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
    pub fn paint_image(
        &mut self,
        dest: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        radius: Corners<Pixels>,
        image: Arc<RenderImage>,
        index: usize,
    ) -> Result<()> {
        ensure!(index < image.frame_count(), "no frame {index}");
        self.sprite(dest, clip, radius, image, index, SpriteStyle::default());
        Ok(())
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
