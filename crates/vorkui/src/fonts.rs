//! Core Text owns font matching, shaping and fallback. Public offsets are
//! UTF-8 bytes. Only the platform call uses UTF-16 coordinates.
use crate::*;
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontWeight(pub u16);
impl FontWeight {
    pub const NORMAL: Self = Self(400);
    pub const MEDIUM: Self = Self(500);
    pub const SEMIBOLD: Self = Self(600);
    pub const BOLD: Self = Self(700);
}
impl Default for FontWeight {
    fn default() -> Self {
        Self::NORMAL
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontFeatures(pub Arc<Vec<(SharedString, u32)>>);
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    pub family: SharedString,
    pub features: FontFeatures,
    pub weight: FontWeight,
    pub style: FontStyle,
}
pub fn font(family: impl Into<SharedString>) -> Font {
    Font {
        family: family.into(),
        features: Default::default(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}
impl Default for Font {
    fn default() -> Self {
        font(".SystemUIFont")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UnderlineStyle {
    pub thickness: Pixels,
    pub color: Option<Hsla>,
    pub wavy: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StrikethroughStyle {
    pub thickness: Pixels,
    pub color: Option<Hsla>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HighlightStyle {
    pub color: Option<Hsla>,
    pub background_color: Option<Hsla>,
    pub font_weight: Option<FontWeight>,
    pub font_style: Option<FontStyle>,
    pub fade_out: Option<f32>,
    pub underline: Option<UnderlineStyle>,
    pub strikethrough: Option<StrikethroughStyle>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub len: usize,
    pub font: Font,
    pub color: Hsla,
    pub background_color: Option<Hsla>,
    pub underline: Option<UnderlineStyle>,
    pub strikethrough: Option<StrikethroughStyle>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Fixed(Pixels),
    Em(f32),
}
impl From<Pixels> for LineHeight {
    fn from(value: Pixels) -> Self {
        Self::Fixed(value)
    }
}
impl From<Relative> for LineHeight {
    fn from(value: Relative) -> Self {
        Self::Em(value.0)
    }
}
impl LineHeight {
    pub fn to_pixels(self, em: Pixels) -> Pixels {
        match self {
            Self::Fixed(p) => p,
            Self::Em(n) => em * n,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub color: Hsla,
    pub font_family: SharedString,
    pub font_weight: FontWeight,
    pub font_size: LineHeight,
    pub font_style: FontStyle,
    pub font_features: FontFeatures,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub underline: Option<UnderlineStyle>,
    pub strikethrough: Option<StrikethroughStyle>,
    pub nowrap: bool,
    pub truncate: Truncate,
    pub line_clamp: Option<usize>,
}
impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: black(),
            font_family: ".SystemUIFont".into(),
            font_weight: FontWeight::NORMAL,
            font_size: LineHeight::Em(1.),
            font_style: FontStyle::Normal,
            font_features: Default::default(),
            line_height: LineHeight::Em(1.618),
            text_align: TextAlign::Left,
            underline: None,
            strikethrough: None,
            nowrap: false,
            truncate: Truncate::None,
            line_clamp: None,
        }
    }
}
impl TextStyle {
    pub fn font(&self) -> Font {
        Font {
            family: self.font_family.clone(),
            weight: self.font_weight,
            features: self.font_features.clone(),
            style: self.font_style,
        }
    }
    pub fn to_run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: self.font(),
            color: self.color,
            background_color: None,
            underline: self.underline,
            strikethrough: self.strikethrough,
        }
    }
    pub fn height(&self, rem: Pixels) -> Pixels {
        self.line_height.to_pixels(self.font_size.to_pixels(rem))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontRun {
    pub len: usize,
    pub font_id: FontId,
}
#[derive(Clone, Debug)]
pub struct Glyph {
    pub id: u16,
    pub index: usize,
    pub position: Point<Pixels>,
    pub is_emoji: bool,
}
#[derive(Clone, Debug)]
pub struct GlyphRun {
    pub font_id: FontId,
    pub glyphs: Vec<Glyph>,
}
#[derive(Debug)]
pub struct LineLayout {
    pub font_size: Pixels,
    pub width: Pixels,
    pub ascent: Pixels,
    pub descent: Pixels,
    pub runs: Vec<GlyphRun>,
    pub len: usize,
}

#[repr(C)]
struct Span {
    start: u32,
    length: u32,
    face: u32,
}
type Collector =
    extern "C" fn(*mut c_void, u32, bool, usize, *const u16, *const Point<f64>, *const isize);
unsafe extern "C" {
    fn vk_embedded_font(bytes: *const u8, len: usize) -> u32;
    fn vk_face(name: *const u8, len: usize, weight: f32, italic: bool, tabular: bool) -> u32;
    fn vk_font_metrics(face: u32, size: f32, metrics: *mut f32);
    fn vk_shape(
        chars: *const u16,
        len: usize,
        spans: *const Span,
        count: usize,
        size: f32,
        metrics: *mut f32,
        ctx: *mut c_void,
        collect: Collector,
    );
    fn vk_ink_bounds(face: u32, glyph: u16, size: f32, x: f32, y: f32, out: *mut i32);
    fn vk_ink(
        face: u32,
        glyph: u16,
        size: f32,
        x: f32,
        y: f32,
        width: usize,
        height: usize,
        color: bool,
        data: *mut u8,
    ) -> bool;
}

struct Output<'a> {
    bytes: &'a [usize],
    runs: Vec<GlyphRun>,
}
extern "C" fn collect(
    ctx: *mut c_void,
    face: u32,
    emoji: bool,
    n: usize,
    glyphs: *const u16,
    positions: *const Point<f64>,
    offsets: *const isize,
) {
    // Core Text retains these three arrays for the duration of this synchronous call.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let mut row = Vec::with_capacity(n);
    for i in 0..n {
        let (id, p, offset) = unsafe { (*glyphs.add(i), *positions.add(i), *offsets.add(i)) };
        let index = out.bytes.get(offset as usize).copied().unwrap_or_default();
        row.push(Glyph {
            id,
            index,
            position: point(px(p.x as f32), px(-p.y as f32)),
            is_emoji: emoji,
        });
    }
    out.runs.push(GlyphRun {
        font_id: FontId(face),
        glyphs: row,
    });
}

pub const SUBPIXEL_VARIANTS_X: u8 = 4;
pub const SUBPIXEL_VARIANTS_Y: u8 = 1;
#[derive(Clone, Copy, Debug)]
pub struct RenderGlyphParams {
    pub font_id: FontId,
    pub glyph_id: u16,
    pub font_size: Pixels,
    pub subpixel_variant: Point<u8>,
    pub scale_factor: f32,
    pub is_emoji: bool,
}
impl RenderGlyphParams {
    fn offset(&self) -> (f32, f32) {
        (
            self.subpixel_variant.x as f32 / SUBPIXEL_VARIANTS_X as f32,
            self.subpixel_variant.y as f32 / SUBPIXEL_VARIANTS_Y as f32,
        )
    }
}
#[derive(Default)]
pub struct MacText {
    faces: Mutex<HashMap<Font, FontId>>,
}
impl MacText {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(&self, font: Font, bytes: &'static [u8]) {
        let face = unsafe { vk_embedded_font(bytes.as_ptr(), bytes.len()) };
        assert_ne!(face, u32::MAX, "invalid embedded font {}", font.family);
        self.faces.lock().unwrap().insert(font, FontId(face));
    }
    pub fn resolve_font(&self, font: &Font) -> FontId {
        let mut faces = self.faces.lock().unwrap();
        if let Some(id) = faces.get(font) {
            return *id;
        }
        if !font.features.0.is_empty()
            && let Some(id) = faces.get(&Font {
                features: Default::default(),
                ..font.clone()
            })
        {
            return *id;
        }
        let numbers = font
            .features
            .0
            .iter()
            .any(|(key, value)| key == "tnum" && *value != 0);
        let id = FontId(unsafe {
            vk_face(
                font.family.as_ptr(),
                font.family.len(),
                font.weight.0 as f32,
                font.style == FontStyle::Italic,
                numbers,
            )
        });
        faces.insert(font.clone(), id);
        id
    }
    pub fn font_id(&self, font: &Font) -> Result<FontId> {
        ensure!(!font.family.is_empty(), "font family is empty");
        Ok(self.resolve_font(font))
    }
    fn metrics(&self, font: FontId, size: Pixels) -> [Pixels; 2] {
        let mut metrics = [0.; 2];
        unsafe { vk_font_metrics(font.0, size.0, metrics.as_mut_ptr()) }
        metrics.map(px)
    }
    pub fn ascent(&self, font: FontId, size: Pixels) -> Pixels {
        self.metrics(font, size)[0]
    }
    pub fn descent(&self, font: FontId, size: Pixels) -> Pixels {
        -self.metrics(font, size)[1]
    }
    pub fn advance(&self, font_id: FontId, em: Pixels, ch: char) -> Result<Size<Pixels>> {
        let mut bytes = [0; 4];
        let text = ch.encode_utf8(&mut bytes);
        let line = self.layout_line(
            text,
            em,
            &[FontRun {
                font_id,
                len: text.len(),
            }],
        );
        Ok(size(line.width, line.ascent + line.descent))
    }
    pub fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let default = || self.resolve_font(&Font::default());
        if text.is_empty() {
            let face = runs.first().map_or_else(default, |run| run.font_id);
            let [ascent, descent] = self.metrics(face, font_size);
            return LineLayout {
                font_size,
                width: px(0.),
                ascent,
                descent,
                runs: vec![],
                len: 0,
            };
        }
        let mut units = Vec::with_capacity(text.len());
        let mut bytes = Vec::with_capacity(text.len() + 1);
        for (i, ch) in text.char_indices() {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                units.push(*unit);
                bytes.push(i);
            }
        }
        bytes.push(text.len());
        let mut spans = Vec::with_capacity(runs.len().max(1));
        let (mut source, mut start) = (0usize, 0usize);
        for r in runs {
            source = source.saturating_add(r.len).min(text.len());
            let end = bytes.partition_point(|b| *b < source);
            if start < end {
                spans.push(Span {
                    start: start as u32,
                    length: (end - start) as u32,
                    face: r.font_id.0,
                });
                start = end;
            }
        }
        if start < units.len() {
            spans.push(Span {
                start: start as u32,
                length: (units.len() - start) as u32,
                face: default().0,
            });
        }
        let mut result = Output {
            bytes: &bytes,
            runs: Vec::with_capacity(spans.len()),
        };
        let mut dims = [0.; 3];
        unsafe {
            vk_shape(
                units.as_ptr(),
                units.len(),
                spans.as_ptr(),
                spans.len(),
                font_size.0,
                dims.as_mut_ptr(),
                (&mut result as *mut Output).cast(),
                collect,
            )
        }
        let [width, ascent, descent] = dims.map(px);
        LineLayout {
            font_size,
            width,
            ascent,
            descent,
            runs: result.runs,
            len: text.len(),
        }
    }
    pub fn glyph_raster_bounds(&self, p: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        let size_px = p.font_size.0 * p.scale_factor;
        ensure!(size_px > 0. && size_px <= 16384., "invalid glyph size");
        let mut bounds = [0; 4];
        let (x, y) = p.offset();
        unsafe { vk_ink_bounds(p.font_id.0, p.glyph_id, size_px, x, y, bounds.as_mut_ptr()) }
        let [left, top, w, h] = bounds.map(DevicePixels);
        Ok(Bounds::new(point(left, top), size(w, h)))
    }
    pub fn rasterize_glyph(
        &self,
        p: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        let w = bounds.size.width.0 as usize;
        let h = bounds.size.height.0 as usize;
        ensure!(
            w <= 16384 && h <= 16384 && w * h <= 16_777_216,
            "glyph exceeds drawing budget"
        );
        let mut pixels = vec![0; w * h * if p.is_emoji { 4 } else { 1 }];
        let (x, y) = p.offset();
        if !pixels.is_empty() {
            ensure!(
                unsafe {
                    vk_ink(
                        p.font_id.0,
                        p.glyph_id,
                        p.font_size.0 * p.scale_factor,
                        x - bounds.origin.x.0 as f32,
                        y - bounds.origin.y.0 as f32,
                        w,
                        h,
                        p.is_emoji,
                        pixels.as_mut_ptr(),
                    )
                },
                "cannot allocate glyph graphics context"
            );
        }
        Ok((bounds.size, pixels))
    }
}
