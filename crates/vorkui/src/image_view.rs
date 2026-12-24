use crate::*;
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub enum ImageSource {
    Render(Arc<RenderImage>),
    Encoded(Arc<Image>),
    Asset(SharedString),
}
impl From<Arc<RenderImage>> for ImageSource {
    fn from(v: Arc<RenderImage>) -> Self {
        Self::Render(v)
    }
}
impl From<Arc<Image>> for ImageSource {
    fn from(v: Arc<Image>) -> Self {
        Self::Encoded(v)
    }
}
impl From<SharedString> for ImageSource {
    fn from(v: SharedString) -> Self {
        Self::Asset(v)
    }
}
impl From<&str> for ImageSource {
    fn from(v: &str) -> Self {
        Self::Asset(v.into())
    }
}
impl From<String> for ImageSource {
    fn from(v: String) -> Self {
        Self::Asset(v.into())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ObjectFit {
    #[default]
    Contain,
    Cover,
}
pub struct Img {
    style: StyleRefinement,
    source: ImageSource,
    fit: ObjectFit,
    tint: bool,
    turns: f32,
    fallback: Option<Box<dyn FnOnce() -> AnyElement>>,
    hover: Option<(SharedString, div::Restyle)>,
}
pub fn img(source: impl Into<ImageSource>) -> Img {
    Img {
        style: StyleRefinement::default(),
        source: source.into(),
        fit: ObjectFit::default(),
        tint: false,
        hover: None,
        turns: 0.,
        fallback: None,
    }
}
pub type Svg = Img;
pub fn svg() -> Svg {
    Img {
        tint: true,
        ..img("")
    }
}
impl Styled for Img {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
struct Decoding {
    ready: Option<Result<Arc<RenderImage>, ()>>,
    _task: Task<()>,
}
#[derive(Default)]
struct Playhead {
    frame: usize,
    timer: Option<Task<()>>,
}
impl Img {
    pub fn rotate(mut self, turns: f32) -> Self {
        self.turns = turns;
        self
    }
    pub fn with_fallback(mut self, f: impl FnOnce() -> AnyElement + 'static) -> Self {
        self.fallback = Some(Box::new(f));
        self
    }
    pub fn group_hover(
        mut self,
        group: impl Into<SharedString>,
        style: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
    ) -> Self {
        self.hover = Some((group.into(), Box::new(style)));
        self
    }
    pub fn path(mut self, path: impl Into<SharedString>) -> Self {
        self.source = ImageSource::Asset(path.into());
        self
    }
    pub fn object_fit(mut self, mode: ObjectFit) -> Self {
        self.fit = mode;
        self
    }
    fn raster(
        &self,
        bounds: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ()>> {
        match &self.source {
            ImageSource::Render(image) => Some(Ok(image.clone())),
            ImageSource::Asset(path) => {
                let resolution = bounds
                    .size
                    .map(|v| DevicePixels((v.0 * w.scale_factor()).round().max(1.) as i32));
                Some(cx.assets.icon(path, resolution).map_err(|_| ()))
            }
            ImageSource::Encoded(image) => {
                let state = w.use_keyed_state(("decode", image.id), cx, |_, cx| {
                    let source = image.clone();
                    let task = cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move { source.to_image_data(SvgRenderer) })
                            .await;
                        let _ = this.update(cx, |state: &mut Decoding, cx| {
                            state.ready = Some(result.map_err(|_| ()));
                            cx.notify();
                        });
                    });
                    Decoding {
                        ready: None,
                        _task: task,
                    }
                });
                state.read(cx).ready.clone()
            }
        }
    }
    fn index(&self, image: &RenderImage, w: &mut Window, cx: &mut App) -> usize {
        if image.frame_count() < 2 || cx.reduce_motion() {
            return 0;
        }
        let state = w.use_keyed_state(("frames", image.id), cx, |_, _| Playhead::default());
        state.update(cx, |cursor, cx| {
            if cursor.timer.is_none() {
                let (n, d) = image.delay(cursor.frame).numer_denom_ms();
                let duration = Duration::from_millis((n / d.max(1)).max(16) as u64);
                let count = image.frame_count();
                cursor.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(duration).await;
                    let _ = this.update(cx, |state, cx| {
                        state.frame = (state.frame + 1) % count;
                        state.timer = None;
                        cx.notify();
                    });
                }));
            }
            cursor.frame
        })
    }
}
impl Element for Img {
    type Layout = ();
    type Geometry = Option<Result<Arc<RenderImage>, AnyElement>>;
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        if let Some((group, style)) = self.hover.take()
            && w.input.in_group(&group)
        {
            self.style = style(std::mem::take(&mut self.style));
        }
        (w.request_layout(self.style.layout.clone(), [], cx), ())
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Self::Geometry {
        if b.is_empty() || !self.style.visible || !b.intersects(&w.mask.bounds) {
            return None;
        }
        match self.raster(b, w, cx)? {
            Ok(image) => Some(Ok(image)),
            Err(()) => {
                let mut fallback = self.fallback.take()?();
                fallback.layout_as_root(b.size.map(AvailableSpace::Definite), w, cx);
                fallback.prepaint_at(b.origin, w, cx);
                Some(Err(fallback))
            }
        }
    }
    fn paint(
        &mut self,
        b: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Self::Geometry,
        w: &mut Window,
        cx: &mut App,
    ) {
        let image = match prepared.take() {
            Some(Ok(image)) => image,
            Some(Err(mut fallback)) => return fallback.paint(w, cx),
            None => return,
        };
        if image.frame_count() == 0 {
            return;
        }
        let index = self.index(&image, w, cx);
        let pixels = image.size(index).map(|v| px(v.0 as f32));
        let sx = b.size.width / pixels.width;
        let sy = b.size.height / pixels.height;
        let dims = match self.fit {
            ObjectFit::Contain => pixels * sx.min(sy),
            ObjectFit::Cover => pixels * sx.max(sy),
        };
        let rect = Bounds::new(b.center() - Point::from(dims) * 0.5, dims);
        let tint = self
            .tint
            .then(|| self.style.text.cascade(&w.typography).color);
        w.with_opacity(self.style.opacity, |w| {
            w.sprite(
                rect,
                b,
                self.style.radius,
                image,
                index,
                SpriteStyle {
                    tint,
                    turns: self.turns,
                },
            )
        });
    }
}
