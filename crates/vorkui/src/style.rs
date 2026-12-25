//! Style rules shared by containers, painted controls and text. Taffy owns
//! geometry. Only the typographic subset cascades to descendants.
use crate::*;
use taffy::{
    AlignItems, FlexDirection, FlexWrap, JustifyContent, Overflow,
    style::{Dimension, LengthPercentage, LengthPercentageAuto},
};
pub use taffy::{Display, Position as CssPosition, Style};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Relative(pub f32);
pub const fn relative(fraction: f32) -> Relative {
    Relative(fraction)
}

macro_rules! dimension {
    ($($axis:ty),*) => {$(
        impl From<Pixels> for $axis{fn from(p:Pixels)->Self{Self::length(p.0)}}
        impl From<Relative> for $axis{fn from(p:Relative)->Self{Self::percent(p.0)}}
    )*};
}
dimension!(Dimension, LengthPercentage, LengthPercentageAuto);
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AvailableSpace {
    Definite(Pixels),
    MinContent,
    MaxContent,
}
impl From<AvailableSpace> for taffy::AvailableSpace {
    fn from(v: AvailableSpace) -> Self {
        match v {
            AvailableSpace::MinContent => Self::MinContent,
            AvailableSpace::MaxContent => Self::MaxContent,
            AvailableSpace::Definite(p) => Self::Definite(p.0),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BoxShadow {
    pub offset: Point<Pixels>,
    pub blur_radius: Pixels,
    pub spread_radius: Pixels,
    pub color: Hsla,
}
impl BoxShadow {
    pub fn new(x: Pixels, y: Pixels, color: Hsla) -> Self {
        Self {
            offset: point(x, y),
            color,
            ..Default::default()
        }
    }
    pub fn blur_radius(mut self, blur: Pixels) -> Self {
        self.blur_radius = blur;
        self
    }
    pub fn spread_radius(mut self, spread: Pixels) -> Self {
        self.spread_radius = spread;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Truncate {
    #[default]
    None,
    Tail,
    Head,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct TypeRules {
    family: Option<SharedString>,
    weight: Option<FontWeight>,
    italic: Option<FontStyle>,
    features: Option<FontFeatures>,
    color: Option<Hsla>,
    size: Option<Pixels>,
    leading: Option<LineHeight>,
    align: Option<TextAlign>,
    underline: bool,
    strike: bool,
    nowrap: bool,
    ellipsis: Option<Truncate>,
    clamp: Option<usize>,
}
impl TypeRules {
    pub(crate) fn cascade(&self, base: &TextStyle) -> TextStyle {
        let mut s = base.clone();
        if let Some(v) = &self.family {
            s.font_family = v.clone()
        }
        if let Some(v) = self.weight {
            s.font_weight = v
        }
        if let Some(v) = self.italic {
            s.font_style = v
        }
        if let Some(v) = &self.features {
            s.font_features = v.clone()
        }
        if let Some(v) = self.color {
            s.color = v
        }
        if let Some(v) = self.size {
            s.font_size = v.into()
        }
        if let Some(v) = self.leading {
            s.line_height = v
        }
        if let Some(v) = self.align {
            s.text_align = v
        }
        if let Some(v) = self.ellipsis {
            s.truncate = v
        }
        if let Some(v) = self.clamp {
            s.line_clamp = Some(v)
        }
        s.nowrap |= self.nowrap;
        if self.underline {
            s.underline = Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            })
        }
        if self.strike {
            s.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                ..Default::default()
            })
        }
        s
    }
}

#[derive(Clone, Debug)]
pub struct StyleRefinement {
    pub(crate) layout: Style,
    pub(crate) text: TypeRules,
    pub(crate) fill: Option<Background>,
    pub(crate) radius: Corners<Pixels>,
    pub(crate) stroke: Hsla,
    pub(crate) widths: Edges<Pixels>,
    pub(crate) opacity: f32,
    pub(crate) shadow: Vec<BoxShadow>,
    pub(crate) visible: bool,
    pub(crate) cursor: Option<CursorStyle>,
}
impl Default for StyleRefinement {
    fn default() -> Self {
        Self {
            layout: Style {
                display: Display::Block,
                ..Default::default()
            },
            text: TypeRules::default(),
            fill: None,
            radius: Default::default(),
            stroke: transparent_black(),
            widths: Default::default(),
            opacity: 1.,
            shadow: Vec::new(),
            visible: true,
            cursor: None,
        }
    }
}
impl Styled for StyleRefinement {
    fn style(&mut self) -> &mut Self {
        self
    }
}
pub trait Fluent: Sized {
    fn map<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
    fn when(self, enabled: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if enabled { f(self) } else { self }
    }
    fn when_some<T>(self, value: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(v) = value {
            f(self, v)
        } else {
            self
        }
    }
}
impl<T: Styled> Fluent for T {}

macro_rules! layout {
    ($($name:ident: $($key:ident).+ = $rhs:expr);* $(;)?) => {
        $(
            fn $name(mut self) -> Self {
                self.style().layout.$($key).+ = $rhs;
                self
            }
        )*
    };
}

macro_rules! set {
    ($($name:ident: $ty:ty => $($key:ident).+);* $(;)?) => {
        $(
            fn $name(mut self, value: impl Into<$ty>) -> Self {
                self.style().layout.$($key).+ = value.into();
                self
            }
        )*
    };
}

macro_rules! scale {
    ($($method:ident: $($name:ident $val:literal),+);* $(;)?) => {
        $($(
            fn $name(self) -> Self {
                self.$method(px($val * 4.))
            }
        )+)*
    };
}

pub trait Styled: Sized {
    fn style(&mut self) -> &mut StyleRefinement;
    layout! {
        flex: display = Display::Flex;
        grid: display = Display::Grid;
        flex_row: flex_direction = FlexDirection::Row;
        flex_col: flex_direction = FlexDirection::Column;
        flex_wrap: flex_wrap = FlexWrap::Wrap;
        flex_shrink_0: flex_shrink = 0.;
        flex_shrink_1: flex_shrink = 1.;
        items_start: align_items = Some(AlignItems::FLEX_START);
        items_center: align_items = Some(AlignItems::CENTER);
        items_end: align_items = Some(AlignItems::FLEX_END);
        items_baseline: align_items = Some(AlignItems::BASELINE);
        self_center: align_self = Some(AlignItems::CENTER);
        justify_start: justify_content = Some(JustifyContent::FLEX_START);
        justify_end: justify_content = Some(JustifyContent::FLEX_END);
        justify_center: justify_content = Some(JustifyContent::CENTER);
        justify_between: justify_content = Some(JustifyContent::SPACE_BETWEEN);
        absolute: position = CssPosition::Absolute;
        relative: position = CssPosition::Relative;
        overflow_x_scroll: overflow.x = Overflow::Scroll;
        overflow_y_scroll: overflow.y = Overflow::Scroll;
        ml_auto: margin.left = LengthPercentageAuto::auto();
    }
    set! {
        w: Dimension => size.width;
        h: Dimension => size.height;
        min_w: Dimension => min_size.width;
        min_h: Dimension => min_size.height;
        max_w: Dimension => max_size.width;
        max_h: Dimension => max_size.height;
        flex_basis: Dimension => flex_basis;
        gap_y: LengthPercentage => gap.height;
        pt: LengthPercentage => padding.top;
        pr: LengthPercentage => padding.right;
        pb: LengthPercentage => padding.bottom;
        pl: LengthPercentage => padding.left;
        mt: LengthPercentageAuto => margin.top;
        mr: LengthPercentageAuto => margin.right;
        mb: LengthPercentageAuto => margin.bottom;
        ml: LengthPercentageAuto => margin.left;
        left: LengthPercentageAuto => inset.left;
        right: LengthPercentageAuto => inset.right;
        top: LengthPercentageAuto => inset.top;
        bottom: LengthPercentageAuto => inset.bottom;
    }
    fn flex_grow(mut self, n: f32) -> Self {
        self.style().layout.flex_grow = n;
        self
    }
    fn flex_shrink(mut self, n: f32) -> Self {
        self.style().layout.flex_shrink = n;
        self
    }
    fn aspect_ratio(mut self, r: f32) -> Self {
        self.style().layout.aspect_ratio = Some(r);
        self
    }
    fn aspect_square(self) -> Self {
        self.aspect_ratio(1.)
    }
    fn grid_cols(mut self, cols: u16) -> Self {
        self.style().layout.grid_template_columns =
            (0..cols).map(|_| taffy::prelude::flex(1.)).collect();
        self
    }
    fn flex_1(self) -> Self {
        self.flex_grow(1.).flex_shrink(1.).flex_basis(relative(0.))
    }
    fn flex_none(self) -> Self {
        self.flex_grow(0.)
            .flex_shrink_0()
            .flex_basis(Dimension::auto())
    }
    fn overflow_hidden(mut self) -> Self {
        self.style().layout.overflow = taffy::Point {
            x: Overflow::Hidden,
            y: Overflow::Hidden,
        };
        self
    }
    fn overflow_scroll(self) -> Self {
        self.overflow_x_scroll().overflow_y_scroll()
    }
    fn size(self, v: impl Into<Dimension> + Copy) -> Self {
        self.w(v).h(v)
    }
    fn size_full(self) -> Self {
        self.size(relative(1.))
    }
    fn w_full(self) -> Self {
        self.w(relative(1.))
    }
    fn h_full(self) -> Self {
        self.h(relative(1.))
    }
    fn min_w_full(self) -> Self {
        self.min_w(relative(1.))
    }
    fn max_w_full(self) -> Self {
        self.max_w(relative(1.))
    }
    fn max_h_full(self) -> Self {
        self.max_h(relative(1.))
    }
    fn top_full(self) -> Self {
        self.top(relative(1.))
    }
    fn w_1_2(self) -> Self {
        self.w(relative(0.5))
    }
    fn h_1_2(self) -> Self {
        self.h(relative(0.5))
    }
    fn h_px(self) -> Self {
        self.h(px(1.))
    }
    fn gap_px(self) -> Self {
        self.gap(px(1.))
    }
    fn inset(self, v: impl Into<LengthPercentageAuto> + Copy) -> Self {
        self.top(v).right(v).bottom(v).left(v)
    }
    fn inset_0(self) -> Self {
        self.inset(px(0.))
    }
    fn px(self, p: Pixels) -> Self {
        self.pl(p).pr(p)
    }
    fn py(self, p: Pixels) -> Self {
        self.pt(p).pb(p)
    }
    fn p(self, p: Pixels) -> Self {
        self.px(p).py(p)
    }
    fn mx(self, m: impl Into<LengthPercentageAuto> + Copy) -> Self {
        self.ml(m).mr(m)
    }
    fn my(self, m: impl Into<LengthPercentageAuto> + Copy) -> Self {
        self.mt(m).mb(m)
    }
    fn mx_auto(self) -> Self {
        self.mx(LengthPercentageAuto::auto())
    }
    fn m(self, m: Pixels) -> Self {
        self.mx(m).my(m)
    }
    fn gap(mut self, p: Pixels) -> Self {
        self.style().layout.gap = taffy::Size {
            width: p.into(),
            height: p.into(),
        };
        self
    }
    scale! {
        w: w_0 0., w_4 4.;
        h: h_0 0., h_6 6., h_7 7., h_8 8., h_12 12.;
        size: size_4 4., size_6 6., size_7 7., size_16 16.;
        min_w: min_w_0 0.;
        min_h: min_h_0 0.;
        top: top_0 0., top_1 1., top_1p5 1.5, top_3 3.;
        left: left_0 0., left_1 1., left_2 2.;
        right: right_0 0., right_1 1., right_3 3.;
        bottom: bottom_0 0., bottom_2 2., bottom_3 3.;
        gap: gap_0p5 0.5, gap_1 1., gap_1p5 1.5, gap_2 2., gap_2p5 2.5, gap_3 3., gap_4 4.,
            gap_5 5., gap_6 6.;
        p: p_0 0., p_1 1., p_1p5 1.5, p_2 2., p_3 3., p_4 4., p_5 5., p_6 6.;
        px: px_0 0., px_1 1., px_1p5 1.5, px_2 2., px_2p5 2.5, px_3 3., px_4 4., px_5 5.,
            px_6 6., px_8 8.;
        py: py_0 0., py_0p5 0.5, py_1 1., py_1p5 1.5, py_2 2., py_2p5 2.5, py_3 3., py_4 4.,
            py_5 5., py_6 6., py_8 8., py_10 10., py_12 12.;
        pl: pl_1 1., pl_2 2., pl_3 3., pl_4 4., pl_10 10.;
        pr: pr_1 1., pr_1p5 1.5, pr_2 2., pr_3 3., pr_4 4., pr_7 7.;
        pt: pt_1 1., pt_1p5 1.5, pt_2 2., pt_3 3., pt_4 4., pt_6 6., pt_7 7., pt_8 8.;
        pb: pb_1 1., pb_1p5 1.5, pb_2 2., pb_3 3., pb_4 4., pb_5 5., pb_6 6., pb_16 16.;
        mt: mt_1 1., mt_1p5 1.5, mt_2 2., mt_3 3., mt_4 4., mt_5 5., mt_6 6.;
        ml: ml_1 1.;
        mr: mr_1 1., mr_2 2.;
        mb: mb_1 1., mb_2 2., mb_3 3., mb_4 4., mb_6 6.;
        mx: mx_2 2., mx_3 3.;
        my: my_1 1.;
    }

    fn bg(mut self, fill: impl Into<Background>) -> Self {
        self.style().fill = Some(fill.into());
        self
    }
    fn border_color(mut self, ink: impl Into<Hsla>) -> Self {
        self.style().stroke = ink.into();
        self
    }
    fn border_widths(mut self, edges: Edges<Pixels>) -> Self {
        let s = self.style();
        s.widths = edges;
        s.layout.border = taffy::Rect {
            top: edges.top.into(),
            right: edges.right.into(),
            bottom: edges.bottom.into(),
            left: edges.left.into(),
        };
        self
    }
    fn border_0(self) -> Self {
        self.border_widths(Edges::default())
    }
    fn border_1(self) -> Self {
        self.border_widths(Edges::all(px(1.)))
    }
    fn border_2(self) -> Self {
        self.border_widths(Edges::all(px(2.)))
    }
    fn border_l(mut self, p: Pixels) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges { left: p, ..e })
    }
    fn border_l_1(self) -> Self {
        self.border_l(px(1.))
    }
    fn border_l_2(self) -> Self {
        self.border_l(px(2.))
    }
    fn border_l_4(self) -> Self {
        self.border_l(px(4.))
    }
    fn border_t_1(mut self) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges { top: px(1.), ..e })
    }
    fn border_r_1(mut self) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges { right: px(1.), ..e })
    }
    fn border_x_1(self) -> Self {
        self.border_l_1().border_r_1()
    }
    fn border_b_0(mut self) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges {
            bottom: px(0.),
            ..e
        })
    }
    fn border_b_1(mut self) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges {
            bottom: px(1.),
            ..e
        })
    }
    fn border_b_2(mut self) -> Self {
        let e = self.style().widths;
        self.border_widths(Edges {
            bottom: px(2.),
            ..e
        })
    }
    fn rounded(mut self, p: Pixels) -> Self {
        self.style().radius = Corners::all(p);
        self
    }
    fn rounded_t(mut self, p: Pixels) -> Self {
        let c = &mut self.style().radius;
        c.top_left = p;
        c.top_right = p;
        self
    }
    fn rounded_b(mut self, p: Pixels) -> Self {
        let c = &mut self.style().radius;
        c.bottom_left = p;
        c.bottom_right = p;
        self
    }
    fn rounded_tl(mut self, p: Pixels) -> Self {
        self.style().radius.top_left = p;
        self
    }
    fn rounded_bl(mut self, p: Pixels) -> Self {
        self.style().radius.bottom_left = p;
        self
    }
    fn rounded_l(mut self, p: Pixels) -> Self {
        let c = &mut self.style().radius;
        c.top_left = p;
        c.bottom_left = p;
        self
    }
    fn rounded_r(mut self, p: Pixels) -> Self {
        let c = &mut self.style().radius;
        c.top_right = p;
        c.bottom_right = p;
        self
    }
    fn rounded_lg(self) -> Self {
        self.rounded(px(8.))
    }
    fn rounded_2xl(self) -> Self {
        self.rounded(px(16.))
    }
    fn rounded_t_xl(self) -> Self {
        self.rounded_t(px(12.))
    }
    fn rounded_b_xl(self) -> Self {
        self.rounded_b(px(12.))
    }
    fn rounded_full(self) -> Self {
        self.rounded(px(1e4))
    }
    fn shadow(mut self, v: Vec<BoxShadow>) -> Self {
        self.style().shadow = v;
        self
    }
    fn shadow_md(self) -> Self {
        self.shadow(vec![
            BoxShadow::new(px(0.), px(4.), black().opacity(0.1))
                .blur_radius(px(6.))
                .spread_radius(px(-1.)),
            BoxShadow::new(px(0.), px(2.), black().opacity(0.1))
                .blur_radius(px(4.))
                .spread_radius(px(-2.)),
        ])
    }
    fn shadow_lg(self) -> Self {
        self.shadow(vec![
            BoxShadow::new(px(0.), px(10.), black().opacity(0.1))
                .blur_radius(px(15.))
                .spread_radius(px(-3.)),
            BoxShadow::new(px(0.), px(4.), black().opacity(0.1))
                .blur_radius(px(6.))
                .spread_radius(px(-4.)),
        ])
    }
    fn shadow_xl(self) -> Self {
        self.shadow(vec![
            BoxShadow::new(px(0.), px(20.), black().opacity(0.1))
                .blur_radius(px(25.))
                .spread_radius(px(-5.)),
            BoxShadow::new(px(0.), px(8.), black().opacity(0.1))
                .blur_radius(px(10.))
                .spread_radius(px(-6.)),
        ])
    }
    fn opacity(mut self, opacity: f32) -> Self {
        self.style().opacity = opacity.clamp(0., 1.);
        self
    }
    fn invisible(mut self) -> Self {
        self.style().visible = false;
        self
    }
    fn visible(mut self) -> Self {
        self.style().visible = true;
        self
    }
    fn cursor(mut self, c: CursorStyle) -> Self {
        self.style().cursor = Some(c);
        self
    }
    fn cursor_pointer(self) -> Self {
        self.cursor(CursorStyle::PointingHand)
    }
    fn cursor_default(self) -> Self {
        self.cursor(CursorStyle::Arrow)
    }
    fn text_color(mut self, c: impl Into<Hsla>) -> Self {
        self.style().text.color = Some(c.into());
        self
    }
    fn text_size(mut self, p: Pixels) -> Self {
        self.style().text.size = Some(p);
        self
    }
    fn text_align(mut self, a: TextAlign) -> Self {
        self.style().text.align = Some(a);
        self
    }
    fn text_center(self) -> Self {
        self.text_align(TextAlign::Center)
    }
    fn text_right(self) -> Self {
        self.text_align(TextAlign::Right)
    }
    fn font_family(mut self, family: impl Into<SharedString>) -> Self {
        self.style().text.family = Some(family.into());
        self
    }
    fn font_features(mut self, features: FontFeatures) -> Self {
        self.style().text.features = Some(features);
        self
    }
    fn font_weight(mut self, weight: FontWeight) -> Self {
        self.style().text.weight = Some(weight);
        self
    }
    fn font(mut self, font: Font) -> Self {
        let t = &mut self.style().text;
        t.family = Some(font.family);
        t.features = Some(font.features);
        t.weight = Some(font.weight);
        t.italic = Some(font.style);
        self
    }
    fn line_height(mut self, h: impl Into<LineHeight>) -> Self {
        self.style().text.leading = Some(h.into());
        self
    }
    fn italic(mut self) -> Self {
        self.style().text.italic = Some(FontStyle::Italic);
        self
    }
    fn underline(mut self) -> Self {
        self.style().text.underline = true;
        self
    }
    fn line_through(mut self) -> Self {
        self.style().text.strike = true;
        self
    }
    fn line_clamp(mut self, n: usize) -> Self {
        self.style().text.clamp = Some(n);
        self
    }
    fn whitespace_nowrap(mut self) -> Self {
        self.style().text.nowrap = true;
        self
    }
    fn text_ellipsis(mut self) -> Self {
        self.style().text.ellipsis = Some(Truncate::Tail);
        self
    }
    fn text_ellipsis_start(mut self) -> Self {
        self.style().text.ellipsis = Some(Truncate::Head);
        self
    }
    fn truncate(self) -> Self {
        self.overflow_hidden().whitespace_nowrap().text_ellipsis()
    }
}
