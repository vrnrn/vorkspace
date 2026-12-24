//! Atlas pages are append-only while the GPU can sample them. Retiring a
//! page drops our texture reference. Metal retains it through the last draw.
use super::*;
use std::{collections::HashMap, sync::Weak};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Key {
    Glyph(FontId, u16, u32, u8, bool),
    Sprite(ImageId, usize),
    Shape(u64),
}
impl Key {
    fn belongs_to(self, id: ImageId) -> bool {
        matches!(self, Self::Sprite(image, _) if image == id)
    }
}
pub(super) struct Atlas {
    device: NonNull<c_void>,
    pages: Vec<Option<Page>>,
    entries: HashMap<Key, Entry>,
    standalone: HashMap<Key, Texture>,
    clock: u64,
}
struct Entry {
    tile: Tile,
    page: usize,
    owner: Option<Weak<RenderImage>>,
}
struct Texture {
    _resource: Resource,
    tile: Tile,
    last: u64,
}
struct Page {
    texture: Resource,
    last: u64,
    dim: [u32; 2],
    color: bool,
    x: u32,
    y: u32,
    shelf: u32,
    live: usize,
}
#[derive(Clone, Copy)]
pub(super) struct Tile {
    pub texture: *mut c_void,
    pub area: [f32; 4],
    pub offset: [i32; 2],
}
impl Page {
    fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.dim[0] < w || self.dim[1] < self.y + h {
            return None;
        }
        if self.x + w > self.dim[0] {
            if self.y + self.shelf + h > self.dim[1] {
                return None;
            }
            self.y += self.shelf;
            self.x = 0;
            self.shelf = 0;
        }
        let at = (self.x, self.y);
        self.x += w;
        self.shelf = self.shelf.max(h);
        Some(at)
    }
}
impl Atlas {
    pub fn new(device: NonNull<c_void>) -> Self {
        Self {
            device,
            pages: vec![],
            entries: HashMap::new(),
            clock: 0,
            standalone: HashMap::new(),
        }
    }
    pub fn start(&mut self) {
        self.clock += 1;
    }
    pub fn finish(&mut self) {
        // A preview or large animated frame owns a whole texture. Never keep
        // it waiting for a periodic sweep in a window that may now be idle.
        self.standalone.retain(|_, t| t.last == self.clock);
        let over_budget = self.pages.iter().flatten().count() > 6;
        if !self.clock.is_multiple_of(30) && !over_budget {
            return;
        }
        for page in self.pages.iter_mut().flatten() {
            page.live = 0;
        }
        self.entries.retain(|_, e| {
            let page = self.pages[e.page].as_mut().unwrap();
            let age = self.clock - page.last;
            if age > 90
                || (over_budget && age != 0)
                || e.owner
                    .as_ref()
                    .is_some_and(|image| image.strong_count() == 0)
            {
                return false;
            }
            page.live += 1;
            true
        });
        for slot in &mut self.pages {
            if slot.as_ref().is_some_and(|page| page.live == 0) {
                *slot = None;
            }
        }
    }
    pub fn release(&mut self, id: ImageId) {
        self.standalone.retain(|key, _| !key.belongs_to(id));
        self.entries.retain(|key, _| !key.belongs_to(id));
    }
    #[cfg(feature = "test-support")]
    pub fn resident(&self, id: ImageId) -> bool {
        self.entries
            .keys()
            .chain(self.standalone.keys())
            .any(|key| key.belongs_to(id))
    }
    fn get(&mut self, key: Key) -> Option<Tile> {
        if let Some(entry) = self.entries.get(&key) {
            self.pages[entry.page].as_mut().unwrap().last = self.clock;
            return Some(entry.tile);
        }
        let t = self.standalone.get_mut(&key)?;
        t.last = self.clock;
        Some(t.tile)
    }
    fn allocate(&mut self, w: u32, h: u32, color: bool) -> Result<(usize, u32, u32)> {
        let mut free = self.pages.len();
        for (i, slot) in self.pages.iter_mut().enumerate().rev() {
            let Some(page) = slot else {
                free = i;
                continue;
            };
            if page.color == color
                && let Some((x, y)) = page.allocate(w, h)
            {
                page.last = self.clock;
                return Ok((i, x, y));
            }
        }
        let dim = if color { [512, 512] } else { [1024, 512] };
        let page = Page {
            texture: self.texture(dim, color)?,
            dim,
            color,
            last: self.clock,
            x: w,
            y: 0,
            shelf: h,
            live: 0,
        };
        if free == self.pages.len() {
            self.pages.push(None);
        }
        self.pages[free] = Some(page);
        Ok((free, 0, 0))
    }
    fn texture(&self, [w, h]: [u32; 2], color: bool) -> Result<Resource> {
        Resource::new(unsafe { vk_texture(self.device.as_ptr(), w, h, color) })
    }
    fn add(
        &mut self,
        key: Key,
        dim: [u32; 2],
        color: bool,
        data: &[u8],
        offset: [i32; 2],
        owner: Option<Weak<RenderImage>>,
    ) -> Result<Tile> {
        let [w, h] = dim;
        let pitch = w as usize * if color { 4 } else { 1 };
        ensure!(
            w > 0 && h > 0 && w <= 16384 && h <= 16384 && data.len() == pitch * h as usize,
            "invalid image dimensions {w} x {h}"
        );
        let upload = |resource: &Resource, x: u32, y: u32| {
            let texture = resource.0.as_ptr();
            // The allocated rectangle is new, so the GPU cannot be sampling it.
            unsafe { vk_upload(texture, x, y, w, h, data.as_ptr(), pitch) };
            Tile {
                texture,
                area: [x as f32, y as f32, w as f32, h as f32],
                offset,
            }
        };
        if w > 256 || h > 256 {
            let resource = self.texture(dim, color)?;
            let tile = upload(&resource, 0, 0);
            self.standalone.insert(
                key,
                Texture {
                    _resource: resource,
                    tile,
                    last: self.clock,
                },
            );
            return Ok(tile);
        }
        let (page, x, y) = self.allocate(w, h, color)?;
        let tile = upload(&self.pages[page].as_ref().unwrap().texture, x, y);
        self.entries.insert(key, Entry { tile, page, owner });
        Ok(tile)
    }
    pub fn glyph(&mut self, fonts: &MacText, g: &paint::Letter, sub: u8) -> Result<Option<Tile>> {
        let key = Key::Glyph(g.font, g.glyph, g.size.0.to_bits(), sub, g.emoji);
        if let Some(hit) = self.get(key) {
            return Ok(Some(hit));
        }
        let request = RenderGlyphParams {
            font_id: g.font,
            glyph_id: g.glyph,
            font_size: px(g.size.0),
            scale_factor: 1.,
            subpixel_variant: point(sub, 0),
            is_emoji: g.emoji,
        };
        let ink = fonts.glyph_raster_bounds(&request)?;
        if ink.size.width.0 == 0 || ink.size.height.0 == 0 {
            return Ok(None);
        }
        let (sz, bytes) = fonts.rasterize_glyph(&request, ink)?;
        let dim = [sz.width.0 as u32, sz.height.0 as u32];
        self.add(
            key,
            dim,
            g.emoji,
            &bytes,
            [ink.origin.x.0, ink.origin.y.0],
            None,
        )
        .map(Some)
    }
    pub fn bitmap(&mut self, s: &paint::Sprite) -> Result<Tile> {
        let key = Key::Sprite(s.image.id, s.index);
        if let Some(hit) = self.get(key) {
            return Ok(hit);
        }
        let size = s.image.size(s.index);
        let data = s
            .image
            .as_bytes(s.index)
            .ok_or_else(|| anyhow!("missing image frame"))?;
        self.add(
            key,
            [size.width.0 as u32, size.height.0 as u32],
            true,
            data,
            [0, 0],
            Some(Arc::downgrade(&s.image)),
        )
    }
    pub fn path(&mut self, p: &paint::Drawing) -> Result<Option<Tile>> {
        use resvg::tiny_skia as sk;
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (p.closed, p.stroke.map(|v| v.0.to_bits())).hash(&mut hasher);
        for pos in &*p.points {
            pos.x.0.to_bits().hash(&mut hasher);
            pos.y.0.to_bits().hash(&mut hasher);
        }
        let key = Key::Shape(hasher.finish());
        if let Some(tile) = self.get(key) {
            return Ok(Some(tile));
        }
        let mut shape = sk::PathBuilder::new();
        let Some(first) = p.points.first() else {
            return Ok(None);
        };
        shape.move_to(first.x.0, first.y.0);
        for pt in p.points.iter().skip(1) {
            shape.line_to(pt.x.0, pt.y.0);
        }
        if p.closed {
            shape.close();
        }
        let Some(mut path) = shape.finish() else {
            return Ok(None);
        };
        if let Some(weight) = p.stroke {
            let stroke = sk::Stroke {
                width: weight.0,
                line_cap: sk::LineCap::Round,
                line_join: sk::LineJoin::Round,
                ..Default::default()
            };
            let Some(outline) = path.stroke(&stroke, 1.) else {
                return Ok(None);
            };
            path = outline;
        }
        let b = path.bounds();
        let x = b.left().floor();
        let y = b.top().floor();
        let w = (b.right().ceil() - x) as u32;
        let h = (b.bottom().ceil() - y) as u32;
        if w == 0 || h == 0 || w > 16384 || h > 16384 || w * h > 16_777_216 {
            return Ok(None);
        }
        let mut pixels = sk::Mask::new(w, h).ok_or_else(|| anyhow!("cannot draw path mask"))?;
        pixels.fill_path(
            &path,
            sk::FillRule::Winding,
            true,
            sk::Transform::from_translate(-x, -y),
        );
        self.add(
            key,
            [w, h],
            false,
            pixels.data(),
            [x as i32, y as i32],
            None,
        )
        .map(Some)
    }
}

#[test]
#[ignore = "Requires Metal"]
fn retiring_preview_frames_releases_textures_even_with_a_live_image() {
    let mut renderer = Renderer::new(None, Arc::new(MacText::new())).unwrap();
    let image = Arc::new(RenderImage::new(
        [50, 150]
            .map(|v| {
                image::Frame::new(image::RgbaImage::from_pixel(
                    640,
                    320,
                    image::Rgba([v, v, v, 255]),
                ))
            })
            .into(),
    ));
    let extent = size(DevicePixels(8), DevicePixels(8));
    let bounds = Bounds::new(Point::default(), size(ScaledPixels(8.), ScaledPixels(8.)));
    let mut bytes = [0; 8 * 8 * 4];
    for index in [0, 1, 0] {
        let sprite = Primitive::Sprite(paint::Sprite {
            image: image.clone(),
            index,
            dest: bounds,
            mask: bounds,
            clip: bounds,
            radius: Corners::default(),
            tint: None,
            opacity: 1.,
            turns: 0.,
        });
        renderer
            .submit(&[sprite], extent, Some(&mut bytes))
            .unwrap();
        assert_eq!(bytes[0], [50, 150][index]);
        assert_eq!(renderer.atlas.standalone.len(), 1);
    }
    renderer.submit(&[], extent, Some(&mut bytes)).unwrap();
    assert!(renderer.atlas.standalone.is_empty());
    assert!(renderer.atlas.pages.is_empty());
    assert_eq!(image.frame_count(), 2);
}
