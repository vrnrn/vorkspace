//! Color math is expressed in sRGB. Render targets receive premultiplied
//! colors at compositing time, so an opacity change never darkens the tint.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Hsla {
    pub h: f32,
    pub s: f32,
    pub l: f32,
    pub a: f32,
}

pub const fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    Hsla { h, s, l, a }
}
pub const fn black() -> Hsla {
    hsla(0., 0., 0., 1.)
}
pub const fn white() -> Hsla {
    hsla(0., 0., 1., 1.)
}
pub const fn transparent_black() -> Hsla {
    hsla(0., 0., 0., 0.)
}
pub fn rgba(value: u32) -> Rgba {
    let [r, g, b, a] = value.to_be_bytes().map(|x| f32::from(x) / 255.);
    Rgba { r, g, b, a }
}
pub fn rgb(value: u32) -> Rgba {
    rgba((value << 8) | 255)
}

impl Hsla {
    pub fn opacity(self, amount: f32) -> Self {
        Self {
            a: self.a * amount.clamp(0., 1.),
            ..self
        }
    }
    pub fn to_rgb(self) -> Rgba {
        self.into()
    }
    pub fn blend(self, top: Self) -> Self {
        self.to_rgb().blend(top.to_rgb()).into()
    }
}

impl Rgba {
    pub fn opacity(self, amount: f32) -> Self {
        Self {
            a: self.a * amount.clamp(0., 1.),
            ..self
        }
    }
    pub fn blend(self, top: Self) -> Self {
        let a = top.a + self.a * (1. - top.a);
        if a <= 0. {
            return Self::default();
        }
        let mix = |lo: f32, hi: f32| lo + (hi - lo) * (top.a / a);
        Self {
            r: mix(self.r, top.r),
            g: mix(self.g, top.g),
            b: mix(self.b, top.b),
            a,
        }
    }
}

impl From<Hsla> for Rgba {
    fn from(v: Hsla) -> Self {
        let c = v.s * v.l.min(1. - v.l);
        let channel = |offset: f32| {
            let p = (offset + 12. * v.h).rem_euclid(12.);
            v.l - c * (p - 3.).min(9. - p).clamp(-1., 1.)
        };
        Self {
            r: channel(0.),
            g: channel(8.),
            b: channel(4.),
            a: v.a,
        }
    }
}
impl From<Rgba> for Hsla {
    fn from(v: Rgba) -> Self {
        let Rgba { r, g, b, a } = v;
        let top = r.max(g).max(b);
        let bottom = r.min(g).min(b);
        let l = (top + bottom) * 0.5;
        let span = top - bottom;
        if span == 0. {
            return hsla(0., 0., l, a);
        }
        let hue = if top == r {
            (g - b) / span
        } else if top == g {
            2. + (b - r) / span
        } else {
            4. + (r - g) / span
        };
        hsla(hue.rem_euclid(6.) / 6., span / (2. * l.min(1. - l)), l, a)
    }
}
impl From<Rgba> for u32 {
    fn from(v: Rgba) -> Self {
        Self::from_be_bytes([v.r, v.g, v.b, v.a].map(|x| (x * 255.).round() as u8))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub color: Hsla,
    pub offset: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Background {
    Solid(Hsla),
    Linear {
        degrees: f32,
        start: Stop,
        end: Stop,
    },
    Field {
        ink: Hsla,
        pitch: f32,
    },
    Dots {
        ink: Hsla,
        top: f32,
        bottom: f32,
        pitch: f32,
    },
}
impl Default for Background {
    fn default() -> Self {
        Self::Solid(transparent_black())
    }
}
impl From<Hsla> for Background {
    fn from(c: Hsla) -> Self {
        Self::Solid(c)
    }
}
impl From<Rgba> for Background {
    fn from(c: Rgba) -> Self {
        Self::Solid(c.into())
    }
}
pub fn linear_color_stop(color: impl Into<Hsla>, offset: f32) -> Stop {
    Stop {
        color: color.into(),
        offset,
    }
}
pub fn linear_gradient(degrees: f32, start: Stop, end: Stop) -> Background {
    Background::Linear {
        degrees,
        start,
        end,
    }
}
pub fn vertical_dither(ink: Hsla, top: f32, bottom: f32, pitch: f32) -> Background {
    Background::Dots {
        ink,
        top,
        bottom,
        pitch,
    }
}
pub fn dither(ink: Hsla, weight: f32, pitch: f32) -> Background {
    vertical_dither(ink, weight, weight, pitch)
}

impl Background {
    #[cfg(feature = "test-support")]
    pub fn as_solid(&self) -> Option<Hsla> {
        if let Self::Solid(c) = self {
            Some(*c)
        } else {
            None
        }
    }
}
