//! Reuse stable text and collapsed tool heights across frames.
use super::*;

#[derive(PartialEq)]
struct LayoutStyle {
    text: vorkui::TextStyle,
    rem: Pixels,
    scale: f32,
    file_base: crate::file_link::Origin,
}

#[derive(Default)]
pub(super) struct Measurements {
    style: Option<LayoutStyle>,
    viewport: vorkui::Size<Pixels>,
    row_count: usize,
    rows: HashMap<usize, Pixels>,
    retained: HashMap<(usize, usize), Pixels>,
    #[cfg(test)]
    pub(super) fresh: usize,
}

impl Measurements {
    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.retained.clear();
    }

    pub(super) fn invalidate_last(&mut self, key: (usize, usize)) {
        self.retained.remove(&key);
    }

    pub(super) fn rebuild_tail(&mut self, old: &[UiRow], new: &[UiRow]) {
        self.rows.clear();
        if self.retained.is_empty() {
            return;
        }
        for (ix, row) in old.iter().enumerate() {
            if self.retained.contains_key(&row.key)
                && !new
                    .get(ix)
                    .is_some_and(|next| same_markdown_height(row, next))
            {
                self.retained.remove(&row.key);
            }
        }
    }

    pub(super) fn rebuilt(&mut self, row_count: usize) {
        self.row_count = row_count;
    }
}

impl TranscriptView {
    pub(super) fn begin_measurements(&mut self, window: &Window) {
        let style = LayoutStyle {
            text: window.text_style(),
            rem: window.rem_size(),
            scale: window.scale_factor(),
            file_base: self.file_source.clone(),
        };
        if self.measurements.style.as_ref() != Some(&style) {
            // VorkUI retains measured item heights independently of text styling.
            self.list.remeasure_items(0..self.list.item_count());
            self.measurements.style = Some(style);
            self.measurements.clear();
        }
        if self.measurements.viewport != self.viewport.size
            || self.measurements.row_count != self.rows.len()
        {
            // Removing closing rows can also change their neighbours' spacing.
            self.measurements.clear();
            self.measurements.viewport = self.viewport.size;
            self.measurements.row_count = self.rows.len();
        }
        self.measurements.rows.clear();
        for key in self.motions.keys() {
            self.measurements.retained.remove(key);
        }
    }

    fn stable_height(&self, row: &UiRow) -> bool {
        if self.motions.contains_key(&row.key) || !self.messages[row.message].attachments.is_empty()
        {
            return false;
        }
        match &row.body {
            Body::Plain(_) | Body::Markdown(_) => true,
            // A settled, collapsed command is one line. Its expanded content
            // and search preview resize independently of the source text.
            Body::Tool(call) => {
                call.state != ToolState::Running
                    && !self.tool_details.contains(&row.key.0)
                    && self
                        .search_match
                        .as_ref()
                        .is_none_or(|hit| hit.start != row.key.0)
            }
            _ => false,
        }
    }

    pub(super) fn measure_row_height(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pixels {
        // The viewport probe can discover a resize after render's follow pass.
        if self.measurements.viewport != self.viewport.size {
            self.measurements.clear();
            self.measurements.viewport = self.viewport.size;
        }
        if let Some(height) = self.measurements.rows.get(&ix) {
            return *height;
        }
        let key = self.rows[ix].key;
        let stable = self.stable_height(&self.rows[ix]);
        if stable && let Some(&height) = self.measurements.retained.get(&key) {
            self.measurements.rows.insert(ix, height);
            return height;
        }
        let mut row = self.row(ix, window, cx);
        let height = row
            .layout_as_root(
                size(
                    AvailableSpace::Definite(self.viewport.size.width),
                    AvailableSpace::MinContent,
                ),
                window,
                cx,
            )
            .height;
        #[cfg(test)]
        {
            self.measurements.fresh += 1;
        }
        self.measurements.rows.insert(ix, height);
        if stable {
            self.measurements.retained.insert(key, height);
        }
        height
    }
}

fn same_markdown_height(old: &UiRow, new: &UiRow) -> bool {
    if old.key != new.key
        || old.key.1 == 16
        || old.first
        || new.first
        || old.last != new.last
        || old.work
        || new.work
    {
        return false;
    }
    let (Body::Markdown(old), Body::Markdown(new)) = (&old.body, &new.body) else {
        return false;
    };
    if old.indent != new.indent
        || old.quote != new.quote
        || old.marker != new.marker
        || old.gap != new.gap
        || old.infer_file_links != new.infer_file_links
    {
        return false;
    }
    match (&old.part, &new.part) {
        (
            Part::Text { runs, heading },
            Part::Text {
                runs: next,
                heading: next_heading,
            },
        ) => runs == next && heading == next_heading,
        // Code never wraps. Only the first and last chunks have padding,
        // and only the first carries the label.
        (
            Part::Code { fence, lines },
            Part::Code {
                fence: next,
                lines: range,
            },
        ) => {
            lines == range
                && (lines.start != 0 || fence.label == next.label)
                && (lines.end == fence.lines.len()) == (range.end == next.lines.len())
        }
        (
            Part::Table {
                cells,
                columns,
                align,
                header,
                last,
            },
            Part::Table {
                cells: next_cells,
                columns: next_columns,
                align: next_align,
                header: next_header,
                last: next_last,
            },
        ) => {
            (header, last) == (next_header, next_last)
                && columns == next_columns
                && align == next_align
                && cells == next_cells
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
