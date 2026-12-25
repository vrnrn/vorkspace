//! The part of a step below its caption: a diff, a new file, or a command.
use super::TranscriptView;
use crate::syntax::{HighlightedDocument, highlight};
use std::rc::Rc;
use vorkspace_core::tool::{
    CommandRun, DiffLine, FileChange, LineKind, ToolCall, ToolDetail, ToolState,
};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Div, Role, StyledText, div, prelude::*, px};

/// Lines shown before the reader asks for the rest.
const DIFF_LINES: usize = 14;
const FILE_LINES: usize = 8;
const COMMAND_LINES: usize = 6;
const OUTPUT_LINES: usize = 10;
const TEXT_LINES: usize = 40;
/// Colouring runs while a row paints, so a very long file stays plain.
const COLORED_LINES: usize = 1_500;

pub(super) struct ToolBody {
    detail: Option<ToolDetail>,
    running: bool,
    /// One per changed file, or the command itself.
    colors: Vec<Option<HighlightedDocument>>,
}

/// Only visible rows build a body. It lasts until its call or view changes.
pub(super) struct CachedBody {
    version: (usize, usize, bool, ToolState, bool),
    body: Rc<ToolBody>,
}

impl TranscriptView {
    pub(super) fn tool_body(&mut self, call: &ToolCall, start: usize) -> Rc<ToolBody> {
        let version = (
            call.input.len(),
            call.output.len(),
            call.display.is_some(),
            call.state.clone(),
            self.tool_details.contains(&start),
        );
        if let Some(cached) = self.tool_bodies.get(&start)
            && cached.version == version
        {
            return cached.body.clone();
        }
        let body = Rc::new(ToolBody::new(call, version.4));
        self.tool_bodies.insert(
            start,
            CachedBody {
                version,
                body: body.clone(),
            },
        );
        body
    }
}

/// The lines a change shows: all of them, or the first few.
fn change_lines(change: &FileChange, open: bool) -> &[DiffLine] {
    // A mark above the first shown line adds nothing.
    let lines = match change.lines.split_first() {
        Some((first, rest)) if first.kind == LineKind::Gap => rest,
        _ => &change.lines,
    };
    let limit = if change.created {
        FILE_LINES
    } else {
        DIFF_LINES
    };
    // One hidden line costs as much room as the control that reveals it.
    if open || lines.len() <= limit + 1 {
        lines
    } else {
        &lines[..limit]
    }
}

fn colored(text: &str, line: usize, colors: Option<&HighlightedDocument>) -> Div {
    // An empty line still takes its height.
    let shown = if text.is_empty() { " " } else { text };
    let styles = colors
        .filter(|_| !text.is_empty())
        .map(|colors| colors.styles(line))
        .unwrap_or_default();
    div().min_w_0().flex_1().child(
        StyledText::new(shown.to_owned()).with_highlights(
            styles
                .into_iter()
                .filter(|(range, _)| range.end <= shown.len()),
        ),
    )
}

impl ToolBody {
    fn new(call: &ToolCall, open: bool) -> Self {
        let detail = call.detail();
        let color = |text: String, language: &str| {
            (text.lines().count() <= COLORED_LINES)
                .then(|| highlight(&text, language))
                .flatten()
        };
        let colors = match &detail {
            Some(ToolDetail::Changes(changes)) => changes
                .iter()
                .map(|change| {
                    let text: String = change_lines(change, open)
                        .iter()
                        .map(|line| format!("{}\n", line.text))
                        .collect();
                    let extension = change.path.rsplit('/').next().unwrap_or_default();
                    let extension = extension.rsplit_once('.').map_or("text", |(_, ext)| ext);
                    color(text, extension)
                })
                .collect(),
            Some(ToolDetail::Command(run)) => vec![color(format!("{}\n", run.command), "sh")],
            _ => Vec::new(),
        };
        Self {
            detail,
            running: call.state == ToolState::Running,
            colors,
        }
    }

    pub(super) fn detail(&self) -> Option<&ToolDetail> {
        self.detail.as_ref()
    }

    /// Whether the short form leaves anything out.
    pub(super) fn cuts(&self) -> bool {
        self.hidden() > 0
    }

    fn hidden(&self) -> usize {
        match &self.detail {
            Some(ToolDetail::Changes(changes)) => changes
                .iter()
                .map(|change| change_lines(change, true).len() - change_lines(change, false).len())
                .sum(),
            Some(ToolDetail::Command(run)) => {
                over(run.command.lines().count(), COMMAND_LINES)
                    + over(run.output.lines().count(), OUTPUT_LINES)
            }
            Some(ToolDetail::Output(text)) => over(text.lines().count(), TEXT_LINES),
            None => 0,
        }
    }

    /// `+53 −9`, `29 lines` or `exit 1 · 125ms` at the end of the caption.
    pub(super) fn trailing(&self, failed: bool) -> Option<AnyElement> {
        let base = || {
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(px(12.))
                .font_features(crate::panel_kit::tabular())
                .text_color(content(0.5))
        };
        match self.detail.as_ref()? {
            ToolDetail::Changes(changes) => {
                let added: usize = changes.iter().map(|change| change.added).sum();
                let removed: usize = changes.iter().map(|change| change.removed).sum();
                Some(if changes.iter().all(|change| change.created) {
                    let unit = if added == 1 { "line" } else { "lines" };
                    base().child(format!("{added} {unit}")).into_any_element()
                } else {
                    base().children(counts(added, removed)).into_any_element()
                })
            }
            ToolDetail::Command(run) => {
                let mut facts = Vec::new();
                if let Some(code) = run.exit.filter(|code| *code != 0) {
                    facts.push(format!("exit {code}"));
                }
                if let Some(ms) = run.duration_ms {
                    facts.push(if ms < 1_000 {
                        format!("{ms}ms")
                    } else {
                        vorkspace_core::time::short_duration(ms)
                    });
                }
                (!facts.is_empty()).then(|| {
                    base()
                        .when(failed, |d| d.text_color(danger()))
                        .child(facts.join(" · "))
                        .into_any_element()
                })
            }
            ToolDetail::Output(_) => None,
        }
    }

    pub(super) fn render(
        &self,
        start: usize,
        open: bool,
        cx: &mut Context<TranscriptView>,
    ) -> AnyElement {
        let body = div()
            .w_full()
            .min_w_0()
            .py(px(6.))
            .flex()
            .flex_col()
            .font_family(vorkspace_ui::fonts::FIXED_FONT)
            .text_size(px(12.))
            .line_height(px(20.))
            .text_color(content(0.75));
        let hidden = self.hidden();
        let body = match &self.detail {
            Some(ToolDetail::Changes(changes)) => {
                body.children(changes.iter().enumerate().map(|(index, change)| {
                    self.change(
                        change,
                        self.colors.get(index).and_then(Option::as_ref),
                        changes.len() > 1,
                        open,
                    )
                }))
            }
            Some(ToolDetail::Command(run)) => self.command(body, run, open),
            Some(ToolDetail::Output(text)) => {
                let lines: Vec<_> = text.lines().collect();
                let shown = if open {
                    lines.len()
                } else {
                    lines.len() - over(lines.len(), TEXT_LINES)
                };
                body.child(div().px_3().min_w_0().child(lines[..shown].join("\n")))
            }
            None => body,
        };
        body.when(hidden > 0, |d| {
            d.child(
                div()
                    .id(("tool-more", start))
                    .debug_selector(move || format!("tool-more-{start}"))
                    .role(Role::Button)
                    .map(tab_reachable)
                    .aria_expanded(open)
                    .px_3()
                    .pt_1()
                    .font_family(vorkspace_ui::fonts::UI)
                    .text_color(content(0.45))
                    .cursor_pointer()
                    .hover(|s| s.text_color(content(0.9)))
                    .child(if open {
                        "Show less".to_owned()
                    } else {
                        let unit = if hidden == 1 { "line" } else { "lines" };
                        format!("{hidden} more {unit} · Show all")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_tool_details(start, cx);
                    })),
            )
        })
        .into_any_element()
    }

    fn change(
        &self,
        change: &FileChange,
        colors: Option<&HighlightedDocument>,
        named: bool,
        open: bool,
    ) -> AnyElement {
        let lines = change_lines(change, open);
        let digits = lines
            .iter()
            .filter_map(|line| line.number)
            .max()
            .map_or(0, |number| number.to_string().len());
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when(named, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .gap_2()
                        .font_family(vorkspace_ui::fonts::UI)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(content(0.6))
                                .child(change.path.clone()),
                        )
                        .children(counts(change.added, change.removed)),
                )
            })
            .children(lines.iter().enumerate().map(|(index, line)| {
                let (sign, color) = match line.kind {
                    _ if change.created => ("", None),
                    LineKind::Added => ("+", Some(success())),
                    LineKind::Removed => ("−", Some(danger())),
                    LineKind::Same | LineKind::Gap => ("", None),
                };
                if line.kind == LineKind::Gap {
                    return div()
                        .px_3()
                        .text_color(content(0.35))
                        .child("⋯")
                        .into_any_element();
                }
                div()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .flex()
                    .when_some(color, |d, color| d.bg(color.opacity(0.1)))
                    .when(digits > 0, |d| {
                        d.child(
                            div()
                                .w(px(8. * digits as f32 + 8.))
                                .flex_shrink_0()
                                .pr_2()
                                .flex()
                                .justify_end()
                                .text_color(content(0.35))
                                .child(line.number.map(|n| n.to_string()).unwrap_or_default()),
                        )
                    })
                    .when(!change.created, |d| {
                        d.child(
                            div()
                                .w(px(16.))
                                .flex_shrink_0()
                                .when_some(color, |d, color| d.text_color(color))
                                .child(sign),
                        )
                    })
                    .child(colored(&line.text, index, colors))
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn command(&self, body: Div, run: &CommandRun, open: bool) -> Div {
        let colors = self.colors.first().and_then(Option::as_ref);
        let command: Vec<_> = run.command.lines().collect();
        let shown = if open {
            command.len()
        } else {
            command.len() - over(command.len(), COMMAND_LINES)
        };
        let output: Vec<_> = run.output.lines().collect();
        // A command's end says how it went.
        let from = if open {
            0
        } else {
            over(output.len(), OUTPUT_LINES)
        };
        body.child(
            div()
                .px_3()
                .min_w_0()
                .flex()
                .flex_col()
                .text_color(content(0.95))
                .children(command[..shown].iter().enumerate().map(|(index, line)| {
                    div()
                        .flex()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(16.))
                                .flex_shrink_0()
                                .text_color(content(0.4))
                                .child(if index == 0 { "$" } else { "" }),
                        )
                        .child(colored(line, index, colors))
                })),
        )
        .when(!output.is_empty(), |d| {
            d.child(
                div()
                    .mt(px(6.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(content(0.07))
                    .px_3()
                    .min_w_0()
                    .text_color(content(0.65))
                    .child(output[from..].join("\n")),
            )
        })
        .when(output.is_empty() && !self.running, |d| {
            d.child(div().px_3().text_color(content(0.4)).child("No output"))
        })
    }
}

fn over(count: usize, limit: usize) -> usize {
    // One hidden line costs as much room as the control that reveals it.
    if count <= limit + 1 { 0 } else { count - limit }
}

fn counts(added: usize, removed: usize) -> Vec<AnyElement> {
    [(added, "+", success()), (removed, "−", danger())]
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, sign, color)| {
            div()
                .flex_shrink_0()
                .text_color(color)
                .child(format!("{sign}{count}"))
                .into_any_element()
        })
        .collect()
}
