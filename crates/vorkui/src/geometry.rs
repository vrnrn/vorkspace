//! Logical points are used throughout the view tree. Only the last stage of
//! painting uses fractions of backing pixels or integer texture dimensions.
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
#[repr(transparent)]
pub struct Pixels(pub f32);

#[inline]
pub const fn px(value: f32) -> Pixels {
    Pixels(value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
#[repr(transparent)]
pub struct DevicePixels(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
#[repr(transparent)]
pub struct ScaledPixels(pub f32);

macro_rules! metric {
    ($unit:ident, $field:ty) => {
        impl From<$field> for $unit {
            fn from(x: $field) -> Self {
                Self(x)
            }
        }
        impl From<$unit> for $field {
            fn from(x: $unit) -> Self {
                x.0
            }
        }
        impl Add for $unit {
            type Output = Self;
            fn add(self, b: Self) -> Self {
                Self(self.0 + b.0)
            }
        }
        impl Sub for $unit {
            type Output = Self;
            fn sub(self, b: Self) -> Self {
                Self(self.0 - b.0)
            }
        }
        impl Neg for $unit {
            type Output = Self;
            fn neg(self) -> Self {
                Self(-self.0)
            }
        }
        impl AddAssign for $unit {
            fn add_assign(&mut self, b: Self) {
                self.0 += b.0
            }
        }
        impl SubAssign for $unit {
            fn sub_assign(&mut self, b: Self) {
                self.0 -= b.0
            }
        }
        impl MulAssign<$field> for $unit {
            fn mul_assign(&mut self, n: $field) {
                self.0 *= n
            }
        }
        impl DivAssign<$field> for $unit {
            fn div_assign(&mut self, n: $field) {
                self.0 /= n
            }
        }
        impl Mul<$field> for $unit {
            type Output = Self;
            fn mul(self, n: $field) -> Self {
                Self(self.0 * n)
            }
        }
        impl Mul<$unit> for $field {
            type Output = $unit;
            fn mul(self, v: $unit) -> $unit {
                v * self
            }
        }
        impl Div<$unit> for $unit {
            type Output = $field;
            fn div(self, rhs: Self) -> $field {
                self.0 / rhs.0
            }
        }
        impl Div<$field> for $unit {
            type Output = Self;
            fn div(self, n: $field) -> Self {
                Self(self.0 / n)
            }
        }
    };
}
metric!(Pixels, f32);
metric!(ScaledPixels, f32);
metric!(DevicePixels, i32);

impl Point<Pixels> {
    pub fn magnitude(self) -> f32 {
        self.x.0.hypot(self.y.0)
    }
}
impl Pixels {
    pub fn to_f64(self) -> f64 {
        f64::from(self.0)
    }
    pub const fn as_f32(self) -> f32 {
        self.0
    }
    pub fn min(self, b: Self) -> Self {
        px(self.0.min(b.0))
    }
    pub fn max(self, b: Self) -> Self {
        px(self.0.max(b.0))
    }
    pub fn clamp(self, a: Self, b: Self) -> Self {
        px(self.0.clamp(a.0, b.0))
    }
    pub fn abs(self) -> Self {
        px(self.0.abs())
    }
    pub fn ceil(self) -> Self {
        px(self.0.ceil())
    }
    pub fn round(self) -> Self {
        px(self.0.round())
    }
    pub fn scale(self, scale: f32) -> ScaledPixels {
        ScaledPixels(self.0 * scale)
    }
}

impl From<Pixels> for f64 {
    fn from(x: Pixels) -> Self {
        x.0.into()
    }
}
impl From<DevicePixels> for u32 {
    fn from(v: DevicePixels) -> Self {
        v.0.max(0) as u32
    }
}
impl From<DevicePixels> for f32 {
    fn from(v: DevicePixels) -> Self {
        v.0 as f32
    }
}

macro_rules! record {
    ($name:ident, $($axis:ident),+) => {
        #[repr(C)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
        pub struct $name<T> {
            $(pub $axis: T),+
        }
        impl<T> $name<T> {
            pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> $name<U> {
                $name { $($axis: f(self.$axis)),+ }
            }
        }
        impl<T: Copy> $name<T> {
            pub const fn all(value: T) -> Self {
                Self { $($axis: value),+ }
            }
        }
        impl<T: Add<Output = T>> Add for $name<T> {
            type Output = Self;
            fn add(self, other: Self) -> Self {
                Self { $($axis: self.$axis + other.$axis),+ }
            }
        }
        impl<T: Sub<Output = T>> Sub for $name<T> {
            type Output = Self;
            fn sub(self, other: Self) -> Self {
                Self { $($axis: self.$axis - other.$axis),+ }
            }
        }
        impl<T: AddAssign> AddAssign for $name<T> {
            fn add_assign(&mut self, other: Self) {
                $(self.$axis += other.$axis;)+
            }
        }
        impl<T: SubAssign> SubAssign for $name<T> {
            fn sub_assign(&mut self, other: Self) {
                $(self.$axis -= other.$axis;)+
            }
        }
        impl<T: Neg<Output = T>> Neg for $name<T> {
            type Output = Self;
            fn neg(self) -> Self { self.map(Neg::neg) }
        }
        impl<T: Mul<f32, Output = T>> Mul<f32> for $name<T> {
            type Output = Self;
            fn mul(self, n: f32) -> Self { self.map(|x| x * n) }
        }
        impl<T: Div<f32, Output = T>> Div<f32> for $name<T> {
            type Output = Self;
            fn div(self, n: f32) -> Self { self.map(|x| x / n) }
        }
        impl $name<Pixels> {
            pub fn scale(self, n: f32) -> $name<ScaledPixels> {
                self.map(|x| x.scale(n))
            }
        }
    };
}

record!(Point, x, y);
record!(Size, width, height);
record!(Edges, top, right, bottom, left);
record!(Corners, top_left, top_right, bottom_right, bottom_left);

pub const fn point<T>(x: T, y: T) -> Point<T> {
    Point { x, y }
}
pub const fn size<T>(width: T, height: T) -> Size<T> {
    Size { width, height }
}
impl<T> Point<T> {
    pub const fn new(x: T, y: T) -> Self {
        point(x, y)
    }
}
impl<T> From<Size<T>> for Point<T> {
    fn from(s: Size<T>) -> Self {
        point(s.width, s.height)
    }
}
impl<T> From<Point<T>> for Size<T> {
    fn from(p: Point<T>) -> Self {
        size(p.x, p.y)
    }
}
impl From<Pixels> for Corners<Pixels> {
    fn from(x: Pixels) -> Self {
        Self::all(x)
    }
}
impl From<Pixels> for Edges<Pixels> {
    fn from(x: Pixels) -> Self {
        Self::all(x)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Bounds<T> {
    pub origin: Point<T>,
    pub size: Size<T>,
}
impl<T> Bounds<T> {
    pub const fn new(origin: Point<T>, size: Size<T>) -> Self {
        Self { origin, size }
    }
    pub fn map<R>(self, mut f: impl FnMut(T) -> R) -> Bounds<R> {
        Bounds::new(self.origin.map(&mut f), self.size.map(f))
    }
}
impl<T: Copy + Add<Output = T>> Bounds<T> {
    pub fn left(&self) -> T {
        self.origin.x
    }
    pub fn top(&self) -> T {
        self.origin.y
    }
    pub fn right(&self) -> T {
        self.origin.x + self.size.width
    }
    pub fn bottom(&self) -> T {
        self.origin.y + self.size.height
    }
}
impl<T: Copy + Add<Output = T> + PartialOrd> Bounds<T> {
    pub fn contains(&self, p: &Point<T>) -> bool {
        self.left() <= p.x && p.x < self.right() && self.top() <= p.y && p.y < self.bottom()
    }
    pub fn intersects(&self, b: &Self) -> bool {
        self.left() < b.right()
            && b.left() < self.right()
            && self.top() < b.bottom()
            && b.top() < self.bottom()
    }
}
impl<T: Copy + Add<Output = T> + Div<f32, Output = T>> Bounds<T> {
    pub fn center(&self) -> Point<T> {
        self.origin + point(self.size.width / 2., self.size.height / 2.)
    }
}
impl<T: Add<Output = T>> Add<Point<T>> for Bounds<T> {
    type Output = Self;
    fn add(self, p: Point<T>) -> Self {
        Self::new(self.origin + p, self.size)
    }
}
impl Bounds<Pixels> {
    pub fn scale(self, n: f32) -> Bounds<ScaledPixels> {
        self.map(|x| x.scale(n))
    }
    pub fn is_empty(&self) -> bool {
        self.size.width.0 <= 0. || self.size.height.0 <= 0.
    }
    pub fn intersect(&self, b: &Self) -> Self {
        let x = self.left().max(b.left());
        let y = self.top().max(b.top());
        Self::new(
            point(x, y),
            size(
                (self.right().min(b.right()) - x).max(px(0.)),
                (self.bottom().min(b.bottom()) - y).max(px(0.)),
            ),
        )
    }
    pub fn union(&self, b: &Self) -> Self {
        let x = self.left().min(b.left());
        let y = self.top().min(b.top());
        Self::new(
            point(x, y),
            size(
                self.right().max(b.right()) - x,
                self.bottom().max(b.bottom()) - y,
            ),
        )
    }
    pub fn inset(self, by: Pixels) -> Self {
        Self::new(self.origin + Point::all(by), self.size - Size::all(by * 2.))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ContentMask<T> {
    pub bounds: Bounds<T>,
}

impl std::iter::Sum for Pixels {
    fn sum<I: Iterator<Item = Self>>(i: I) -> Self {
        px(i.map(|p| p.0).sum())
    }
}
impl Mul<usize> for Pixels {
    type Output = Self;
    fn mul(self, n: usize) -> Self {
        self * n as f32
    }
}
