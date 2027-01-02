//! A column of text lines that builds only the ones on screen.
//!
//! An edit or a command's output can run to thousands of lines. Shaping gives
//! each line's height once; a frame then places the few that are visible.
use std::{cell::RefCell, ops::Range, rc::Rc};
use vorkui::{
    AnyElement, App, AvailableSpace, Bounds, Display, Element, LayoutId, Pixels, ShapedLine, Style,
    StyledText, TextStyle, Window, point, px, size,
};

/// Layout asks for the narrowest, widest and final widths.
const WIDTHS: usize = 4;

/// Kept with the text it measures, across frames.
#[derive(Default)]
pub(super) struct LineMeasurements(RefCell<Measured>);

#[derive(Default)]
struct Measured {
    style: Option<(TextStyle, Pixels)>,
    shaped: Rc<Vec<ShapedLine>>,
    /// For each width, the visual rows above each line and below the last.
    rows: Vec<(Option<Pixels>, Rc<Vec<usize>>)>,
}

impl Measured {
    fn rows(&mut self, limit: Option<Pixels>) -> Rc<Vec<usize>> {
        if let Some((_, rows)) = self.rows.iter().find(|(width, _)| *width == limit) {
            return rows.clone();
        }
        let mut total = 0;
        let rows: Vec<_> = std::iter::once(0)
            .chain(self.shaped.iter().map(|line| {
                total += match limit {
                    Some(limit) if line.width() > limit => line.rows_within(limit),
                    _ => 1,
                };
                total
            }))
            .collect();
        let rows = Rc::new(rows);
        if self.rows.len() == WIDTHS {
            self.rows.remove(0);
        }
        self.rows.push((limit, rows.clone()));
        rows
    }
}

pub(super) struct LineColumn {
    measurements: Rc<LineMeasurements>,
    /// Width each line gives to its padding, number and sign.
    inset: Pixels,
    text: Box<dyn Fn() -> Vec<String>>,
    build: Box<dyn Fn(usize) -> AnyElement>,
    leading: Pixels,
    children: Vec<AnyElement>,
}

impl LineColumn {
    /// `text` is read when the lines are first measured or their font changes.
    /// `build` must draw line `n` as that text, wrapped beside the inset.
    pub(super) fn new(
        measurements: Rc<LineMeasurements>,
        inset: Pixels,
        text: impl Fn() -> Vec<String> + 'static,
        build: impl Fn(usize) -> AnyElement + 'static,
    ) -> Self {
        Self {
            measurements,
            inset,
            text: Box::new(text),
            build: Box::new(build),
            leading: px(0.),
            children: Vec::new(),
        }
    }
}

/// The lines whose rows touch `visible`, counted in rows from the top.
fn visible_lines(rows: &[usize], visible: Range<f32>) -> Range<usize> {
    let lines = rows.len() - 1;
    let start = rows[1..].partition_point(|bottom| *bottom as f32 <= visible.start);
    let end = rows[..lines].partition_point(|top| (*top as f32) < visible.end);
    start..end.max(start)
}

impl Element for LineColumn {
    type Layout = ();
    type Geometry = ();

    fn request_layout(&mut self, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let style = window.text_style();
        self.leading = window.line_height();
        {
            let mut measured = self.measurements.0.borrow_mut();
            let key = (style, window.rem_size());
            if measured.style.as_ref() != Some(&key) {
                let shaped = (self.text)()
                    .into_iter()
                    .map(|line| StyledText::new(line).shape(&key.0, window))
                    .collect();
                *measured = Measured {
                    style: Some(key),
                    shaped: Rc::new(shaped),
                    rows: Vec::new(),
                };
            }
        }
        let (measurements, inset, leading) = (self.measurements.clone(), self.inset, self.leading);
        let style = Style {
            display: Display::Block,
            ..Default::default()
        };
        let id = window.measure_content(style, move |width| {
            let mut measured = measurements.0.borrow_mut();
            let limit = width.map(|width| (width - inset).max(px(0.)));
            let rows = *measured.rows(limit).last().unwrap();
            let width = width.unwrap_or_else(|| {
                let widest = measured.shaped.iter().map(ShapedLine::width);
                inset + widest.fold(px(0.), Pixels::max).ceil()
            });
            size(width, leading * rows as f32)
        });
        (id, ())
    }

    fn prepaint(&mut self, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        // Bounds snap to device pixels. Keep the measured breaks when the width
        // only moved by that much, so a line that fit never wraps.
        let device = px(1. / window.scale_factor());
        let limit = (bounds.size.width - self.inset).max(px(0.));
        let rows = {
            let mut measured = self.measurements.0.borrow_mut();
            let near = measured
                .rows
                .iter()
                .rev()
                .filter_map(|(width, _)| *width)
                .find(|width| (*width - limit).abs() <= device);
            measured.rows(Some(near.unwrap_or(limit)))
        };
        let mask = window.content_mask().bounds.intersect(&bounds);
        self.children.clear();
        if mask.size.height <= px(0.) {
            return;
        }
        let visible = (mask.top() - bounds.top()) / self.leading
            ..(mask.bottom() - bounds.top()) / self.leading;
        for line in visible_lines(&rows, visible) {
            let mut child = (self.build)(line);
            child.layout_as_root(
                size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::MinContent,
                ),
                window,
                cx,
            );
            let top = bounds.top() + self.leading * rows[line] as f32;
            child.prepaint_at(point(bounds.left(), top), window, cx);
            self.children.push(child);
        }
    }

    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_that_touch_the_viewport_are_built() {
        // One row, three wrapped rows, then two single rows.
        let rows = [0, 1, 4, 5, 6];
        assert_eq!(visible_lines(&rows, 0. ..6.), 0..4);
        assert_eq!(visible_lines(&rows, 0. ..1.), 0..1);
        assert_eq!(visible_lines(&rows, 2. ..3.), 1..2);
        assert_eq!(visible_lines(&rows, 3.5..4.5), 1..3);
        assert_eq!(visible_lines(&rows, 5. ..6.), 3..4);
        assert_eq!(visible_lines(&[0], 0. ..6.), 0..0);
    }
}
