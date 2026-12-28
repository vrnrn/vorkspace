use crate::*;
use std::{cell::RefCell, rc::Rc};
use taffy::Overflow;

#[derive(Default, Debug)]
struct Scroll {
    offset: Point<Pixels>,
    bounds: Bounds<Pixels>,
    limit: Point<Pixels>,
    children: Vec<Bounds<Pixels>>,
    reveal: Option<usize>,
    follow_once: bool,
    axes: (bool, bool),
}

#[derive(Default, Debug, Clone)]
pub struct ScrollHandle(Rc<RefCell<Scroll>>);
impl ScrollHandle {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn offset(&self) -> Point<Pixels> {
        self.0.borrow().offset
    }
    pub fn set_offset(&self, value: Point<Pixels>) {
        let mut state = self.0.borrow_mut();
        state.reveal = None;
        state.follow_once = false;
        state.offset = value;
    }
    pub fn max_offset(&self) -> Point<Pixels> {
        self.0.borrow().limit
    }
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }
    #[cfg(feature = "test-support")]
    pub fn children_count(&self) -> usize {
        self.0.borrow().children.len()
    }
    pub fn bounds_for_item(&self, i: usize) -> Option<Bounds<Pixels>> {
        let scroll = self.0.borrow();
        let mut bounds = *scroll.children.get(i)?;
        bounds.origin += scroll.offset;
        Some(bounds)
    }
    pub fn scroll_to_bottom(&self) {
        self.0.borrow_mut().follow_once = true;
    }
    pub fn scroll_to_item(&self, i: usize) {
        self.0.borrow_mut().reveal = Some(i);
    }
    pub(crate) fn place(
        &self,
        bounds: Bounds<Pixels>,
        content: Size<Pixels>,
        overflow: taffy::Point<Overflow>,
        items: impl Iterator<Item = Bounds<Pixels>>,
    ) -> Point<Pixels> {
        let mut s = self.0.borrow_mut();
        s.bounds = bounds;
        s.children.clear();
        s.children.extend(items);
        s.axes = (
            overflow.x == Overflow::Scroll,
            overflow.y == Overflow::Scroll,
        );
        let extent = (content - bounds.size).map(|v| v.max(px(0.)));
        s.limit = point(
            if s.axes.0 { extent.width } else { px(0.) },
            if s.axes.1 { extent.height } else { px(0.) },
        );
        if std::mem::take(&mut s.follow_once) {
            s.offset.y = -s.limit.y;
        }
        if let Some(i) = s.reveal.take()
            && let Some(item) = s.children.get(i).copied()
        {
            s.offset.x = visible(
                s.offset.x,
                bounds.left(),
                bounds.right(),
                item.left(),
                item.right(),
            );
            s.offset.y = visible(
                s.offset.y,
                bounds.top(),
                bounds.bottom(),
                item.top(),
                item.bottom(),
            );
        }
        s.offset = clamp(s.offset, s.limit);
        s.offset
    }
    pub(crate) fn reveal_bounds(&self, child: Bounds<Pixels>) -> bool {
        let mut s = self.0.borrow_mut();
        let bounds = s.bounds;
        // Painted bounds already include the current offset. If the control
        // exceeds the viewport, expose its leading edge.
        let dx = visible(
            px(0.),
            bounds.left(),
            bounds.right(),
            child.left(),
            child.right().min(child.left() + bounds.size.width),
        );
        // Leave a little room around the focused control when it fits,
        // including its focus indicator at the bottom of the window.
        let inset = if child.size.height + px(16.) <= bounds.size.height {
            px(8.)
        } else {
            px(0.)
        };
        let dy = visible(
            px(0.),
            bounds.top() + inset,
            bounds.bottom() - inset,
            child.top(),
            child.bottom().min(child.top() + bounds.size.height),
        );
        let next = clamp(s.offset + point(dx, dy), s.limit);
        if next == s.offset {
            return false;
        }
        s.offset = next;
        true
    }
    pub(crate) fn wheel(&self, event: &ScrollWheelEvent, line: Pixels) -> bool {
        let mut s = self.0.borrow_mut();
        let mut delta = event.delta.pixel_delta(line);
        if s.axes.0 && (!s.axes.1 || event.modifiers.shift) && delta.x == px(0.) {
            delta = point(delta.y, px(0.));
        }
        let next = clamp(s.offset + delta, s.limit);
        if next == s.offset {
            return false;
        }
        s.reveal = None;
        s.follow_once = false;
        s.offset = next;
        true
    }
}
fn visible(offset: Pixels, low: Pixels, high: Pixels, start: Pixels, end: Pixels) -> Pixels {
    if start + offset < low {
        low - start
    } else if end + offset > high {
        high - end
    } else {
        offset
    }
}
fn clamp(point: Point<Pixels>, limit: Point<Pixels>) -> Point<Pixels> {
    crate::point(
        point.x.clamp(-limit.x, px(0.)),
        point.y.clamp(-limit.y, px(0.)),
    )
}
