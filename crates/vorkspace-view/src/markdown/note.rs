//! Saved work notes are short, immutable and rendered outside the virtual
//! transcript. Prepare their formatting on the reader thread, once per page.
use super::*;
use vorkspace_model::markdown_model::parse_full;

pub struct Note(Vec<MarkdownRow>);

impl Note {
    pub fn prepare(text: &str) -> Option<Self> {
        // Leave ordinary notes on the plain text path, with their exact
        // whitespace. A pathological list or table also falls back intact.
        if text.len() > 8192
            || !text.contains(['*', '_', '`', '#', '~', '[', '|', '>', '-', '+', '.'])
        {
            return None;
        }
        let mut formatted = Vec::new();
        let mut styled = false;
        let mut budget = 128usize;
        for mut row in parse_full(text).blocks.iter().flat_map(|b| rows(&b.block)) {
            let cost = match &row.part {
                Part::Table { cells, .. } => cells.iter().map(Vec::len).sum::<usize>().max(1),
                _ => 1,
            };
            budget = budget.checked_sub(cost)?;
            styled |= row.indent != 0
                || row.quote != 0
                || match &row.part {
                    Part::Text { runs, heading } => {
                        *heading > 0 || runs.iter().any(|r| r.style != InlineStyle::default())
                    }
                    _ => true,
                };
            // A task can span many folders. Never guess paths from inline
            // code, or turn a sample diagram in a note into a render job.
            row.infer_file_links = false;
            formatted.push(row);
        }
        styled.then_some(Self(formatted))
    }

    pub fn render(&self, key: &str) -> Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(self.0.iter().enumerate().map(|(i, row)| {
                let block = match &row.part {
                    Part::Code { .. } | Part::Diagram { .. } => div()
                        .w_full()
                        .min_w_0()
                        .px_2()
                        .py_1()
                        .bg(content(0.05))
                        .text_color(content(0.82))
                        .font_family(vorkspace_ui::fonts::MONO)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(selection_text(row))
                        .into_any_element(),
                    _ => body(row, format!("{key}-{i}").into(), Tone::Normal),
                };
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .pt(px(if i == 0 { 0. } else { row.gap.min(9.) }))
                    .when(row.quote > 0, |d| {
                        d.pl_2().border_l_2().border_color(content(0.22))
                    })
                    .when(row.indent > 0, |d| {
                        d.pl(px(row.indent.saturating_sub(1).min(5) as f32 * 16.))
                            .child(
                                div()
                                    .min_w(px(22.))
                                    .flex_shrink_0()
                                    .line_height(px(24.))
                                    .text_size(px(14.))
                                    .text_color(content(0.78))
                                    .child(row.marker.clone().unwrap_or_default()),
                            )
                    })
                    .child(div().flex_1().min_w_0().child(block))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_notes_preserve_code_and_format_the_whole_report() {
        let note = Note::prepare("**Verified**\n\n### Frames\n\n|Mode|PNGs|\n|-|-|\n|Across|10|\n|Per second|5|\n\n- Reviewed `first.png`\n\n```sh\n  test -f first.png\n```").unwrap();
        assert_eq!(selection_text(&note.0[0]), "Verified");
        assert!(matches!(note.0[1].part, Part::Text { heading: 3, .. }));
        assert!(matches!(note.0[2].part, Part::Table { .. }));
        assert_eq!(
            selection_text(&note.0[2]),
            "Mode\tPNGs\nAcross\t10\nPer second\t5"
        );
        assert_eq!(note.0[3].marker.as_deref(), Some("•"));
        assert!(!note.0[3].infer_file_links);
        assert_eq!(selection_text(&note.0[4]), "  test -f first.png");
    }

    #[test]
    fn plain_text_and_excessive_layouts_stay_on_the_literal_path() {
        assert!(Note::prepare("In review → Done · File_name.rs\nNext line.").is_none());
        assert!(Note::prepare(&"- word\n".repeat(129)).is_none());
        assert!(Note::prepare(&"**fine** ".repeat(1024)).is_none());
    }
}
