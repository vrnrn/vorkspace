//! The part of a step below its caption: a diff, a new file, or a command.
use super::{
    TranscriptView,
    line_column::{LineColumn, LineMeasurements},
};
use crate::syntax::LazyHighlight;
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::Arc,
};
use vorkspace_core::tool::{
    CommandRun, DiffLine, FileChange, LineKind, ToolCall, ToolDetail, ToolPresentation, ToolState,
};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Div, Role, StyledText, div, prelude::*, px};

/// Colouring runs while a row paints, and opening the end of a file parses
/// everything above it, so a very long file stays plain.
const COLORED_LINES: usize = 1_500;
const PADDING: f32 = 12.;
/// The column for a change's sign or a command's prompt.
const SIGN: f32 = 16.;

pub(super) struct ToolBody {
    pub(super) shown: ToolPresentation,
    detail: Option<ToolDetail>,
    running: bool,
    /// One per changed file, or the command itself.
    colors: Vec<Option<RefCell<LazyHighlight>>>,
    /// The same, for line heights. Output comes last.
    lines: Vec<Rc<LineMeasurements>>,
    /// Split when first opened.
    output_lines: OnceCell<Rc<Vec<String>>>,
}

/// Keep bodies touched by the last paint. The original call is shared with
/// the row, so comparing an unchanged row takes only a pointer comparison.
pub(super) struct CachedBody {
    call: Arc<ToolCall>,
    source: crate::file_link::Origin,
    open: bool,
    seen: usize,
    body: Rc<ToolBody>,
}

impl TranscriptView {
    pub(super) fn retain_visible_tools(&mut self) {
        self.tool_bodies
            .retain(|_, cached| cached.seen == self.render_passes);
    }

    pub(super) fn tool_body(&mut self, call: &Arc<ToolCall>, start: usize) -> Rc<ToolBody> {
        let open = self.tool_details.contains(&start);
        // A rolling command tail can change every byte without growing.
        if let Some(cached) = self.tool_bodies.get_mut(&start)
            && cached.open == open
            && cached.source == self.file_source
            && &cached.call == call
        {
            cached.seen = self.render_passes;
            return cached.body.clone();
        }
        let body = Rc::new(ToolBody::new(call, open, self.file_link_base()));
        self.tool_bodies.insert(
            start,
            CachedBody {
                call: call.clone(),
                source: self.file_source.clone(),
                open,
                seen: self.render_passes,
                body: body.clone(),
            },
        );
        body
    }
}

/// Hide leading context gaps, but retain a gap that is the entire preview.
fn change_lines(change: &FileChange) -> &[DiffLine] {
    match change.lines.split_first() {
        Some((first, rest)) if first.kind == LineKind::Gap && !rest.is_empty() => rest,
        _ => &change.lines,
    }
}

/// An empty line still takes its height.
fn filled(text: &str) -> &str {
    if text.is_empty() { " " } else { text }
}

fn colored(text: &str, line: usize, colors: Option<&RefCell<LazyHighlight>>) -> Div {
    let shown = filled(text);
    let styles = colors
        .filter(|_| !text.is_empty())
        .map(|colors| colors.borrow_mut().styles(line))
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
    fn new(call: &ToolCall, open: bool, cwd: Option<&str>) -> Self {
        let shown = call.presentation_in(cwd);
        let detail = call.detail(&shown);
        let colors = match &detail {
            Some(ToolDetail::Changes(changes)) if open => changes
                .iter()
                .map(|change| {
                    let lines = change_lines(change);
                    if lines.len() > COLORED_LINES
                        || matches!(lines, [line] if line.kind == LineKind::Gap)
                    {
                        return None;
                    }
                    let mut text = String::new();
                    for line in lines {
                        text.push_str(&line.text);
                        text.push('\n');
                    }
                    let filename = change.path.rsplit('/').next().unwrap_or_default();
                    let extension = filename.rsplit_once('.').map_or("text", |(_, ext)| ext);
                    Some(RefCell::new(LazyHighlight::new(text, extension)))
                })
                .collect(),
            Some(ToolDetail::Command(run))
                if open && run.command.split('\n').nth(COLORED_LINES).is_none() =>
            {
                vec![Some(RefCell::new(LazyHighlight::new(
                    format!("{}\n", run.command),
                    "sh",
                )))]
            }
            _ => Vec::new(),
        };
        let columns = match &detail {
            Some(ToolDetail::Changes(changes)) => changes.len(),
            _ => 2,
        };
        Self {
            shown,
            detail,
            lines: (0..columns).map(|_| Rc::default()).collect(),
            output_lines: OnceCell::new(),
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
                // A trailing gap marks a clipped preview. Its line counts
                // describe the excerpt, not the size of the original edit.
                let clipped = changes.iter().any(|change| {
                    change
                        .lines
                        .last()
                        .is_some_and(|line| line.kind == LineKind::Gap)
                });
                let facts = base().when(clipped, |d| d.child("Preview"));
                Some(if clipped && added == 0 && removed == 0 {
                    facts.into_any_element()
                } else if changes.iter().all(|change| change.created) {
                    let unit = if added == 1 { "line" } else { "lines" };
                    facts.child(format!("{added} {unit}")).into_any_element()
                } else {
                    facts.children(counts(added, removed)).into_any_element()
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
        self: &Rc<Self>,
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
                let body = body.children(
                    changes
                        .iter()
                        .enumerate()
                        .map(|(index, change)| self.change(change, index, changes.len() > 1)),
                );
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
        let summary = if matches!(&self.detail, Some(ToolDetail::Command(run)) if run.truncated) {
            "Earlier output omitted".to_owned()
        } else {
            let count = output.lines().count();
            let unit = if count == 1 { "line" } else { "lines" };
            format!("{count} {unit}")
        };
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
                .child(div().text_color(content(0.4)).child(summary))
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
                    .child(self.output(output)),
            )
        })
        .into_any_element()
    }

    fn change_at(&self, index: usize) -> Option<&FileChange> {
        match &self.detail {
            Some(ToolDetail::Changes(changes)) => changes.get(index),
            _ => None,
        }
    }

    fn change(self: &Rc<Self>, change: &FileChange, index: usize, named: bool) -> AnyElement {
        let digits = change_lines(change)
            .iter()
            .filter_map(|line| line.number)
            .max()
            .map_or(0, |number| number.to_string().len());
        let number = if digits > 0 {
            8. * digits as f32 + 8.
        } else {
            0.
        };
        let sign = if change.created { 0. } else { SIGN };
        let (text, body) = (self.clone(), self.clone());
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
            .child(LineColumn::new(
                self.lines[index].clone(),
                px(2. * PADDING + number + sign),
                move || {
                    let lines = text.change_at(index).map(change_lines).unwrap_or_default();
                    lines.iter().map(|l| filled(&l.text).to_owned()).collect()
                },
                move |line| body.change_line(index, line, number),
            ))
            .into_any_element()
    }

    fn change_line(&self, index: usize, at: usize, number: f32) -> AnyElement {
        let Some(change) = self.change_at(index) else {
            return div().into_any_element();
        };
        let lines = change_lines(change);
        let line = &lines[at];
        let (sign, color) = match line.kind {
            _ if change.created => ("", None),
            LineKind::Added => ("+", Some(success())),
            LineKind::Removed => ("−", Some(danger())),
            LineKind::Same | LineKind::Gap => ("", None),
        };
        if line.kind == LineKind::Gap {
            return div()
                .px(px(PADDING))
                .text_color(content(0.35))
                .child(if lines.len() == 1 {
                    "Preview omitted"
                } else {
                    "⋯"
                })
                .into_any_element();
        }
        div()
            .w_full()
            .min_w_0()
            .px(px(PADDING))
            .flex()
            .when_some(color, |d, color| d.bg(color.opacity(0.1)))
            .when(number > 0., |d| {
                d.child(
                    div()
                        .w(px(number))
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
                        .w(px(SIGN))
                        .flex_shrink_0()
                        .when_some(color, |d, color| d.text_color(color))
                        .child(sign),
                )
            })
            .child(colored(
                &line.text,
                at,
                self.colors.get(index).and_then(Option::as_ref),
            ))
            .into_any_element()
    }

    fn command(self: &Rc<Self>, run: &CommandRun) -> Div {
        let lines: Rc<Vec<String>> = Rc::new(run.command.lines().map(str::to_owned).collect());
        let (text, body) = (lines.clone(), self.clone());
        div()
            .px(px(PADDING))
            .min_w_0()
            .flex()
            .flex_col()
            .text_color(content(0.95))
            .child(LineColumn::new(
                self.lines[0].clone(),
                px(SIGN),
                move || text.iter().map(|line| filled(line).to_owned()).collect(),
                move |at| {
                    div()
                        .w_full()
                        .flex()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(SIGN))
                                .flex_shrink_0()
                                .text_color(content(0.4))
                                .child(if at == 0 { "$" } else { "" }),
                        )
                        .child(colored(
                            &lines[at],
                            at,
                            body.colors.first().and_then(Option::as_ref),
                        ))
                        .into_any_element()
                },
            ))
    }

    fn output(&self, output: &str) -> LineColumn {
        let lines = self
            .output_lines
            .get_or_init(|| Rc::new(output.split('\n').map(str::to_owned).collect()))
            .clone();
        let text = lines.clone();
        LineColumn::new(
            self.lines[1].clone(),
            px(0.),
            move || text.iter().map(|line| filled(line).to_owned()).collect(),
            move |at| colored(&lines[at], at, None).into_any_element(),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn command(output: &str) -> Arc<ToolCall> {
        let mut call = ToolCall::new("run", "commandExecution");
        call.input = r#"{"command":"cargo check"}"#.into();
        call.output = output.into();
        Arc::new(call)
    }

    #[test]
    fn a_file_without_preview_keeps_its_gap_but_skips_highlighting() {
        let mut call = ToolCall::new("edit", "fileChange");
        call.display = Some(serde_json::json!({"files":[
            {"path":"one.rs","patch":"@@ -9 +9 @@\n+line"},
            {"path":"two.rs","patch":"@@ @@"}
        ]}));
        let body = ToolBody::new(&call, true, None);
        let Some(ToolDetail::Changes(files)) = body.detail() else {
            panic!("missing edits")
        };
        assert_eq!(change_lines(&files[0])[0].kind, LineKind::Added);
        assert_eq!(change_lines(&files[1])[0].kind, LineKind::Gap);
        assert!(body.colors[1].is_none());
    }

    #[test]
    fn a_rolling_output_can_change_without_growing() {
        let mut view = TranscriptView::new();
        let call = command("Checking a");
        let first = view.tool_body(&call, 1);
        assert!(Rc::ptr_eq(&first, &view.tool_body(&call, 1)));
        let second = view.tool_body(&command("Checking b"), 1);
        let Some(ToolDetail::Command(run)) = second.detail() else {
            panic!("missing command")
        };
        assert_eq!(run.output, "Checking b");
    }

    #[test]
    fn offscreen_tools_expire_after_a_missed_paint() {
        let mut view = TranscriptView::new();
        let call = command("done");
        let first = Rc::downgrade(&view.tool_body(&call, 1));
        let second = Rc::downgrade(&view.tool_body(&call, 2));
        view.retain_visible_tools();
        view.render_passes += 1;
        view.tool_body(&call, 2);
        view.retain_visible_tools();
        assert!(first.upgrade().is_none());
        assert!(second.upgrade().is_some());
    }

    #[test]
    fn hidden_tabs_release_expanded_tool_bodies() {
        let cx = &mut vorkui::TestAppContext::new();
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.visible(true, cx);
            view.tool_details.insert(3);
            let body = Rc::downgrade(&view.tool_body(&command("done"), 3));
            assert!(body.upgrade().is_some());
            view.visible(false, cx);
            assert!(body.upgrade().is_none());
            assert!(view.tool_details.contains(&3));
        });
    }
}
