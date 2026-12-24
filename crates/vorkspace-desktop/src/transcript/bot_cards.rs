use super::*;
use serde_json::{Value, json};
use vorkspace_core::bot::Document;
use vorkspace_ui::radius;
use vorkui::{AnyElement, App, Div, ElementId, EventEmitter};

type DocumentLookup = Box<dyn for<'a> Fn(&str, &'a App) -> Option<&'a Document>>;

/// Cards keep the original message. Only visible rows need the latest labels.
#[derive(Default)]
pub(crate) struct Labels {
    pub(crate) document: Option<DocumentLookup>,
    pub(crate) habits: Option<HashSet<String>>,
}

impl Labels {
    pub(crate) fn document<'a>(&self, value: &Value, cx: &'a App) -> Option<&'a Document> {
        self.document.as_ref()?(value["documentId"].as_str()?, cx)
    }

    pub(crate) fn started(&self, value: &Value) -> bool {
        match (&self.habits, value["id"].as_str()) {
            (Some(ids), Some(id)) => ids.contains(id),
            _ => value["started"] == true,
        }
    }
}

pub(crate) struct CardAction(pub Value);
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
pub(super) fn render(
    value: &Value,
    labels: &Labels,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let kind = value["type"].as_str().unwrap_or_default();
    if kind == "document" {
        return artifact(value, labels, cx);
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
