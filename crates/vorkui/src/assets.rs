use crate::*;
use anyhow::{Result, anyhow, ensure};
use resvg::{tiny_skia, usvg};
use std::{
    any::{Any, TypeId},
    borrow::Cow,
    collections::{HashMap, HashSet},
    hash::Hash,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub trait AssetSource: Send + Sync + 'static {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>>;
}
pub trait Asset: 'static {
    type Source: Hash + Eq + Clone + 'static;
    type Output: Clone + Send + 'static;
    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static;
}
#[derive(Clone, Debug)]
pub enum ImageCacheError {
    Asset(SharedString),
}
impl std::fmt::Display for ImageCacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Asset(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for ImageCacheError {}

enum State<T> {
    Loading {
        owners: HashSet<EntityId>,
        _task: Task<()>,
    },
    Ready(T),
}
type Cache<A> = HashMap<<A as Asset>::Source, State<<A as Asset>::Output>>;

pub(crate) struct Assets {
    source: Option<Arc<dyn AssetSource>>,
    by_type: HashMap<TypeId, Box<dyn Any>>,
    icons: HashMap<(SharedString, u32, u32), Arc<RenderImage>>,
}
impl Assets {
    pub(crate) fn new(source: Option<Arc<dyn AssetSource>>) -> Self {
        Self {
            source,
            by_type: HashMap::new(),
            icons: HashMap::new(),
        }
    }
    fn cache<A: Asset>(&mut self) -> &mut Cache<A> {
        self.by_type
            .entry(TypeId::of::<A>())
            .or_insert_with(|| Box::new(Cache::<A>::new()))
            .downcast_mut()
            .unwrap()
    }
    pub(crate) fn icon(
        &mut self,
        path: &SharedString,
        resolution: Size<DevicePixels>,
    ) -> Result<Arc<RenderImage>> {
        let key = (
            path.clone(),
            resolution.width.0 as u32,
            resolution.height.0 as u32,
        );
        if let Some(found) = self.icons.get(&key) {
            return Ok(found.clone());
        }
        let Some(bytes) = self
            .source
            .as_ref()
            .and_then(|source| source.load(path).ok())
            .flatten()
        else {
            return Err(anyhow!("asset not bundled: {path}"));
        };
        let image = if bytes.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'<') {
            let doc = SvgRenderer.parse_untrusted_svg(&bytes)?;
            SvgRenderer.render_parsed(&doc, SvgSize::ExactSize(resolution))?
        } else {
            decode_bitmap(&bytes)?
        };
        if self.icons.len() >= 512 {
            self.icons.clear();
        }
        self.icons.insert(key, image.clone());
        Ok(image)
    }
}
impl App {
    #[cfg(feature = "test-support")]
    pub fn has_asset<A: Asset>(&self, key: &A::Source) -> bool {
        self.assets
            .by_type
            .get(&TypeId::of::<A>())
            .and_then(|v| v.downcast_ref::<Cache<A>>())
            .is_some_and(|items| items.contains_key(key))
    }
    pub fn remove_asset<A: Asset>(&mut self, key: &A::Source) {
        self.assets.cache::<A>().remove(key);
    }
    pub fn svg_renderer(&self) -> SvgRenderer {
        SvgRenderer
    }
    pub fn drop_image(&mut self, image: Arc<RenderImage>, current: Option<&mut Window>) {
        for window in self.windows.values_mut().chain(current) {
            if let Some(renderer) = &mut window.renderer {
                renderer.release(image.id);
            }
        }
    }
}
impl Window {
    pub fn use_asset<A: Asset>(&mut self, key: &A::Source, cx: &mut App) -> Option<A::Output> {
        let owner = self.current_view();
        match cx.assets.cache::<A>().get_mut(key) {
            Some(State::Ready(value)) => return Some(value.clone()),
            Some(State::Loading { owners, .. }) => {
                owners.insert(owner);
                return None;
            }
            None => {}
        }
        let load = A::load(key.clone(), cx);
        let job = cx.background_executor().spawn(load);
        let token = key.clone();
        let task = cx.spawn(async move |cx| {
            let value = job.await;
            cx.update(move |app| {
                let Some(entry) = app.assets.cache::<A>().get_mut(&token) else {
                    return;
                };
                if let State::Loading { owners, .. } = std::mem::replace(entry, State::Ready(value))
                {
                    for id in owners {
                        app.notify(id);
                    }
                }
            });
        });
        cx.assets.cache::<A>().insert(
            key.clone(),
            State::Loading {
                owners: HashSet::from([owner]),
                _task: task,
            },
        );
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(pub(crate) u64);
impl ImageId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
pub struct RenderImage {
    pub id: ImageId,
    frames: Vec<image::Frame>,
}
impl std::fmt::Debug for RenderImage {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("RenderImage")
            .field("id", &self.id)
            .field("frames", &self.frame_count())
            .finish()
    }
}
impl RenderImage {
    /// Frames use straight alpha, with blue and red exchanged for Metal.
    pub fn new(frames: Vec<image::Frame>) -> Self {
        Self {
            id: ImageId::next(),
            frames,
        }
    }
    pub fn as_bytes(&self, index: usize) -> Option<&[u8]> {
        Some(self.frames.get(index)?.buffer().as_raw())
    }
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
    pub fn size(&self, index: usize) -> Size<DevicePixels> {
        let Some(frame) = self.frames.get(index) else {
            return Default::default();
        };
        let (w, h) = frame.buffer().dimensions();
        size(DevicePixels(w as i32), DevicePixels(h as i32))
    }
    pub fn delay(&self, index: usize) -> image::Delay {
        self.frames[index].delay()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Ico,
    Tiff,
    Svg,
}
impl ImageFormat {
    pub fn from_mime_type(value: &str) -> Option<Self> {
        Some(match value {
            "image/png" => Self::Png,
            "image/jpeg" | "image/jpg" => Self::Jpeg,
            "image/webp" => Self::Webp,
            "image/gif" => Self::Gif,
            "image/tiff" => Self::Tiff,
            "image/svg+xml" => Self::Svg,
            "image/bmp" => Self::Bmp,
            "image/x-icon" => Self::Ico,
            _ => return None,
        })
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Tiff => "tiff",
            Self::Svg => "svg",
            Self::Bmp => "bmp",
            Self::Ico => "ico",
        }
    }
}
#[derive(Debug)]
pub struct Image {
    pub id: ImageId,
    format: ImageFormat,
    bytes: Vec<u8>,
}
impl Image {
    pub fn from_bytes(format: ImageFormat, bytes: Vec<u8>) -> Self {
        Self {
            id: ImageId::next(),
            format,
            bytes,
        }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn format(&self) -> ImageFormat {
        self.format
    }
    pub fn to_image_data(&self, renderer: SvgRenderer) -> Result<Arc<RenderImage>> {
        if self.format == ImageFormat::Svg {
            let doc = renderer.parse_untrusted_svg(&self.bytes)?;
            renderer.render_parsed(&doc, 1.)
        } else {
            decode_bitmap(&self.bytes)
        }
    }
}
fn decoded(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}
fn decode_bitmap(bytes: &[u8]) -> Result<Arc<RenderImage>> {
    let mut image = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    image.limits(limits);
    Ok(decoded(image.decode()?.into_rgba8()))
}

pub type ParsedSvg = usvg::Tree;
#[derive(Clone, Copy)]
pub struct SvgRenderer;
pub enum SvgSize {
    ExactSize(Size<DevicePixels>),
    Size(Size<DevicePixels>),
    Scale(f32),
}
impl From<f32> for SvgSize {
    fn from(s: f32) -> Self {
        Self::Scale(s)
    }
}
impl SvgRenderer {
    pub fn parse_untrusted_svg(&self, bytes: &[u8]) -> Result<ParsedSvg> {
        let mut options = usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        if bytes.windows(5).any(|part| part == b"<text") {
            static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
            options.fontdb = FONTS
                .get_or_init(|| {
                    let mut db = usvg::fontdb::Database::new();
                    for file in [
                        "/System/Library/Fonts/Helvetica.ttc",
                        "/System/Library/Fonts/Menlo.ttc",
                        "/System/Library/Fonts/Supplemental/Arial.ttf",
                        "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                    ] {
                        let _ = db.load_font_file(file);
                    }
                    db.set_sans_serif_family("Helvetica");
                    db.set_serif_family("Times New Roman");
                    db.set_monospace_family("Menlo");
                    Arc::new(db)
                })
                .clone();
            options.font_family = "Helvetica".into();
        }
        Ok(usvg::Tree::from_data(bytes, &options)?)
    }
    pub fn render_parsed(
        &self,
        doc: &ParsedSvg,
        requested: impl Into<SvgSize>,
    ) -> Result<Arc<RenderImage>> {
        let original = doc.size();
        let w = original.width();
        let h = original.height();
        let (width, height) = match requested.into() {
            SvgSize::Scale(sc) => (w * sc * 2., h * sc * 2.),
            SvgSize::Size(target) => {
                let factor = (target.width.0 as f32 / w).max(target.height.0 as f32 / h);
                (w * factor, h * factor)
            }
            SvgSize::ExactSize(target) => (target.width.0 as f32, target.height.0 as f32),
        };
        ensure!(
            width.is_finite() && height.is_finite() && width > 0. && height > 0.,
            "invalid SVG dimensions"
        );
        let scale = (8192. / width.max(height)).min(1.);
        let width = (width * scale).round().max(1.) as u32;
        let height = (height * scale).round().max(1.) as u32;
        let mut rgba =
            tiny_skia::Pixmap::new(width, height).ok_or_else(|| anyhow!("invalid SVG raster"))?;
        let transform = tiny_skia::Transform::from_scale(width as f32 / w, height as f32 / h);
        resvg::render(doc, transform, &mut rgba.as_mut());
        let mut data = rgba.take();
        for pixel in data.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            if (1..255).contains(&alpha) {
                for ch in &mut pixel[..3] {
                    *ch = ((*ch as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8;
                }
            }
            pixel.swap(0, 2);
        }
        let pixels = image::RgbaImage::from_raw(width, height, data).unwrap();
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    }
}
