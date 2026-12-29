use super::*;

pub(crate) fn search_background(current: bool) -> vorkui::Hsla {
    let mut color = if current {
        accent_color()
    } else {
        rgb(0xe2c08d).into()
    };
    color.a = if current { 0.62 } else { 0.46 };
    color
}
pub(crate) fn row_text(row: &MarkdownRow) -> String {
    match &row.part {
        Part::Text { runs, .. } => runs_text(runs).into_owned(),
        Part::Table { cells, .. } => cells
            .iter()
            .flatten()
            .flatten()
            .map(|r| r.text.as_str())
            .collect(),
        Part::Code { fence, lines } => fence.line_text(lines.clone()),
        Part::Math(text) => text.clone(),
        Part::Diagram { source, .. } => source.to_string(),
        Part::Rule => String::new(),
    }
}
/// Text runs and literal matches are both ordered and non-overlapping.
/// Advance once over both, keeping a match that continues into the next style.
fn split_marks(
    span: Range<usize>,
    hits: &mut std::iter::Peekable<impl Iterator<Item = Range<usize>>>,
    mut visit: impl FnMut(Range<usize>, bool),
) {
    let mut cursor = span.start;
    while let Some(hit) = hits.peek() {
        if hit.start >= span.end {
            break;
        }
        if cursor < hit.start {
            visit(cursor..hit.start, false);
            cursor = hit.start;
        }
        let end = hit.end.min(span.end);
        if cursor < end {
            visit(cursor..end, true);
            cursor = end;
        }
        if hit.end > span.end {
            return;
        }
        hits.next();
    }
    if cursor < span.end {
        visit(cursor..span.end, false);
    }
}

pub(crate) fn mark_row(row: &mut MarkdownRow, pattern: &regex::Regex, current: bool) {
    let mark = |runs: &mut Vec<InlineRun>| {
        let text = runs.iter().map(|r| r.text.as_str()).collect::<String>();
        let mut hits = pattern.find_iter(&text).map(|m| m.range()).peekable();
        if hits.peek().is_none() {
            return;
        }
        let mut marked = Vec::with_capacity(runs.len());
        let mut offset = 0;
        for mut run in runs.drain(..) {
            let end = offset + run.text.len();
            // A code chip is one clickable unit. Splitting its label would
            // also split the path that opens when the reader clicks it.
            if run.style.code {
                split_marks(offset..end, &mut hits, |_, matched| {
                    if matched {
                        run.style.search = Some(current);
                    }
                });
                marked.push(run);
                offset = end;
                continue;
            }
            split_marks(offset..end, &mut hits, |span, matched| {
                let mut style = run.style.clone();
                if matched {
                    style.search = Some(current);
                }
                marked.push(InlineRun {
                    text: run.text[span.start - offset..span.end - offset].to_owned(),
                    style,
                });
            });
            offset = end;
        }
        *runs = marked;
    };
    match &mut row.part {
        Part::Text { runs, .. } => mark(runs),
        Part::Table { cells, .. } => {
            for runs in cells.iter_mut().flatten() {
                mark(runs);
            }
        }
        _ => (),
    }
}

/// Compose matches with syntax colours, preserving gaps between syntax runs.
pub(crate) fn mark_styles(
    text: &str,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    search: Option<(&regex::Regex, bool)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some((pattern, current)) = search else {
        return styles;
    };
    let mut hits = pattern.find_iter(text).map(|m| m.range()).peekable();
    if hits.peek().is_none() {
        return styles;
    }
    let background = search_background(current);
    let mut result = Vec::with_capacity(styles.len() + 2);
    let mut append = |span, style: HighlightStyle| {
        split_marks(span, &mut hits, |range, matched| {
            let mut style = style;
            if matched {
                style.background_color = Some(background);
            }
            result.push((range, style));
        });
    };
    let mut offset = 0;
    for (range, style) in styles {
        if offset < range.start {
            append(offset..range.start, HighlightStyle::default());
        }
        offset = range.end;
        append(range, style);
    }
    append(offset..text.len(), HighlightStyle::default());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklist_text_survives_code_chips_search_and_copy() {
        let source = "- [ ] Recheck `src/scan.rs`\n- [x] Run **tests**\n- [x] `cargo fmt`";
        let tree = vorkspace_model::markdown_model::parse_full(source);
        let mut items = rows(&tree.blocks[0].block);
        let query = vorkspace_core::search::literal("scan").unwrap();
        let expected = ["☐ Recheck src/scan.rs", "☑ Run tests", "☑ cargo fmt"];
        assert_eq!(items.len(), expected.len());
        assert_eq!(report_text(source), expected.join("\n"));
        let raw_marker = vorkspace_core::search::message_pattern("[X]").unwrap();
        assert!(raw_marker.is_match(&row_text(&items[1])));
        assert!(!raw_marker.is_match(&row_text(&items[0])));
        for (item, expected) in items.iter_mut().zip(expected) {
            assert_eq!(row_text(item), expected);
            mark_row(item, &query, true);
            assert_eq!(selection_text(item), expected);
        }
    }

    #[test]
    fn matches_span_inline_styles_and_preserve_utf8_and_syntax() {
        let mut row = MarkdownRow {
            part: Part::Text {
                runs: vec![
                    InlineRun {
                        text: "Find ca".into(),
                        style: Default::default(),
                    },
                    InlineRun {
                        text: "fé here".into(),
                        style: vorkspace_model::markdown_model::InlineStyle {
                            bold: true,
                            ..Default::default()
                        },
                    },
                ],
                heading: 0,
            },
            indent: 0,
            quote: 0,
            marker: None,
            gap: 0.,
            infer_file_links: true,
        };
        mark_row(
            &mut row,
            &vorkspace_core::search::literal("café").unwrap(),
            true,
        );
        assert_eq!(row_text(&row), "Find café here");
        let Part::Text { runs, .. } = row.part else {
            unreachable!()
        };
        assert_eq!(
            runs.iter()
                .filter(|r| r.style.search.is_some())
                .map(|r| r.text.as_str())
                .collect::<String>(),
            "café"
        );
        let styles = mark_styles(
            "é needle",
            vec![(
                0..9,
                HighlightStyle {
                    color: Some(rgb(0xffffff).into()),
                    ..Default::default()
                },
            )],
            Some((&vorkspace_core::search::literal("needle").unwrap(), true)),
        );
        assert_eq!(styles.last().unwrap().0, 3..9);
        assert!(styles.last().unwrap().1.background_color.is_some());
    }

    #[test]
    fn adjacent_matches_cross_syntax_boundaries_without_losing_colour() {
        let text = "xéAéay";
        let pattern = vorkspace_core::search::literal("éa").unwrap();
        let color = Some(rgb(0xffffff).into());
        let styles = vec![(
            3..6,
            HighlightStyle {
                color,
                ..Default::default()
            },
        )];
        let marked = mark_styles(text, styles, Some((&pattern, false)));
        let mut cursor = 0;
        for (span, style) in marked {
            assert_eq!(span.start, cursor);
            assert!(text.is_char_boundary(span.end));
            assert!(span.end > cursor);
            assert_eq!(style.color.is_some(), span.start >= 3 && span.end <= 6);
            assert_eq!(
                style.background_color.is_some(),
                span.start >= 1 && span.end <= 7
            );
            cursor = span.end;
        }
        assert_eq!(cursor, text.len());
    }

    #[test]
    fn matching_part_of_a_file_keeps_one_openable_filename() {
        let mut row = MarkdownRow {
            part: Part::Text {
                runs: vec![InlineRun {
                    text: "signal.txt".into(),
                    style: vorkspace_model::markdown_model::InlineStyle {
                        code: true,
                        ..Default::default()
                    },
                }],
                heading: 0,
            },
            indent: 0,
            quote: 0,
            marker: None,
            gap: 0.,
            infer_file_links: true,
        };
        mark_row(
            &mut row,
            &vorkspace_core::search::literal("signal").unwrap(),
            true,
        );
        let Part::Text { runs, .. } = row.part else {
            unreachable!()
        };
        assert_eq!(runs.len(), 1);
        assert_eq!(code_link(&runs[0], true), Some("signal.txt"));
        assert_eq!(runs[0].style.search, Some(true));
    }
}
