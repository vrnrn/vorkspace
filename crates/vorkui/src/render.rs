//! The only GPU boundary. Geometry stays in paint order. Consecutive
//! primitives sharing a texture use a single instanced draw.
use crate::paint::Primitive;
use crate::*;
use anyhow::{Result, anyhow, ensure};
use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::Arc,
};
mod atlas;
use atlas::Atlas;

pub fn backdrop_blur(radius: f32) -> Effect {
    Effect::Blur(radius)
}
pub fn edge_fade(begin: bool, top: f32, bottom: f32) -> Effect {
    Effect::EdgeFade { begin, top, bottom }
}
pub fn horizontal_fade(begin: bool, width: f32) -> Effect {
    Effect::HorizontalFade { begin, width }
}
pub fn radial_cutout(begin: bool, inner: f32) -> Effect {
    Effect::Radial { begin, inner }
}
pub fn background_mask(begin: bool, empty: bool, haze: bool, opacity: f32) -> Effect {
    Effect::Artwork {
        begin,
        empty,
        haze,
        opacity,
    }
}

#[repr(C, align(16))]
#[derive(Default)]
struct VKItem {
    rect: [f32; 4],
    clip: [f32; 4],
    radii: [f32; 4],
    edges: [f32; 4],
    ink: [f32; 4],
    end: [f32; 4],
    stroke: [f32; 4],
    ramp: [f32; 4],
    uv: [f32; 4],
    inner: [f32; 4],
    extra: [f32; 4],
    tags: [u32; 4],
}
const _: () = assert!(size_of::<VKItem>() == 192);
#[repr(C)]
struct VKBatch {
    texture: *mut c_void,
    first: u32,
    count: u32,
}
unsafe extern "C" {
    fn vk_renderer(library: *const u8, length: usize, layer: *mut c_void) -> *mut c_void;
    fn vk_release_object(ptr: *mut c_void);
    fn vk_texture(renderer: *mut c_void, w: u32, h: u32, color: bool) -> *mut c_void;
    fn vk_upload(tex: *mut c_void, x: u32, y: u32, w: u32, h: u32, data: *const u8, stride: usize);
    fn vk_render(
        renderer: *mut c_void,
        w: u32,
        h: u32,
        items: *const VKItem,
        n: usize,
        batches: *const VKBatch,
        m: usize,
        out: *mut u8,
    ) -> bool;
}
struct Resource(NonNull<c_void>);
impl Resource {
    fn new(raw: *mut c_void) -> Result<Self> {
        Ok(Self(NonNull::new(raw).ok_or_else(|| {
            anyhow!("failed to allocate Metal resource")
        })?))
    }
}
impl Drop for Resource {
    fn drop(&mut self) {
        unsafe {
            vk_release_object(self.0.as_ptr());
        }
    }
}
fn rect(b: Bounds<ScaledPixels>) -> [f32; 4] {
    [b.left().0, b.top().0, b.size.width.0, b.size.height.0]
}
fn corners(c: Corners<ScaledPixels>) -> [f32; 4] {
    [
        c.top_left.0,
        c.top_right.0,
        c.bottom_right.0,
        c.bottom_left.0,
    ]
}
fn ink(c: Hsla) -> [f32; 4] {
    let Rgba { r, g, b, a } = c.to_rgb();
    [r, g, b, a]
}
fn group(begin: bool, kind: u32) -> u32 {
    kind + if begin { 10 } else { 20 }
}
impl VKItem {
    fn material(&mut self, bg: Background) {
        match bg {
            Background::Solid(c) => self.ink = ink(c),
            Background::Linear {
                degrees,
                start,
                end,
            } => {
                let (x, y) = degrees.to_radians().sin_cos();
                self.tags[1] = 1;
                self.ink = ink(start.color);
                self.end = ink(end.color);
                self.ramp = [x, -y, start.offset, end.offset];
            }
            Background::Dots {
                ink: c,
                top,
                bottom,
                pitch,
            } => {
                self.tags[1] = 2;
                self.ink = ink(c);
                self.ramp = [pitch, top, bottom, 0.];
            }
            Background::Field { ink: c, pitch } => {
                self.tags[1] = 3;
                self.ink = ink(c);
                self.ramp = [pitch, 0., 0., 0.];
            }
        }
    }
    fn quad(&mut self, q: &Quad) {
        self.rect = rect(q.bounds);
        self.clip = rect(q.content_mask.bounds);
        self.radii = corners(q.corner_radii);
        let e = q.border_widths;
        self.edges = [e.top.0, e.right.0, e.bottom.0, e.left.0];
        self.stroke = ink(q.border_color);
        self.material(q.background);
        match q.effect {
            Effect::None => {}
            Effect::Blur(radius) => {
                self.tags[2] = 1;
                // Each texel in a frosted backdrop averages one even-sized
                // tile. A 24pt blur on Retina needs 1/576 of a full copy.
                self.extra[0] = (radius * 0.25).round().clamp(1., 12.) * 2.;
            }
            Effect::DistortedGlass { spacing } => {
                self.tags[2] = 2;
                self.extra[0] = spacing;
            }
            Effect::EdgeFade { begin, top, bottom } => {
                self.tags[2] = group(begin, 0);
                self.extra = [top, bottom, 0., 0.];
            }
            Effect::HorizontalFade { begin, width } => {
                self.tags[2] = group(begin, 1);
                self.extra[1] = width;
            }
            Effect::Radial { begin, inner } => {
                self.tags[2] = group(begin, 2);
                self.extra[0] = inner;
            }
            Effect::Artwork {
                begin,
                empty,
                haze,
                opacity,
            } => {
                self.tags[2] = group(begin, 3);
                self.extra = [empty as u8 as f32, haze as u8 as f32, opacity, 0.];
            }
        }
    }
}
pub struct Renderer {
    resource: Resource,
    fonts: Arc<MacText>,
    atlas: Atlas,
    records: Vec<VKItem>,
    groups: Vec<VKBatch>,
}
impl Renderer {
    pub(crate) fn new(layer: Option<NonNull<c_void>>, fonts: Arc<MacText>) -> Result<Self> {
        static LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/VorkUI.metallib"));
        let resource = Resource::new(unsafe {
            vk_renderer(
                LIBRARY.as_ptr(),
                LIBRARY.len(),
                layer.map_or(ptr::null_mut(), NonNull::as_ptr),
            )
        })?;
        let atlas = Atlas::new(resource.0);
        Ok(Self {
            resource,
            fonts,
            atlas,
            records: vec![],
            groups: vec![],
        })
    }
    pub(crate) fn release(&mut self, id: ImageId) {
        self.atlas.release(id);
    }
    fn collect(&mut self, commands: &[Primitive]) -> Result<()> {
        self.records.clear();
        self.groups.clear();
        self.atlas.start();
        let mut barrier = false;
        for primitive in commands {
            let mut item = VKItem::default();
            let mut texture = ptr::null_mut();
            match primitive {
                Primitive::Quad(quad) => item.quad(quad),
                Primitive::Shadow(s) => {
                    item.rect = rect(s.bounds);
                    item.clip = rect(s.content_mask.bounds);
                    item.radii = corners(s.corner_radii);
                    item.edges = corners(s.element_corner_radii);
                    item.inner = rect(s.element_bounds);
                    item.extra[0] = s.blur_radius.0;
                    item.ink = ink(s.color);
                    item.tags[0] = 5;
                }
                Primitive::Letter(g) => {
                    let n = SUBPIXEL_VARIANTS_X as i32;
                    let x = (g.origin.x.0 * n as f32).round() as i32;
                    let Some(tile) = self.atlas.glyph(&self.fonts, g, x.rem_euclid(n) as u8)?
                    else {
                        continue;
                    };
                    texture = tile.texture;
                    item.uv = tile.area;
                    item.rect = [
                        (x.div_euclid(n) + tile.offset[0]) as f32,
                        g.origin.y.0.round() + tile.offset[1] as f32,
                        tile.area[2],
                        tile.area[3],
                    ];
                    item.clip = rect(g.mask);
                    item.ink = ink(g.color);
                    item.tags[0] = if g.emoji { 4 } else { 1 };
                }
                Primitive::Sprite(s) => {
                    let tile = self.atlas.bitmap(s)?;
                    texture = tile.texture;
                    item.uv = tile.area;
                    item.rect = rect(s.dest);
                    item.clip = rect(s.mask);
                    item.inner = rect(s.clip);
                    item.radii = corners(s.radius);
                    item.ink = ink(s.tint.unwrap_or_else(white).opacity(s.opacity));
                    item.tags[0] = if s.tint.is_some() { 3 } else { 2 };
                    if s.turns != 0. {
                        let (sine, cosine) = (s.turns * std::f32::consts::TAU).sin_cos();
                        item.extra = [cosine, sine, 1., 0.];
                    }
                }
                Primitive::Path(d) => {
                    let Some(tile) = self.atlas.path(d)? else {
                        continue;
                    };
                    texture = tile.texture;
                    item.uv = tile.area;
                    item.rect = [
                        tile.offset[0] as f32,
                        tile.offset[1] as f32,
                        tile.area[2],
                        tile.area[3],
                    ];
                    item.clip = rect(d.clip);
                    item.tags[0] = 6;
                    item.material(d.color);
                }
            }
            let isolated = item.tags[2] != 0;
            if let Some(previous) = self.groups.last_mut()
                && !isolated
                && !barrier
                && (texture.is_null() || previous.texture.is_null() || previous.texture == texture)
            {
                if !texture.is_null() {
                    previous.texture = texture;
                }
                previous.count += 1;
            } else {
                self.groups.push(VKBatch {
                    texture,
                    first: self.records.len() as u32,
                    count: 1,
                });
            }
            barrier = isolated;
            self.records.push(item);
        }
        Ok(())
    }
    pub(crate) fn present(
        &mut self,
        scene: &[Primitive],
        extent: Size<DevicePixels>,
    ) -> Result<()> {
        self.submit(scene, extent, None)
    }
    fn submit(
        &mut self,
        scene: &[Primitive],
        extent: Size<DevicePixels>,
        output: Option<&mut [u8]>,
    ) -> Result<()> {
        let (w, h) = (extent.width.0, extent.height.0);
        ensure!(
            w > 0 && h > 0 && w <= 16384 && h <= 16384,
            "invalid surface size"
        );
        let collected = self.collect(scene);
        self.atlas.finish();
        collected?;
        let destination = if let Some(bytes) = output {
            ensure!(bytes.len() == (w * h * 4) as usize, "capture size mismatch");
            bytes.as_mut_ptr()
        } else {
            ptr::null_mut()
        };
        // Resource and atlas pages outlive this call. The command buffer
        // owns its dependencies after encoding and copies all record data.
        let ok = unsafe {
            vk_render(
                self.resource.0.as_ptr(),
                w as u32,
                h as u32,
                self.records.as_ptr(),
                self.records.len(),
                self.groups.as_ptr(),
                self.groups.len(),
                destination,
            )
        };
        ensure!(ok, "Metal did not present a frame");
        Ok(())
    }
}
#[cfg(feature = "test-support")]
#[derive(Default)]
pub struct Scene(Vec<Primitive>);
#[cfg(feature = "test-support")]
pub trait SceneElement {
    fn append(self, to: &mut Scene);
}
#[cfg(feature = "test-support")]
impl SceneElement for Quad {
    fn append(self, to: &mut Scene) {
        to.0.push(Primitive::Quad(self));
    }
}
#[cfg(feature = "test-support")]
impl SceneElement for Shadow {
    fn append(self, to: &mut Scene) {
        to.0.push(Primitive::Shadow(self));
    }
}
#[cfg(feature = "test-support")]
impl Scene {
    pub fn push(&mut self, draw: impl SceneElement) {
        draw.append(self)
    }
    pub fn add_path(&mut self, path: Path, color: Background, mask: Bounds<Pixels>) {
        self.0
            .push(Primitive::Path(path.scaled(1., color, mask.scale(1.))));
    }
}
#[cfg(feature = "test-support")]
impl Renderer {
    pub fn headless() -> Result<Self> {
        Self::new(None, Arc::new(MacText::new()))
    }
    pub fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<image::RgbaImage> {
        self.capture(&scene.0, size, false)
    }
    pub(crate) fn capture(
        &mut self,
        commands: &[Primitive],
        size: Size<DevicePixels>,
        opaque: bool,
    ) -> Result<image::RgbaImage> {
        let (width, height) = (size.width.0, size.height.0);
        ensure!(
            (1..=16384).contains(&width) && (1..=16384).contains(&height),
            "invalid image extent"
        );
        let mut rgba = image::RgbaImage::new(width as u32, height as u32);
        self.submit(commands, size, Some(&mut rgba))?;
        for pixel in rgba.as_flat_samples_mut().samples.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            // Window captures use the opaque black test backdrop. Isolated
            // Metal scenes expose their actual alpha for compositing tests.
            if opaque {
                pixel[3] = 255;
                continue;
            }
            let a = pixel[3];
            if (1..255).contains(&a) {
                for c in &mut pixel[..3] {
                    *c = ((*c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                }
            }
        }
        Ok(rgba)
    }
}
#[cfg(feature = "test-support")]
impl Window {
    pub fn has_image_sprite(&self, image: &RenderImage) -> bool {
        self.frame
            .scene
            .iter()
            .any(|p| matches!(p,Primitive::Sprite(s) if s.image.id==image.id))
    }
    pub fn has_image_atlas_entry(&self, image: &RenderImage) -> bool {
        self.renderer.as_ref().map_or_else(
            || self.has_image_sprite(image),
            |r| r.atlas.resident(image.id),
        )
    }
}
