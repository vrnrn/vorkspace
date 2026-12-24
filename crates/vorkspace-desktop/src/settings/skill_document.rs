//! SkillsPage's independently scrolling document, without chat alignment or fades.
use crate::markdown::{self, MarkdownRow, Part, Tone};
use std::sync::Arc;
use vorkspace_model::markdown_model;
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, Context, ListAlignment, ListState, Render, Role, SharedString, Window, div, list,
    prelude::*, px,
};

pub(super) struct DocumentData {
    metadata: Option<String>,
    rows: Vec<MarkdownRow>,
    source: String,
    source_bounds: Vec<usize>,
}
impl DocumentData {
    pub(super) fn source(&self) -> &str {
        &self.source
    }

    /// Run on the file-reading worker, once per selected file.
    pub fn new(text: String) -> Arc<Self> {
        let (metadata, body) = frontmatter(&text);
        let rows = markdown_model::parse_full(body)
            .blocks
            .iter()
            .flat_map(|block| markdown::rows(&block.block))
            .collect();
        let source_bounds = source_bounds(&text);
        Arc::new(Self {
            metadata: metadata.map(str::to_owned),
            rows,
            source: text,
            source_bounds,
        })
    }
}

fn source_bounds(text: &str) -> Vec<usize> {
    const LINES_PER_ROW: usize = 24;
    let mut bounds = vec![0];
    let mut end = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        end += line.len();
        if (index + 1).is_multiple_of(LINES_PER_ROW) {
            bounds.push(end);
        }
    }
    if bounds.last().copied() != Some(end) {
        bounds.push(end);
    }
    bounds
}

pub(super) struct SkillDocument {
    data: Arc<DocumentData>,
    source: bool,
    metadata_open: bool,
    list: ListState,
}
impl SkillDocument {
    pub fn new(data: Arc<DocumentData>, source: bool) -> Self {
        let count = if source {
            data.source_bounds.len() - 1
        } else {
            data.rows.len() + usize::from(data.metadata.is_some())
        };
        Self {
            data,
            source,
            metadata_open: false,
            list: ListState::new(count, ListAlignment::Top, px(320.)),
        }
    }
    fn row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let frame = div().px_4().w_full().min_w_0();
        if self.source {
            let bounds = &self.data.source_bounds;
            let text = &self.data.source[bounds[ix]..bounds[ix + 1]];
            // The next row already starts on a new line.
            let text = if ix + 2 < bounds.len() {
                text.strip_suffix("\r\n")
                    .or_else(|| text.strip_suffix('\n'))
                    .unwrap_or(text)
            } else {
                text
            };
            let mut offset = 0;
            let headings: Vec<_> = text
                .split_inclusive('\n')
                .filter_map(|line| {
                    let start = offset;
                    offset += line.len();
                    let trimmed = line.trim_start_matches(' ');
                    let level = trimmed.bytes().take_while(|b| *b == b'#').count();
                    (line.len() - trimmed.len() <= 3
                        && (1..=6).contains(&level)
                        && trimmed[level..].starts_with(char::is_whitespace))
                    .then(|| {
                        (
                            start..offset,
                            vorkui::HighlightStyle {
                                color: Some(syntax_color("var(--color-markdown-heading)")),
                                ..Default::default()
                            },
                        )
                    })
                })
                .collect();
            return frame
                .pt(px(if ix == 0 { 12. } else { 0. }))
                .font_family(vorkspace_ui::fonts::MONO)
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(content(0.85))
                .child(vorkui::StyledText::new(SharedString::from(text)).with_highlights(headings))
                .into_any_element();
        }
        if ix == 0
            && let Some(metadata) = &self.data.metadata
        {
            return frame
                .pt_4()
                .pb_6()
                .child(
                    div()
                        .rounded(px(radius::SURFACE))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .child(
                            div()
                                .id("skill-metadata")
                                .debug_selector(|| "skill-metadata".into())
                                .role(Role::Button)
                                .map(vorkspace_ui::theme::tab_reachable)
                                .aria_label("Skill metadata")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(content(0.6))
                                .cursor_pointer()
                                .hover(|s| s.text_color(content(1.)))
                                .child(icon(
                                    if self.metadata_open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    14.,
                                ))
                                .child("Skill metadata")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.metadata_open = !this.metadata_open;
                                    this.list.remeasure_items(0..1);
                                    cx.notify();
                                })),
                        )
                        .when(self.metadata_open, |d| {
                            d.child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(content(0.1))
                                    .font_family(vorkspace_ui::fonts::MONO)
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .text_color(content(0.7))
                                    .child(metadata.clone()),
                            )
                        }),
                )
                .into_any_element();
        }
        let at = ix - usize::from(self.data.metadata.is_some());
        let row = &self.data.rows[at];
        let id: SharedString = format!("skill-document-row-{at}").into();
        let body = match &row.part {
            Part::Code { fence, lines } => fence
                .frame(lines)
                .id(id.clone())
                .overflow_x_scroll()
                .bg(content(0.03))
                .child(markdown::code_lines(fence, lines.clone(), None, ""))
                .into_any_element(),
            _ => markdown::body(row, id, Tone::Normal),
        };
        frame
            .pt(px(if at == 0 { 16. } else { row.gap }))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .gap_2()
                    .pl(px(row.indent as f32 * 16.))
                    .when(row.quote > 0, |d| {
                        d.border_l_2().border_color(content(0.15)).pl_3()
                    })
                    .when_some(row.marker.clone(), |d, marker| {
                        d.child(
                            div()
                                .w_4()
                                .flex_shrink_0()
                                .text_color(content(0.7))
                                .text_size(px(14.))
                                .line_height(px(24.))
                                .child(marker),
                        )
                    })
                    .child(div().min_w_0().flex_1().child(body)),
            )
            .into_any_element()
    }
}
impl Render for SkillDocument {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("skill-document")
            .debug_selector(|| "skill-document".into())
            .role(Role::Region)
            .aria_label(if self.source {
                "Skill source"
            } else {
                "Skill preview document"
            })
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix, _, cx| this.row(ix, cx)),
                )
                .size_full()
                .pb_5(),
            )
    }
}

fn frontmatter(text: &str) -> (Option<&str>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(first_end) = text.find('\n') else {
        return (None, text);
    };
    if text[..first_end].trim_end_matches('\r') != "---" {
        return (None, text);
    }
    let mut at = first_end + 1;
    for line in text[at..].split_inclusive('\n') {
        if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
            return (
                Some(text[first_end + 1..at].trim_end_matches(['\r', '\n'])),
                &text[at + line.len()..],
            );
        }
        at += line.len();
    }
    (None, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skill_header_is_collapsed_metadata_and_body_starts_at_the_heading() {
        let data = DocumentData::new(
            "\u{feff}---\r\nname: review\r\n...\r\n# Review\n\nInstructions".into(),
        );
        assert_eq!(data.metadata.as_deref(), Some("name: review"));
        assert!(matches!(data.rows[0].part, Part::Text { heading: 1, .. }));
        let view = SkillDocument::new(data, false);
        assert!(!view.metadata_open);
        assert_eq!(view.list.logical_scroll_top().item_ix, 0);
        assert!(frontmatter("---\nunterminated").0.is_none());
    }

    #[test]
    fn source_bounds_preserve_complete_utf8_and_partial_rows() {
        for text in [
            String::new(),
            "## café\r\n".repeat(24),
            format!("{}終", "\n".repeat(48)),
        ] {
            let bounds = source_bounds(&text);
            let chunks = bounds.windows(2).map(|pair| &text[pair[0]..pair[1]]);
            let lines: Vec<_> = text.split_inclusive('\n').collect();
            assert!(chunks.eq(lines.chunks(24).map(|lines| lines.concat())));
        }
    }
}
