//! Horizontal reorder geometry shared by title and file tabs.
use std::cmp::Ordering;
use vorkui::{Bounds, Pixels, ScrollHandle, px};

pub(crate) const REORDER_THRESHOLD: Pixels = px(4.);

pub(crate) fn tab_bounds(scroll: &ScrollHandle, count: usize) -> Option<Vec<Bounds<Pixels>>> {
    (0..count).map(|ix| scroll.bounds_for_item(ix)).collect()
}

pub(crate) fn reorder_slot(
    bounds: &[Bounds<Pixels>],
    from: usize,
    delta: Pixels,
) -> (Pixels, usize) {
    let start = bounds[from].left();
    let offset = delta.clamp(
        bounds[0].left() - start,
        bounds.last().unwrap().left() - start,
    );
    let distance = |bound: &Bounds<Pixels>| (bound.left() - start - offset).abs();
    let to = bounds
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            distance(a)
                .partial_cmp(&distance(b))
                .unwrap_or(Ordering::Equal)
        })
        .map_or(from, |(ix, _)| ix);
    (offset, to)
}

pub(crate) fn tab_shift(
    bounds: &[Bounds<Pixels>],
    from: usize,
    to: usize,
    offset: Pixels,
    ix: usize,
) -> Pixels {
    if ix == from {
        offset
    } else if from < ix && ix <= to {
        bounds[ix - 1].left() - bounds[ix].left()
    } else if to <= ix && ix < from {
        bounds[ix + 1].left() - bounds[ix].left()
    } else {
        px(0.)
    }
}
