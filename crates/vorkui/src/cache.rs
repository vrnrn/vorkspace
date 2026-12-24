//! A cached view is a self-contained layout island. Its parent supplies
//! the rectangle. Reuse includes input routing, editor bindings and pinned
//! resources, so reordering siblings cannot leave stale click targets.
use crate::*;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
pub(crate) struct ViewCache(HashMap<u64, Rc<Slice>>);
impl ViewCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn retain(&mut self, mounted: &[u64]) {
        self.0.retain(|k, _| mounted.contains(k));
    }
}
#[derive(PartialEq)]
struct Setting {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    text: TextStyle,
    opacity: f32,
    rem: Pixels,
    scale: f32,
}
struct Slice {
    setting: Setting,
    reads: HashSet<EntityId>,
    pinned: Vec<u64>,
    descendants: Vec<u64>,
    segment: Frame,
    base: usize,
}
pub(crate) struct CachedView {
    pub view: AnyView,
    pub style: StyleRefinement,
}
impl Element for CachedView {
    type Layout = ();
    type Geometry = ();
    fn id(&self) -> Option<ElementId> {
        Some(self.view.entity_id().into())
    }
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (w.request_layout(self.style.layout.clone(), [], cx), ())
    }
    fn prepaint(&mut self, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if bounds.is_empty() {
            return;
        }
        let key = w.scope;
        let setting = Setting {
            bounds,
            mask: w.mask,
            text: self.style.text.cascade(&w.typography),
            opacity: w.opacity,
            rem: w.rem_size(),
            scale: w.scale_factor(),
        };
        if !w.access.enabled
            && let Some(hit) = w.cache.0.get(&key)
            && hit.setting == setting
            && w.invalid.is_disjoint(&hit.reads)
        {
            w.frame.replay(&hit.segment, hit.base);
            w.pins.extend_from_slice(&hit.pinned);
            w.mounted.extend_from_slice(&hit.descendants);
            w.mounted.push(key);
            if let Some(outer) = cx.state.rendering.borrow_mut().as_mut() {
                outer.extend(hit.reads.iter().copied());
            }
            return;
        }
        let at = w.frame.mark();
        let pins = w.pins.len();
        let nested = w.mounted.len();
        let layers = w.overlays.len();
        let outer = cx.state.rendering.replace(Some(HashSet::new()));
        let text = std::mem::replace(&mut w.typography, setting.text.clone());
        let mut content = self.view.clone().into_any_element();
        content.layout_as_root(bounds.size.map(AvailableSpace::Definite), w, cx);
        content.prepaint_at(bounds.origin, w, cx);
        content.paint(w, cx);
        w.typography = text;
        let reads = cx.state.rendering.replace(outer).unwrap();
        if let Some(outer) = cx.state.rendering.borrow_mut().as_mut() {
            outer.extend(reads.iter().copied());
        }

        // Floating surfaces depend on anchors outside this view. While one is
        // open its parent has to participate in ordering on every redraw.
        if layers == w.overlays.len() && !w.access.enabled {
            let slice = Slice {
                setting,
                reads,
                segment: w.frame.since(at),
                base: at.regions,
                pinned: w.pins[pins..].to_vec(),
                descendants: w.mounted[nested..].to_vec(),
            };
            w.cache.0.insert(key, Rc::new(slice));
            w.mounted.push(key);
        }
    }
}

#[derive(Default)]
pub(crate) struct Frame {
    pub regions: Vec<interaction::Region>,
    pub parent: Option<usize>,
    pub callbacks: Vec<interaction::MouseListener>,
    pub editors: Vec<editing::Binding>,
    pub scene: Vec<paint::Primitive>,
}
#[derive(Copy, Clone)]
struct Mark {
    regions: usize,
    listeners: usize,
    editors: usize,
    scene: usize,
}
impl Frame {
    pub fn reset(&mut self) {
        self.regions.clear();
        self.parent = None;
        self.callbacks.clear();
        self.editors.clear();
        self.scene.clear();
    }
    fn mark(&self) -> Mark {
        Mark {
            regions: self.regions.len(),
            listeners: self.callbacks.len(),
            editors: self.editors.len(),
            scene: self.scene.len(),
        }
    }
    fn since(&self, start: Mark) -> Self {
        Self {
            regions: self.regions[start.regions..].to_vec(),
            parent: None,
            callbacks: self.callbacks[start.listeners..].to_vec(),
            editors: self.editors[start.editors..].to_vec(),
            scene: self.scene[start.scene..].to_vec(),
        }
    }
    fn replay(&mut self, src: &Self, base: usize) {
        let start = self.regions.len();
        let parent = self.parent;
        self.regions
            .extend(src.regions.iter().cloned().map(|mut item| {
                item.parent = match item.parent {
                    Some(old) if old >= base => Some(start + (old - base)),
                    _ => parent,
                };
                item
            }));
        self.callbacks.extend_from_slice(&src.callbacks);
        self.editors.extend_from_slice(&src.editors);
        self.scene.extend_from_slice(&src.scene);
    }
}
