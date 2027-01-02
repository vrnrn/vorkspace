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

// Pulses change only the paint of one primitive. Keep their offsets relative
// to the owning segment, just like a cached region's routing information.
// Return false after writing the final frame of a finite animation.
type PaintPulse = Rc<dyn Fn(u64, &mut paint::Primitive) -> bool>;

#[derive(Default)]
pub(crate) struct Frame {
    pub regions: Vec<interaction::Region>,
    pub parent: Option<usize>,
    pub callbacks: Vec<interaction::MouseListener>,
    pub editors: Vec<editing::Binding>,
    pub scene: Vec<paint::Primitive>,
    pulses: Vec<(usize, PaintPulse)>,
}
#[derive(Copy, Clone)]
struct Mark {
    regions: usize,
    listeners: usize,
    editors: usize,
    scene: usize,
    pulses: usize,
}
impl Frame {
    pub fn pulse(
        &mut self,
        index: usize,
        update: impl Fn(u64, &mut paint::Primitive) -> bool + 'static,
    ) {
        // Painting may have skipped a completely clipped primitive.
        if self.scene.len() > index {
            debug_assert_eq!(self.scene.len(), index + 1);
            self.pulses.push((index, Rc::new(update)));
        }
    }
    pub fn has_pulses(&self) -> bool {
        !self.pulses.is_empty()
    }
    pub fn sample_pulses(&mut self, elapsed: u64) {
        self.pulses
            .retain(|(index, update)| update(elapsed, &mut self.scene[*index]));
    }
    pub fn reset(&mut self) {
        self.regions.clear();
        self.parent = None;
        self.callbacks.clear();
        self.editors.clear();
        self.scene.clear();
        self.pulses.clear();
    }
    fn mark(&self) -> Mark {
        Mark {
            regions: self.regions.len(),
            listeners: self.callbacks.len(),
            editors: self.editors.len(),
            scene: self.scene.len(),
            pulses: self.pulses.len(),
        }
    }
    fn since(&self, start: Mark) -> Self {
        Self {
            regions: self.regions[start.regions..].to_vec(),
            parent: None,
            callbacks: self.callbacks[start.listeners..].to_vec(),
            editors: self.editors[start.editors..].to_vec(),
            scene: self.scene[start.scene..].to_vec(),
            pulses: self.pulses[start.pulses..]
                .iter()
                .map(|(index, pulse)| (index - start.scene, pulse.clone()))
                .collect(),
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
        let offset = self.scene.len();
        self.pulses.extend(
            src.pulses
                .iter()
                .map(|(index, pulse)| (index + offset, pulse.clone())),
        );
        self.scene.extend_from_slice(&src.scene);
    }
}

#[cfg(test)]
#[test]
fn a_settled_pulse_keeps_its_last_frame_when_a_cached_parent_replays() {
    let mut frame = Frame::default();
    let start = frame.mark();
    frame.scene.push(paint::Primitive::Quad(Quad::default()));
    frame.pulse(0, |time, item| {
        let paint::Primitive::Quad(quad) = item else {
            panic!()
        };
        quad.bounds.origin.x = ScaledPixels(time.min(200) as f32);
        time < 200
    });
    let cached = frame.since(start);
    frame.sample_pulses(150);
    assert!(frame.has_pulses());
    for now in [200, 800] {
        frame.sample_pulses(now);
        assert!(!frame.has_pulses());
        let paint::Primitive::Quad(quad) = &frame.scene[0] else {
            panic!()
        };
        assert_eq!(quad.bounds.origin.x, ScaledPixels(200.));
        frame.reset();
        frame.replay(&cached, 0);
    }
}

#[cfg(test)]
#[test]
fn pulse_offsets_follow_cached_segments_through_nested_replay() {
    let blank = || paint::Primitive::Quad(Quad::default());
    let mut window = Frame::default();
    window.scene.push(blank());
    let start = window.mark();
    window.scene.push(blank());
    let pulse = window.scene.len();
    window.scene.push(blank());
    window.pulse(pulse, |time, primitive| {
        if let paint::Primitive::Quad(quad) = primitive {
            quad.bounds.origin.x = ScaledPixels(time as f32);
        }
        true
    });
    let cached = window.since(start);
    window.reset();
    assert!(!window.has_pulses());
    let start = window.mark();
    window.replay(&cached, 0);
    window.scene.push(blank());
    window.replay(&cached, 0);
    let nested = window.since(start);
    window.reset();
    window.scene.push(blank());
    window.replay(&nested, 0);
    for time in [50, 100] {
        window.sample_pulses(time);
        let positions: Vec<_> = window
            .scene
            .iter()
            .map(|item| {
                let paint::Primitive::Quad(q) = item else {
                    unreachable!()
                };
                q.bounds.origin.x.0 as u64
            })
            .collect();
        assert_eq!(positions, [0, 0, time, 0, 0, time]);
    }
}
