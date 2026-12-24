use crate::*;
use std::{rc::Rc, time::Duration};

pub struct Deferred {
    child: Option<AnyElement>,
    priority: usize,
}
pub fn deferred(child: impl IntoElement) -> Deferred {
    Deferred {
        child: Some(child.into_any_element()),
        priority: 0,
    }
}
impl Deferred {
    pub fn with_priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }
}
pub(crate) struct Layer {
    item: AnyElement,
    bounds: Bounds<Pixels>,
    owner: EntityId,
    parent: Option<usize>,
    text: TextStyle,
    opacity: f32,
    priority: usize,
}
impl Element for Deferred {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.as_mut().unwrap().request_layout(w, cx), ())
    }
    fn prepaint(&mut self, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        _: &mut App,
    ) {
        w.overlays.push(Layer {
            item: self.child.take().unwrap(),
            bounds,
            owner: w.current_view(),
            parent: w.frame.parent,
            text: w.text_style(),
            opacity: w.opacity,
            priority: self.priority,
        });
    }
}

pub struct Anchored {
    origin: Point<Pixels>,
    child: Div,
}
pub fn anchored() -> Anchored {
    Anchored {
        origin: Point::default(),
        child: div().absolute(),
    }
}
impl Anchored {
    pub fn position(mut self, origin: Point<Pixels>) -> Self {
        self.origin = origin;
        self
    }
}
impl ParentElement for Anchored {
    fn extend(&mut self, items: impl IntoIterator<Item = AnyElement>) {
        self.child.extend(items)
    }
}
impl Element for Anchored {
    type Layout = AnyElement;
    type Geometry = ();
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        let mut body = std::mem::take(&mut self.child).into_any_element();
        (body.request_layout(w, cx), body)
    }
    fn prepaint(&mut self, _: Bounds<Pixels>, body: &mut AnyElement, w: &mut Window, cx: &mut App) {
        body.prepaint_at(self.origin, w, cx)
    }
    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        body: &mut AnyElement,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        body.paint(w, cx)
    }
}

#[derive(Default)]
pub(crate) struct Tooltip {
    source: Option<u64>,
    wait: Option<Task<()>>,
    content: Option<AnyView>,
}

impl Window {
    pub(crate) fn sync_tooltip(&mut self, hits: &[usize], cx: &mut App) {
        let target = if self.input.down.is_none() {
            hits.iter()
                .copied()
                .find(|&i| self.frame.regions[i].rules.tooltip.is_some())
        } else {
            None
        };
        let key = target.map(|i| self.frame.regions[i].key);
        if self.input.tooltip.source == key {
            return;
        }
        if self.input.tooltip.content.is_some() {
            self.needs_paint = true;
        }
        let mut tip = Tooltip {
            source: key,
            ..Default::default()
        };
        if let Some(key) = key {
            let window = self.window_handle();
            tip.wait = Some(cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                let _ = window.update(cx, |_, w, app| {
                    if w.input.tooltip.source != Some(key) {
                        return;
                    }
                    let Some(r) = w.frame.regions.iter().find(|r| r.key == key) else {
                        return;
                    };
                    let rules = Rc::clone(&r.rules);
                    if let Some(make) = &rules.tooltip {
                        w.input.tooltip.content = Some(make(w, app));
                        w.needs_paint = true;
                    }
                });
            }));
        }
        self.input.tooltip = tip;
    }
    pub(crate) fn paint_overlays(&mut self, cx: &mut App) {
        let old_style = self.typography.clone();
        while !self.overlays.is_empty() {
            let i = self
                .overlays
                .iter()
                .enumerate()
                .min_by_key(|(_, layer)| layer.priority)
                .unwrap()
                .0;
            let mut layer = self.overlays.remove(i);
            self.typography = layer.text;
            self.opacity = layer.opacity;
            self.frame.parent = layer.parent;
            self.with_view(layer.owner, cx, |w, cx| {
                layer.item.prepaint_at(layer.bounds.origin, w, cx);
                layer.item.paint(w, cx);
            });
        }
        self.typography = old_style;
        self.opacity = 1.;
        self.frame.parent = None;
        let mouse = self.mouse_position();
        if let Some(drag) = cx.drag.as_ref()
            && let Some(preview) = drag.preview.clone()
        {
            let origin = mouse - drag.offset;
            self.floating_view(preview, origin, cx);
        } else if let Some(tip) = self.input.tooltip.content.clone() {
            self.floating_view(tip, mouse + point(px(8.), px(20.)), cx);
        }
    }
    fn floating_view(&mut self, view: AnyView, mut origin: Point<Pixels>, cx: &mut App) {
        let mut body = view.into_any_element();
        let dims = body.layout_as_root(Size::all(AvailableSpace::MaxContent), self, cx);
        let room = self.viewport_size() - dims;
        origin.x = origin.x.min(room.width - px(4.)).max(px(4.));
        if origin.y > room.height {
            origin.y = (self.mouse_position().y - dims.height - px(8.)).max(px(4.));
        }
        body.prepaint_at(origin, self, cx);
        body.paint(self, cx);
    }
}
