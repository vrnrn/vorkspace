//! A Bot document owns its reader independently of the Bot island.
use super::*;
use crate::{controls::page, native_view::html::Html};
use vorkui::{ClipboardItem, FocusHandle};

pub(crate) struct BotDocumentPane {
    bot: String,
    id: String,
    document: Option<bot::Document>,
    transcript: Option<Entity<crate::transcript::TranscriptView>>,
    html: Option<Entity<Html>>,
    focus: FocusHandle,
    active: bool,
    native_covered: bool,
}

impl Focusable for BotDocumentPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BotDocumentPane {
    pub(crate) fn new(
        bot: String,
        id: String,
        initial: Option<BotDocumentSource>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = initial.filter(|source| source.bot == bot && source.document.id == id);
        let mut pane = Self {
            bot,
            id,
            document: None,
            transcript: None,
            html: None,
            focus: cx.focus_handle(),
            active: false,
            native_covered: false,
        };
        if let Some(source) = initial {
            pane.install(source.document, cx);
        }
        pane
    }

    pub(crate) fn reference(&self) -> (&str, &str) {
        (&self.bot, &self.id)
    }

    pub(crate) fn title(&self) -> String {
        self.document
            .as_ref()
            .map(|document| document.title.clone())
            .unwrap_or_else(|| "Document".into())
    }

    pub(crate) fn set_document(&mut self, source: BotDocumentSource, cx: &mut Context<Self>) {
        if source.bot != self.bot || source.document.id != self.id {
            return;
        }
        self.install(source.document, cx);
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if let Some(transcript) = &self.transcript {
            transcript.update(cx, |view, cx| view.visible(active, cx));
        }
        if !active && let Some(html) = &self.html {
            html.read(cx).hide();
        }
        cx.notify();
    }

    pub(crate) fn cover_html(&mut self, covered: bool, cx: &mut Context<Self>) {
        if self.native_covered != covered {
            self.native_covered = covered;
            if covered && let Some(html) = &self.html {
                html.read(cx).hide();
            }
            cx.notify();
        }
    }

    fn visible_html(&self) -> Option<&Entity<Html>> {
        self.html.as_ref().filter(|_| !self.native_covered)
    }

    fn install(&mut self, document: bot::Document, cx: &mut Context<Self>) {
        if self.document.as_ref() == Some(&document) {
            return;
        }
        let changed_body = self
            .document
            .as_ref()
            .is_none_or(|old| old.kind != document.kind || old.body != document.body);
        if changed_body {
            if let Some(html) = &self.html {
                html.read(cx).hide();
            }
            if document.kind == "html" {
                self.html = Some(cx.new_entity(|_| Html::new(document.body.clone())));
                self.transcript = None;
            } else {
                self.transcript = Some(cx.new_entity(|cx| {
                    let mut view =
                        crate::transcript::TranscriptView::document(document.body.clone(), cx);
                    view.visible(self.active, cx);
                    view
                }));
                self.html = None;
            }
        }
        self.document = Some(document);
        cx.notify();
    }
}

impl vorkui::Render for BotDocumentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title();
        let body: AnyElement = if let Some(html) = self.visible_html() {
            html.clone().into_any_element()
        } else if self.html.is_some() {
            div().into_any_element()
        } else if let Some(transcript) = &self.transcript {
            transcript.clone().into_any_element()
        } else {
            page::empty(
                icon("file", 24.),
                "Document unavailable",
                "This document is not listed for the Bot.",
            )
            .into_any_element()
        };
        div()
            .id("bot-document-pane")
            .track_focus(&self.focus)
            .role(Role::Region)
            .aria_label(format!("Bot document: {title}"))
            .size_full()
            .flex()
            .flex_col()
            .child(
                page::toolbar()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(
                        page::icon_action(
                            "copy-bot-document",
                            "Copy document",
                            self.document.is_some(),
                        )
                        .child(icon("response-copy", page::ICON_SIZE))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(document) = &this.document {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    document.body.clone(),
                                ));
                            }
                        })),
                    ),
            )
            .child(div().flex_1().min_h_0().min_w_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(id: &str, body: &str) -> bot::Document {
        bot::Document {
            id: id.into(),
            kind: "document".into(),
            title: id.into(),
            summary: String::new(),
            body: body.into(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn source(id: &str, body: &str) -> BotDocumentSource {
        BotDocumentSource {
            bot: "bot".into(),
            document: document(id, body),
        }
    }

    #[test]
    fn covering_bot_html_keeps_the_same_reader_when_revealed() {
        let cx = &mut vorkui::TestAppContext::new();
        let mut initial = source("report", "<p>Report</p>");
        initial.document.kind = "html".into();
        let pane = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "report".into(), Some(initial), cx)
        });
        pane.update(cx, |pane, cx| {
            pane.set_active(true, cx);
            let original = pane.visible_html().unwrap().clone();
            pane.cover_html(true, cx);
            assert!(pane.visible_html().is_none());
            pane.cover_html(false, cx);
            assert_eq!(pane.visible_html(), Some(&original));
        });
    }

    #[test]
    fn separate_bot_documents_keep_independent_readers_and_unchanged_selection_owners() {
        let cx = &mut vorkui::TestAppContext::new();
        let first = cx.new_entity(|cx| {
            BotDocumentPane::new(
                "bot".into(),
                "first".into(),
                Some(source("first", "First body")),
                cx,
            )
        });
        let second = cx.new_entity(|cx| {
            BotDocumentPane::new(
                "bot".into(),
                "second".into(),
                Some(source("second", "Second body")),
                cx,
            )
        });
        let first_reader = first.read_with(cx, |pane, _| pane.transcript.clone().unwrap());
        let second_reader = second.read_with(cx, |pane, _| pane.transcript.clone().unwrap());
        assert_ne!(first_reader, second_reader);
        first.update(cx, |pane, cx| {
            pane.set_active(true, cx);
            pane.set_active(true, cx);
            pane.set_document(source("first", "First body"), cx);
            assert_eq!(pane.transcript.as_ref(), Some(&first_reader));
            pane.set_document(source("first", "Updated body"), cx);
            assert_ne!(pane.transcript.as_ref(), Some(&first_reader));
        });
        second.read_with(cx, |pane, _| {
            assert_eq!(pane.reference(), ("bot", "second"));
            assert_eq!(pane.document.as_ref().unwrap().body, "Second body");
            assert_eq!(pane.transcript.as_ref(), Some(&second_reader));
        });
    }

    #[test]
    fn a_document_snapshot_must_match_the_bot_and_document_identity() {
        let cx = &mut vorkui::TestAppContext::new();
        let pane = cx.new_entity(|cx| {
            BotDocumentPane::new(
                "bot".into(),
                "first".into(),
                Some(BotDocumentSource {
                    bot: "another-bot".into(),
                    document: document("first", "Wrong Bot"),
                }),
                cx,
            )
        });
        pane.read_with(cx, |pane, _| {
            assert!(pane.document.is_none());
        });
        pane.update(cx, |pane, cx| {
            pane.set_document(
                BotDocumentSource {
                    bot: "bot".into(),
                    document: document("second", "Wrong document"),
                },
                cx,
            );
            assert!(pane.document.is_none());
            pane.set_document(source("first", "Owned document"), cx);
            assert_eq!(pane.document.as_ref().unwrap().body, "Owned document");
        });
    }
}
