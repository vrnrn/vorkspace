//! The part of a step below its caption: a diff, a new file, or a command.
use super::TranscriptView;
use crate::syntax::{HighlightedDocument, highlight};
use std::rc::Rc;
use vorkspace_core::tool::{
    CommandRun, DiffLine, FileChange, LineKind, ToolCall, ToolDetail, ToolState,
};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Div, Role, StyledText, div, prelude::*, px};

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

/// A mark above the first line adds nothing.
fn change_lines(change: &FileChange) -> &[DiffLine] {
    match change.lines.split_first() {
        Some((first, rest)) if first.kind == LineKind::Gap => rest,
        _ => &change.lines,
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
            (open && text.lines().count() <= COLORED_LINES)
                .then(|| highlight(&text, language))
                .flatten()
        };
        let colors = match &detail {
            Some(ToolDetail::Changes(changes)) => changes
                .iter()
                .map(|change| {
                    let text: String = change_lines(change)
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
            ToolDetail::Call { .. } => None,
        }
    }

    /// What the step was asked to do in full, then its output behind its own toggle.
    pub(super) fn render(
        &self,
        start: usize,
        output_open: bool,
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
        let (body, output) = match &self.detail {
            Some(ToolDetail::Changes(changes)) => {
                let body = body.children(changes.iter().enumerate().map(|(index, change)| {
                    self.change(
                        change,
                        self.colors.get(index).and_then(Option::as_ref),
                        changes.len() > 1,
                    )
                }));
                return body.into_any_element();
            }
            Some(ToolDetail::Command(run)) => (body.child(self.command(run)), &run.output),
            Some(ToolDetail::Call { input, output }) => (
                body.when(!input.is_empty(), |d| {
                    d.child(div().px_3().min_w_0().child(input.clone()))
                }),
                output,
            ),
            None => return body.into_any_element(),
        };
        if output.is_empty() {
            return body
                .when(!self.running, |d| {
                    d.child(div().px_3().text_color(content(0.4)).child("No output"))
                })
                .into_any_element();
        }
        let count = output.lines().count();
        let unit = if count == 1 { "line" } else { "lines" };
        body.child(
            div()
                .id(("tool-output-toggle", start))
                .debug_selector(move || format!("tool-output-toggle-{start}"))
                .role(Role::Button)
                .map(tab_reachable)
                .aria_expanded(output_open)
                .aria_label(format!(
                    "{} output",
                    if output_open { "Hide" } else { "Show" }
                ))
                .mt(px(6.))
                .pt(px(6.))
                .px_3()
                .border_t_1()
                .border_color(content(0.07))
                .flex()
                .items_center()
                .gap_1p5()
                .font_family(vorkspace_ui::fonts::UI)
                .text_color(content(0.55))
                .cursor_pointer()
                .hover(|s| s.text_color(content(0.9)))
                .child(
                    icon(
                        if output_open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                    )
                    .text_color(content(0.4)),
                )
                .child("Output")
                .child(
                    div()
                        .text_color(content(0.4))
                        .child(format!("{count} {unit}")),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_tool_output(start, cx);
                })),
        )
        .when(output_open, |d| {
            d.child(
                div()
                    .debug_selector(move || format!("tool-output-{start}"))
                    .pt_1()
                    .px_3()
                    .min_w_0()
                    .text_color(content(0.65))
                    .child(output.clone()),
            )
        })
        .into_any_element()
    }

    fn change(
        &self,
        change: &FileChange,
        colors: Option<&HighlightedDocument>,
        named: bool,
    ) -> AnyElement {
        let lines = change_lines(change);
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

    fn command(&self, run: &CommandRun) -> Div {
        let colors = self.colors.first().and_then(Option::as_ref);
        div()
            .px_3()
            .min_w_0()
            .flex()
            .flex_col()
            .text_color(content(0.95))
            .children(run.command.lines().enumerate().map(|(index, line)| {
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
            }))
    }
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
