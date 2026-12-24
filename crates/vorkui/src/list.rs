//! A virtual list anchors the viewport to a row and a local displacement.
//! Measuring unrelated rows must never change the reader's position.
use crate::interaction::{Region, Rules, Stage};
use crate::*;
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ListOffset {
    pub item_ix: usize,
    pub offset_in_item: Pixels,
}
#[derive(Clone, Copy, PartialEq)]
pub enum ListAlignment {
    Top,
    Bottom,
}

type Scrolled = dyn Fn(&ListOffset, &mut Window, &mut App);
#[derive(Clone)]
pub struct ListState(Rc<RefCell<Viewport>>);

struct Viewport {
    count: usize,
    fixed: Option<Pixels>,
    measured: Vec<Option<Pixels>>,
    measured_rows: usize,
    sum: Pixels,
    align: ListAlignment,
    margin: Pixels,
    anchor: ListOffset,
    anchor_ratio: Option<f32>,
    follow: bool,
    sticky: bool,
    reveal: Option<usize>,
    listener: Option<Rc<Scrolled>>,
    bounds: Bounds<Pixels>,
    padding: Pixels,
    first: usize,
    rows: Vec<Bounds<Pixels>>,
    horizontal: Pixels,
    right: Pixels,
}
impl Viewport {
    fn measure(&mut self, index: usize, height: Option<Pixels>) {
        if let Some(old) = self.measured[index] {
            self.measured_rows -= 1;
            self.sum -= old;
        }
        if let Some(h) = height {
            self.measured_rows += 1;
            self.sum += h;
        }
        self.measured[index] = height;
    }
    fn average(&self) -> Pixels {
        self.fixed.unwrap_or_else(|| {
            if self.measured_rows > 0 {
                (self.sum / self.measured_rows as f32).max(px(1.))
            } else {
                px(32.)
            }
        })
    }
    fn prefix(&self, end: usize) -> Pixels {
        if let Some(h) = self.fixed {
            return h * end as f32;
        }
        let estimate = self.average();
        let total = self.sum + estimate * (self.count - self.measured_rows) as f32;
        let sum = |rows: &[Option<Pixels>]| {
            rows.iter()
                .fold(px(0.), |acc, h| acc + h.unwrap_or(estimate))
        };
        if end < self.count / 2 {
            sum(&self.measured[..end])
        } else {
            total - sum(&self.measured[end..])
        }
    }
    fn maximum(&self) -> Pixels {
        (self.prefix(self.count) + self.padding - self.bounds.size.height).max(px(0.))
    }
    fn offset(&self) -> Pixels {
        if self.follow {
            self.maximum()
        } else {
            self.prefix(self.anchor.item_ix) + self.anchor.offset_in_item
        }
    }
    fn bounds_for(&self, ix: usize) -> Option<Bounds<Pixels>> {
        self.rows.get(ix.checked_sub(self.first)?).copied()
    }
    fn move_by(&mut self, delta: Pixels) -> bool {
        if self.count == 0 || delta == px(0.) {
            return false;
        }
        let y = self.offset();
        let max = self.maximum();
        if delta > px(0.) && y + delta >= max && self.sticky {
            let changed = !self.follow;
            self.follow = true;
            return changed;
        }
        if (delta < px(0.) && y <= px(0.)) || (delta > px(0.) && y >= max) {
            return false;
        }
        self.follow = false;
        self.reveal = None;
        self.anchor_ratio = None;
        self.anchor.offset_in_item += delta;
        if let Some(h) = self.fixed {
            let pos = (y + delta).clamp(px(0.), max);
            let ix = ((pos / h).floor() as usize).min(self.count - 1);
            self.anchor = ListOffset {
                item_ix: ix,
                offset_in_item: pos - h * ix as f32,
            };
        } else {
            while self.anchor.offset_in_item < px(0.) && self.anchor.item_ix > 0 {
                let Some(h) = self.measured[self.anchor.item_ix - 1] else {
                    break;
                };
                self.anchor.item_ix -= 1;
                self.anchor.offset_in_item += h;
            }
            while self.anchor.item_ix + 1 < self.count {
                let Some(h) = self.measured[self.anchor.item_ix] else {
                    break;
                };
                if self.anchor.offset_in_item < h {
                    break;
                }
                self.anchor.offset_in_item -= h;
                self.anchor.item_ix += 1;
            }
            if self.anchor.item_ix == 0 {
                self.anchor.offset_in_item = self.anchor.offset_in_item.max(px(0.));
            }
        }
        true
    }
}

impl ListState {
    pub fn new(count: usize, align: ListAlignment, overscan: Pixels) -> Self {
        Self(Rc::new(RefCell::new(Viewport {
            count,
            fixed: None,
            measured: vec![None; count],
            measured_rows: 0,
            sum: px(0.),
            align,
            margin: overscan,
            anchor: ListOffset::default(),
            anchor_ratio: None,
            follow: false,
            sticky: false,
            reveal: None,
            listener: None,
            bounds: Bounds::default(),
            padding: px(0.),
            first: 0,
            rows: vec![],
            horizontal: px(0.),
            right: px(0.),
        })))
    }
    pub fn uniform(count: usize, height: Pixels) -> Self {
        let list = Self::new(0, ListAlignment::Top, px(0.));
        list.reset_with_uniform_height(count, height);
        list
    }
    pub fn item_count(&self) -> usize {
        self.0.borrow().count
    }
    pub fn logical_scroll_top(&self) -> ListOffset {
        self.0.borrow().anchor
    }
    pub fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }
    pub fn bounds_for_item(&self, index: usize) -> Option<Bounds<Pixels>> {
        self.0.borrow().bounds_for(index)
    }
    pub fn item_is_above_viewport(&self, index: usize) -> Option<bool> {
        let v = self.0.borrow();
        if index >= v.count {
            return None;
        }
        Some(
            v.bounds_for(index)
                .map_or(index < v.first, |b| b.bottom() <= v.bounds.top()),
        )
    }
    pub fn item_is_below_viewport(&self, index: usize) -> Option<bool> {
        let v = self.0.borrow();
        if index >= v.count {
            return None;
        }
        Some(
            v.bounds_for(index)
                .map_or(index >= v.first + v.rows.len(), |b| {
                    b.top() >= v.bounds.bottom()
                }),
        )
    }
    pub fn scroll_offset(&self) -> Pixels {
        self.0.borrow().offset()
    }
    pub fn max_scroll(&self) -> Pixels {
        self.0.borrow().maximum()
    }
    pub fn follow_tail(&self) {
        let mut v = self.0.borrow_mut();
        v.sticky = true;
        v.follow = true;
        v.reveal = None;
    }
    pub fn is_following_tail(&self) -> bool {
        self.0.borrow().follow
    }
    pub fn pause_following_tail(&self) {
        self.0.borrow_mut().follow = false;
    }
    pub fn set_scroll_handler(
        &self,
        listener: impl Fn(&ListOffset, &mut Window, &mut App) + 'static,
    ) {
        self.0.borrow_mut().listener = Some(Rc::new(listener));
    }
    pub fn scroll_to(&self, mut anchor: ListOffset) {
        let mut v = self.0.borrow_mut();
        v.follow = false;
        v.reveal = None;
        anchor.item_ix = anchor.item_ix.min(v.count.saturating_sub(1));
        v.anchor = anchor;
        v.anchor_ratio = None;
    }
    pub fn scroll_by(&self, delta: Pixels) {
        self.0.borrow_mut().move_by(delta);
    }
    pub fn scroll_to_reveal_item(&self, index: usize) {
        let mut v = self.0.borrow_mut();
        if index >= v.count {
            return;
        }
        v.follow = false;
        v.reveal = Some(index);
    }
    pub fn reset(&self, count: usize) {
        self.reset_rows(count, None);
    }
    pub fn reset_with_uniform_height(&self, count: usize, h: Pixels) {
        self.reset_rows(count, Some(h.max(px(1.))));
    }
    fn reset_rows(&self, count: usize, fixed: Option<Pixels>) {
        let mut v = self.0.borrow_mut();
        v.first = 0;
        v.rows.clear();
        v.reveal = None;
        v.fixed = fixed;
        v.count = count;
        v.anchor = ListOffset::default();
        v.anchor_ratio = None;
        v.measured.clear();
        if fixed.is_none() {
            v.measured.resize(count, None);
        }
        v.sum = px(0.);
        v.measured_rows = 0;
    }
    pub fn remeasure_items(&self, range: Range<usize>) {
        let mut v = self.0.borrow_mut();
        if v.fixed.is_none() {
            if range.contains(&v.anchor.item_ix)
                && let Some(h) = v.measured.get(v.anchor.item_ix).copied().flatten()
                && h > px(0.)
            {
                v.anchor_ratio = Some(v.anchor.offset_in_item / h);
            }
            for n in range.start..range.end.min(v.count) {
                v.measure(n, None);
            }
        }
    }
    pub fn splice(&self, range: Range<usize>, count: usize) {
        self.remeasure_items(range.clone());
        let mut v = self.0.borrow_mut();
        if v.fixed.is_none() {
            v.measured
                .splice(range.clone(), std::iter::repeat_n(None, count));
        }
        v.count = v.count + count - range.len();
        let ix = v.anchor.item_ix;
        let next = if ix >= range.end {
            ix + count - range.len()
        } else if ix >= range.start {
            ix.min(range.start + count)
        } else {
            ix
        };
        v.anchor.item_ix = next.min(v.count.saturating_sub(1));
        v.rows.clear();
        v.reveal = None;
    }
    #[cfg(feature = "test-support")]
    pub fn measure_all(self) -> Self {
        self.0.borrow_mut().margin = px(f32::INFINITY);
        self
    }
    fn wheel(&self, e: &ScrollWheelEvent, w: &mut Window, cx: &mut App, owner: EntityId) {
        let mut v = self.0.borrow_mut();
        let mut delta = e.delta.pixel_delta(w.line_height());
        if v.right > px(0.) && e.modifiers.shift && delta.x == px(0.) {
            delta = point(delta.y, px(0.));
        }
        let horizontal = (v.horizontal + delta.x).clamp(-v.right, px(0.));
        let moved = v.move_by(-delta.y) || horizontal != v.horizontal;
        v.horizontal = horizontal;
        let applied = v.anchor;
        let notify = v.listener.clone();
        drop(v);
        // A reader can request older messages even at the first loaded row.
        if let Some(handler) = notify
            && (moved || delta.y != px(0.))
        {
            handler(&applied, w, cx);
        }
        if moved {
            w.invalidate(owner);
            cx.stop_propagation();
        }
    }
}

type MakeRow = dyn FnMut(usize, &mut Window, &mut App) -> AnyElement;
pub struct VirtualList {
    state: ListState,
    style: StyleRefinement,
    row: Box<MakeRow>,
    content_width: Pixels,
}

pub fn list<E: IntoElement>(
    state: ListState,
    mut row: impl FnMut(usize, &mut Window, &mut App) -> E + 'static,
) -> VirtualList {
    VirtualList {
        state,
        style: StyleRefinement::default(),
        row: Box::new(move |ix, w, cx| row(ix, w, cx).into_any_element()),
        content_width: px(0.),
    }
}
impl Styled for VirtualList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
struct Item {
    element: AnyElement,
    y: Pixels,
    height: Pixels,
}

impl VirtualList {
    pub fn content_width(mut self, width: Pixels) -> Self {
        self.content_width = width;
        self
    }

    fn build(
        &mut self,
        bounds: Bounds<Pixels>,
        layout: LayoutId,
        w: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let padding = w.vertical_padding(layout);
        let top = bounds.top() + padding.0;
        let bottom = bounds.bottom() - padding.1;
        let mut state = self.state.0.borrow_mut();
        if state.fixed.is_none() && state.bounds.size.width != bounds.size.width {
            state.measured.fill(None);
            state.sum = px(0.);
            state.measured_rows = 0;
        }
        state.bounds = bounds;
        state.padding = padding.0 + padding.1;
        if bounds.is_empty() || state.count == 0 {
            state.rows.clear();
            return vec![];
        }
        let width = bounds.size.width.max(self.content_width);
        state.right = width - bounds.size.width;
        state.horizontal = state.horizontal.max(-state.right);
        let x = bounds.left() + state.horizontal;
        let count = state.count;
        let mut anchor = state.anchor;
        let mut from_bottom = state.follow;
        let margin = state.margin;
        if from_bottom {
            anchor.item_ix = count;
        }
        if let Some(item) = state.reveal.take() {
            let current = state.bounds_for(item);
            if current.map_or(item <= anchor.item_ix, |b| b.top() < top) {
                anchor = ListOffset {
                    item_ix: item,
                    offset_in_item: px(0.),
                };
            } else if current.is_none_or(|b| b.bottom() > bottom) {
                from_bottom = true;
                anchor.item_ix = item + 1;
            }
        }
        let fixed = state.fixed;
        let ratio = state.anchor_ratio.take();
        drop(state);

        let make = |ix: usize, w: &mut Window, cx: &mut App| {
            let scope = w.scope;
            w.scope = element::fingerprint((scope, ix));
            let mut element = (self.row)(ix, w, cx);
            let size = element.layout_as_root(
                size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
                w,
                cx,
            );
            w.scope = scope;
            if fixed.is_none() {
                self.state.0.borrow_mut().measure(ix, Some(size.height));
            }
            Item {
                element,
                height: fixed.unwrap_or(size.height),
                y: px(0.),
            }
        };
        let mut make = make;
        let mut first = anchor.item_ix.min(count);
        let mut next = first;
        let mut y = if from_bottom {
            bottom
        } else {
            top - anchor.offset_in_item
        };
        let mut end = y;
        let mut rows = VecDeque::new();
        // Place forward around the reader. Backfill a short last page, or
        // start directly from the end for a conversation that follows output.
        while next < count && end < bounds.bottom() + margin {
            let mut item = make(next, w, cx);
            if first == next
                && !from_bottom
                && let Some(ratio) = ratio
            {
                y = top - item.height * ratio;
                end = y;
            }
            item.y = end;
            end += item.height;
            rows.push_back(item);
            next += 1;
        }
        if next == count && end < bottom {
            let gap = bottom - end;
            y += gap;
            for item in &mut rows {
                item.y += gap;
            }
        }
        while first > 0 && y > bounds.top() - margin {
            first -= 1;
            let mut item = make(first, w, cx);
            y -= item.height;
            item.y = y;
            rows.push_front(item);
        }
        let mut state = self.state.0.borrow_mut();
        if first == 0 && y > top && (next < count || state.align == ListAlignment::Top) {
            let gap = y - top;
            for item in &mut rows {
                item.y -= gap;
            }
        }
        state.first = first;
        state.rows.clear();
        state.rows.extend(
            rows.iter()
                .map(|row| Bounds::new(point(x, row.y), size(width, row.height))),
        );
        if let Some((ix, row)) = rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.y + row.height > top)
        {
            state.anchor = ListOffset {
                item_ix: first + ix,
                offset_in_item: (top - row.y).max(px(0.)),
            };
        } else {
            state.anchor = ListOffset {
                item_ix: first.min(count - 1),
                offset_in_item: px(0.),
            };
        }
        drop(state);
        let mut visible = Vec::with_capacity(rows.len());
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            for mut item in rows {
                if item.y + item.height <= bounds.top() || item.y >= bounds.bottom() {
                    continue;
                }
                item.element.prepaint_at(point(x, item.y), w, cx);
                visible.push(item.element);
            }
        });
        visible
    }
}
impl Element for VirtualList {
    type Layout = LayoutId;
    type Geometry = Vec<AnyElement>;
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, LayoutId) {
        let id = w.request_layout(self.style.layout.clone(), [], cx);
        (id, id)
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        id: &mut LayoutId,
        w: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        self.build(b, *id, w, cx)
    }
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut LayoutId,
        visible: &mut Vec<AnyElement>,
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut rules = Rules::default();
        let state = self.state.clone();
        let owner = w.current_view();
        rules.add(Stage::Bubble, move |event, w, cx| {
            state.wheel(event, w, cx, owner)
        });
        let parent = w.frame.parent;
        let key = w.auto_id();
        w.frame.parent = Some(w.frame.regions.len());
        w.frame.regions.push(Region {
            owner,
            parent,
            bounds,
            key,
            clipped: bounds.intersect(&w.mask.bounds),
            rules: Rc::new(rules),
            cursor: None,
        });
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            for item in visible {
                item.paint(w, cx);
            }
        });
        w.frame.parent = parent;
    }
}
