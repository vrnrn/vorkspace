//! One step of work: a caption that opens to the edit, command or arguments.
use super::row_bodies::{GUTTER, GUTTER_LINE};
use super::{TranscriptView, tool_body};
use std::sync::Arc;
use vorkspace_core::tool::{CommandStep, ToolCall, ToolDetail, ToolPresentation, ToolState};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, FontWeight, Role, div, prelude::*, px};

pub(super) use tool_body::CachedBody;

/// Shell plumbing that says nothing about what a chained command was for.
fn is_noise(step: &CommandStep) -> bool {
    step.action == "Run"
        && matches!(
            step.command.split_whitespace().next(),
            Some("cd" | "pwd" | "echo" | "printf" | "true" | "false" | "sleep" | "clear")
        )
}

/// `git status --short` reads as `git status`; flags and paths are detail.
fn command_label(command: &str) -> String {
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or("");
    let program = program.rsplit('/').next().unwrap_or(program);
    match words.next() {
        Some(sub)
            if !sub.starts_with('-')
                && !sub.contains(['/', '.', '=', '\'', '"'])
                && sub.len() <= 16 =>
        {
            format!("{program} {sub}")
        }
        _ => program.to_owned(),
    }
}

/// What a chained command ran, without its plumbing: `git status, cargo test`.
fn chain_label(steps: &[CommandStep]) -> String {
    let mut labels: Vec<String> = Vec::new();
    for step in steps.iter().filter(|step| !is_noise(step)) {
        let label = match step.action {
            "Run" => command_label(&step.command),
            _ => {
                let name = step.target.rsplit('/').find(|part| !part.is_empty());
                format!("{} {}", step.action, name.unwrap_or(&step.target))
            }
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}

/// The nearest folders of a path outside the project. Opening still uses it all.
fn short_folder(folder: &str) -> String {
    let parts: Vec<_> = folder.split('/').filter(|part| !part.is_empty()).collect();
    if folder.starts_with('/') && parts.len() > 3 {
        format!("…/{}/", parts[parts.len() - 2..].join("/"))
    } else {
        format!("{folder}/")
    }
}

fn glyph(action: &str) -> &'static str {
    match action {
        "Edit" => "pencil-line",
        "Write" => "file-add",
        "Run" => "terminal",
        "Read" => "file",
        "List" => "folder",
        "Find" | "Search" => "search",
        _ => "wrench",
    }
}

fn state_label(state: &ToolState) -> &'static str {
    match state {
        ToolState::Running => "Running",
        ToolState::Completed => "Completed",
        ToolState::Failed => "Failed",
        ToolState::Cancelled => "Cancelled",
    }
}

impl TranscriptView {
    fn search_preview(&self, start: usize) -> Option<vorkui::Div> {
        let hit = self
            .search_match
            .as_ref()
            .filter(|hit| hit.start == start)?;
        let text = hit.tool_preview.as_ref()?;
        let styles =
            crate::markdown::mark_styles(text, vec![], Some((hit.pattern.as_ref()?, true)));
        Some(
            div()
                .debug_selector(|| "tool-search-match".into())
                .ml(px(GUTTER))
                .mb_1()
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(content(0.8))
                .child(vorkui::StyledText::new(text.clone()).with_highlights(styles)),
        )
    }

    pub(super) fn tool(
        &mut self,
        call: &Arc<ToolCall>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if call.is_compaction() {
            return self.compaction_tool(call, start);
        }
        let failed = matches!(call.state, ToolState::Failed | ToolState::Cancelled);
        let open = self.tool_details.contains(&start);
        let body = self.tool_body(call, start);
        let shown = &body.shown;
        let expandable = body.detail().is_some();
        let ink = if failed { danger() } else { content(0.5) };
        let title = self.tool_title(shown, &body, start);
        let caption = format!("{} {}", shown.action, title.1);
        let header = div()
            .id(("tool", start))
            .debug_selector(move || format!("tool-{start}"))
            .role(Role::Group)
            .aria_label(format!("{} tool call: {caption}", state_label(&call.state)))
            .group("tool")
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(GUTTER - 14.))
            .py_1()
            .text_size(px(14.))
            .line_height(px(20.))
            .child(if call.state == ToolState::Running {
                div()
                    .size(px(14.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(vorkspace_ui::session_mark::ProgressDots)
                    .into_any_element()
            } else {
                icon(glyph(&shown.action), 14.)
                    .flex_shrink_0()
                    .text_color(ink)
                    .into_any_element()
            })
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if failed { danger() } else { content(0.9) })
                    .child(shown.action.clone()),
            )
            .child(title.0)
            .child(div().flex_1())
            .children(body.trailing(failed))
            .when(expandable, |d| {
                d.cursor_pointer()
                    .child(
                        div()
                            .id(("tool-toggle", start))
                            .debug_selector(move || format!("tool-toggle-{start}"))
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_expanded(open)
                            .aria_label(format!(
                                "{} details for {caption}",
                                if open { "Hide" } else { "Show" }
                            ))
                            .flex_shrink_0()
                            .child(
                                icon(
                                    if open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    14.,
                                )
                                .text_color(content(0.4)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_tool_details(start, cx);
                    }))
            });
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .children(self.search_preview(start))
            .when(expandable && open, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("tool-body-{start}"))
                        .ml(px(GUTTER_LINE))
                        .border_l_1()
                        .border_color(if failed {
                            danger().opacity(0.7)
                        } else {
                            content(0.14)
                        })
                        .min_w_0()
                        .rounded_r(px(radius::CONTAINER))
                        .bg(content(0.035))
                        .overflow_hidden()
                        .child(body.render(start, self.tool_outputs.contains(&start), cx)),
                )
            })
            .into_any_element()
    }

    /// The caption beside the action, and the same words as plain text.
    fn tool_title(
        &self,
        shown: &ToolPresentation,
        body: &tool_body::ToolBody,
        start: usize,
    ) -> (AnyElement, String) {
        let quiet = |text: String| {
            let element = div()
                .debug_selector(move || format!("tool-target-{start}"))
                .min_w_0()
                .truncate()
                .text_color(content(0.55))
                .child(text.clone())
                .into_any_element();
            (element, text)
        };
        if let Some(ToolDetail::Changes(changes)) = body.detail()
            && changes.len() > 1
        {
            let names: Vec<_> = changes
                .iter()
                .map(|change| change.path.rsplit('/').next().unwrap_or(&change.path))
                .collect();
            return quiet(names.join(", "));
        }
        match shown.action.as_str() {
            "Run" => {
                let label = shown
                    .description
                    .clone()
                    .unwrap_or_else(|| chain_label(&shown.steps));
                // A command of only plumbing still says what it ran.
                quiet(match (label.is_empty(), body.detail()) {
                    (true, Some(ToolDetail::Command(run))) => {
                        run.command.lines().next().unwrap_or_default().to_owned()
                    }
                    _ => label,
                })
            }
            "Read" | "Edit" | "Write" | "List" => {
                let (folder, name) = match shown.target.trim_end_matches('/').rsplit_once('/') {
                    Some((folder, name)) => (short_folder(folder), name.to_owned()),
                    None => (String::new(), shown.target.clone()),
                };
                let path = shown
                    .file_path
                    .as_deref()
                    .map(|path| crate::file_link::with_line(path, shown.start_line));
                let origin = self.file_source.clone();
                let element = div()
                    .id(("tool-target", start))
                    .debug_selector(move || format!("tool-target-{start}"))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(content(0.5))
                            .child(folder),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(420.))
                            .truncate()
                            .text_color(content(0.9))
                            .child(name),
                    )
                    .when_some(shown.start_line, |d, line| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_color(content(0.5))
                                .child(format!(":{line}")),
                        )
                    })
                    .when_some(path, |d, path| {
                        d.role(Role::Button)
                            .aria_label(format!("Open {path}"))
                            .cursor_pointer()
                            .hover(|style| style.text_color(accent_color()).underline())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                window.dispatch_action(
                                    Box::new(crate::file_link::OpenPath::Link(
                                        path.clone(),
                                        origin.clone(),
                                    )),
                                    cx,
                                );
                            })
                    })
                    .into_any_element();
                (element, shown.target.clone())
            }
            // A step with nothing to name it, such as a background task's end.
            _ => quiet(match body.detail() {
                Some(ToolDetail::Call { output, .. }) if shown.target.is_empty() => {
                    output.lines().next().unwrap_or_default().to_owned()
                }
                _ => shown.target.clone(),
            }),
        }
    }

    pub(super) fn toggle_tool_details(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.tool_details.remove(&start) {
            self.tool_details.insert(start);
        }
        self.tool_resized(start, cx);
    }

    pub(super) fn toggle_tool_output(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.tool_outputs.remove(&start) {
            self.tool_outputs.insert(start);
        }
        self.tool_resized(start, cx);
    }

    fn tool_resized(&mut self, start: usize, cx: &mut Context<Self>) {
        self.list.pause_following_tail();
        for (ix, row) in self.rows.iter().enumerate() {
            if row.key.0 == start {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
        cx.notify();
    }

    fn compaction_tool(&self, tool: &ToolCall, start: usize) -> AnyElement {
        let running = tool.state == ToolState::Running;
        let failed = tool.state == ToolState::Failed;
        let label = tool.summary().0;
        div()
            .id(("tool", start))
            .debug_selector(move || format!("tool-{start}"))
            .role(Role::Group)
            .aria_label(label.clone())
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .py_1()
            .line_height(px(20.))
            .text_color(if failed {
                vorkspace_ui::theme::danger()
            } else {
                content(0.55)
            })
            .child(if running {
                div()
                    .size(px(14.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(vorkspace_ui::session_mark::ProgressDots)
                    .into_any_element()
            } else {
                let glyph = match tool.state {
                    ToolState::Completed => "check",
                    ToolState::Failed => "close",
                    _ => "minus",
                };
                icon(glyph, 14.)
                    .text_color(if failed {
                        vorkspace_ui::theme::danger()
                    } else {
                        content(0.45)
                    })
                    .into_any_element()
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(if running && self.visible {
                        crate::activity::shimmer(label)
                    } else {
                        div().child(label).into_any_element()
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
