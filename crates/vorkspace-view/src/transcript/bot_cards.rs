use super::*;
use serde_json::{Value, json};
use vorkspace_core::bot::Document;
use vorkspace_ui::radius;
use vorkui::{AnyElement, App, Div, ElementId, EventEmitter};

type TaskLookup = Box<dyn Fn(i64, &App) -> Option<TaskLook>>;
type DocumentLookup = Box<dyn for<'a> Fn(&str, &'a App) -> Option<&'a Document>>;

/// How a delegated task stands now. The card itself never changes.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskLook {
    pub title: String,
    pub state: TaskState,
    /// What it is doing, or the start of its answer.
    pub detail: String,
    /// Finished and total steps of its own to-do list.
    pub steps: Option<(usize, usize)>,
    pub took_ms: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Queued,
    Working,
    NeedsYou,
    Done,
    Failed,
    Stopped,
}
impl TaskState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Done => "Finished",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
        }
    }
    /// The same 14px mark on cards, results and the Tasks panel.
    pub fn mark(self) -> AnyElement {
        let (glyph, color) = match self {
            Self::Queued => ("clock", content(0.65)),
            Self::Working => {
                return div()
                    .size(px(14.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(vorkspace_ui::session_mark::ProgressDots)
                    .into_any_element();
            }
            Self::NeedsYou => ("circle-alert", vorkspace_ui::theme::warning()),
            Self::Done => ("check", vorkspace_ui::theme::success()),
            Self::Failed => ("circle-alert", vorkspace_ui::theme::danger()),
            Self::Stopped => ("square", content(0.45)),
        };
        icon(glyph, 14.)
            .flex_shrink_0()
            .text_color(color)
            .into_any_element()
    }
}

/// Cards keep the original message. Only visible rows need the latest labels.
#[derive(Default)]
pub struct Labels {
    pub document: Option<DocumentLookup>,
    pub habits: Option<HashSet<String>>,
    pub task: Option<TaskLookup>,
}

impl Labels {
    pub fn document<'a>(&self, value: &Value, cx: &'a App) -> Option<&'a Document> {
        self.document.as_ref()?(value["documentId"].as_str()?, cx)
    }

    pub fn started(&self, value: &Value) -> bool {
        match (&self.habits, value["id"].as_str()) {
            (Some(ids), Some(id)) => ids.contains(id),
            _ => value["started"] == true,
        }
    }
}

pub struct CardAction(pub Value);
impl EventEmitter<CardAction> for crate::transcript::TranscriptView {}
/// The chat's one-line cards: a 12px-round outline that brightens on hover.
fn line_card(id: impl Into<ElementId>) -> Div {
    div()
        .id(id)
        .role(Role::Button)
        .map(vorkspace_ui::theme::tab_reachable)
        .flex()
        .max_w(px(384.))
        .min_w_0()
        .items_center()
        .gap_2p5()
        .rounded(px(radius::SURFACE))
        .border_1()
        .border_color(content(0.1))
        .line_height(px(20.))
        .hover(|s| {
            s.border_color(content(0.2))
                .bg(vorkspace_ui::fluid::hover(0.05))
        })
}
/// ArtifactCard: the document's icon and title, opening it in the reader.
fn artifact(value: &Value, labels: &Labels, cx: &mut Context<TranscriptView>) -> AnyElement {
    let (title, html) = match labels.document(value, cx) {
        Some(doc) => (doc.title.clone(), doc.kind == "html"),
        None => (
            value["title"].as_str().unwrap_or("Document").to_owned(),
            value["kind"] == "html",
        ),
    };
    let label = if html { "visual" } else { "document" };
    let card = value.clone();
    div()
        .flex()
        .child(
            line_card(SharedString::from(format!(
                "bot-artifact-{}",
                value["id"].as_str().unwrap_or_default()
            )))
            .aria_label(format!("Open {label} {title}"))
            .debug_selector(|| "bot-artifact-card".into())
            .min_h(px(38.))
            .py_2()
            .pl_3()
            .pr(px(14.))
            .child(icon(if html { "chart-square" } else { "file" }, 16.).text_color(content(0.55)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(content(1.))
                    .child(title),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone())))),
        )
        .into_any_element()
}
/// A working session opens its own conversation.
fn task(value: &Value, labels: &Labels, cx: &mut Context<TranscriptView>) -> AnyElement {
    let session = value["session"].as_i64().unwrap_or_default();
    let look = labels.task.as_ref().and_then(|lookup| lookup(session, cx));
    let removed = look.is_none();
    let look = look.unwrap_or_else(|| TaskLook {
        title: value["title"].as_str().unwrap_or("Session").to_owned(),
        state: TaskState::Stopped,
        detail: "This session was removed".into(),
        steps: None,
        took_ms: None,
    });
    let card = value.clone();
    let trailing = match (look.state, look.steps, look.took_ms) {
        (TaskState::Working, Some((done, total)), _) => format!("{done}/{total}"),
        (_, _, Some(ms)) => vorkspace_core::time::short_duration(ms),
        _ => String::new(),
    };
    let working = look.state == TaskState::Working;
    let finished = look.took_ms.is_some();
    let detail = if finished {
        crate::markdown::report_preview(&look.detail, 150)
            .unwrap_or_else(|| look.state.label().to_owned())
    } else if look.detail.is_empty() {
        look.state.label().to_owned()
    } else {
        look.detail
    };
    div()
        .w_full()
        .flex()
        .child(
            line_card(("bot-task", session as usize))
                .debug_selector(move || format!("bot-task-card-{session}"))
                .aria_label(format!(
                    "Open session {}, {}",
                    look.title,
                    look.state.label()
                ))
                .w_full()
                .max_w(px(576.))
                .items_start()
                .px_3()
                .py(px(10.))
                .child(
                    div()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .child(look.state.mark()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(px(13.)).child(if working {
                            crate::activity::shimmer(look.title)
                        } else {
                            look.title.into_any_element()
                        }))
                        .child(
                            div()
                                .mt(px(2.))
                                .map(|d| {
                                    if finished {
                                        d.line_clamp(3)
                                    } else {
                                        d.truncate()
                                    }
                                })
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(content(0.5))
                                .child(detail),
                        ),
                )
                .when(!trailing.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(trailing),
                    )
                })
                .when(!removed, |d| {
                    d.on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone()))))
                }),
        )
        .into_any_element()
}

pub(super) fn render(
    value: &Value,
    labels: &Labels,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let kind = value["type"].as_str().unwrap_or_default();
    if kind == "document" {
        return artifact(value, labels, cx);
    }
    if kind == "task" {
        return task(value, labels, cx);
    }
    let title = value["title"]
        .as_str()
        .or_else(|| value["name"].as_str())
        .unwrap_or(match kind {
            "habit" => "Suggested habit",
            _ => "",
        })
        .to_string();
    let glyph = match kind {
        "habit" => "clock",
        _ => "file",
    };
    div()
        .rounded(px(radius::SURFACE))
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.035))
        .p_3()
        .max_w(px(480.))
        .flex()
        .flex_col()
        .gap_2()
        .when(kind != "choices", |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .font_weight(vorkui::FontWeight::MEDIUM)
                    .child(icon(glyph, 16.))
                    .child(title),
            )
        })
        .when_some(
            value["note"].as_str().or_else(|| value["summary"].as_str()),
            |d, n| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .child(n.to_string()),
                )
            },
        )
        .when(kind == "habit", |d| {
            d.child(
                div().text_size(px(12.)).text_color(content(0.5)).child(
                    serde_json::from_value::<vorkspace_core::bot::habits::Schedule>(
                        value["schedule"].clone(),
                    )
                    .map(|s| s.label())
                    .unwrap_or_default(),
                ),
            )
        })
        .when(kind == "choices", |d| {
            d.children(
                value["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(ix, v)| {
                        v.as_str().map(|label| {
                            let label = label.to_string();
                            let answer = label.clone();
                            crate::controls::bot_button(("bot-choice", ix), label)
                                .bg(content(0.06))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(CardAction(json!({"type":"choice","text":answer})))
                                }))
                        })
                    }),
            )
        })
        .when(kind == "habit", |d| {
            let started = labels.started(value);
            let mut card = value.clone();
            card["started"] = json!(started);
            d.child(
                crate::controls::bot_button(
                    "bot-card-open",
                    if started { "Open" } else { "Start habit" },
                )
                .bg(content(0.08))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone())))),
            )
        })
        .into_any_element()
}
