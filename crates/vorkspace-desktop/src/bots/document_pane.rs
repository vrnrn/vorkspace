//! A Bot document owns its reader independently of the Bot island.
use super::*;
use crate::{controls::page, native_view::html::Html, transcript::TranscriptView};
use vorkui::{ClipboardItem, FocusHandle, Task};

struct LoadedDocument {
    document: bot::Document,
    body: String,
    reader: DocumentReader,
}

enum DocumentReader {
    Markdown(Entity<TranscriptView>),
    Html(Entity<Html>),
}

pub(crate) struct BotDocumentPane {
    bot: String,
    id: String,
    source: Option<BotDocumentSource>,
    loaded: Option<LoadedDocument>,
    load: Option<Task<()>>,
    load_failed: bool,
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
        let source = initial.filter(|source| source.bot == bot && source.document.id == id);
        Self {
            bot,
            id,
            source,
            loaded: None,
            load: None,
            load_failed: false,
            focus: cx.focus_handle(),
            active: false,
            native_covered: false,
        }
    }

    pub(crate) fn reference(&self) -> (&str, &str) {
        (&self.bot, &self.id)
    }

    pub(crate) fn title(&self) -> String {
        self.loaded
            .as_ref()
            .map(|loaded| &loaded.document)
            .or_else(|| self.source.as_ref().map(|source| &source.document))
            .map(|document| document.title.clone())
            .unwrap_or_else(|| "Document".into())
    }

    pub(crate) fn set_document(&mut self, source: BotDocumentSource, cx: &mut Context<Self>) {
        if source.bot != self.bot
            || source.document.id != self.id
            || self
                .source
                .as_ref()
                .is_some_and(|old| old.document.updated_at >= source.document.updated_at)
        {
            return;
        }
        self.load = None;
        self.load_failed = false;
        self.source = Some(source);
        self.start_load(cx);
        cx.notify();
    }

    pub(crate) fn clear_document(&mut self, cx: &mut Context<Self>) {
        if self.source.take().is_some() {
            self.load = None;
            self.load_failed = false;
            self.hide_html(cx);
            self.loaded = None;
            cx.notify();
        }
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if let Some(LoadedDocument {
            reader: DocumentReader::Markdown(transcript),
            ..
        }) = &self.loaded
        {
            transcript.update(cx, |view, cx| view.visible(active, cx));
        }
        if active {
            self.start_load(cx);
        } else {
            self.load = None;
            self.hide_html(cx);
        }
        cx.notify();
    }

    pub(crate) fn cover_html(&mut self, covered: bool, cx: &mut Context<Self>) {
        if self.native_covered != covered {
            self.native_covered = covered;
            if covered {
                self.hide_html(cx);
            }
            cx.notify();
        }
    }

    fn visible_html(&self) -> Option<&Entity<Html>> {
        match &self.loaded.as_ref()?.reader {
            DocumentReader::Html(html) if self.active && !self.native_covered => Some(html),
            _ => None,
        }
    }

    fn hide_html(&self, cx: &App) {
        if let Some(LoadedDocument {
            reader: DocumentReader::Html(html),
            ..
        }) = &self.loaded
        {
            html.read(cx).hide();
        }
    }

    fn start_load(&mut self, cx: &mut Context<Self>) {
        if !self.active || self.load.is_some() {
            return;
        }
        let Some(source) = self.source.as_ref() else {
            return;
        };
        let revision = source.document.updated_at;
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.document.updated_at == revision)
        {
            return;
        }
        let source = source.clone();
        self.load_failed = false;
        self.load = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    locked(&source.store)?.bot_document(&source.bot, &source.document.id)
                })
                .await;
            let _ = this.update(cx, |pane, cx| {
                if !pane.active
                    || pane
                        .source
                        .as_ref()
                        .map(|source| source.document.updated_at)
                        != Some(revision)
                {
                    return;
                }
                pane.load = None;
                match result {
                    Ok((document, body)) if document.updated_at >= revision => {
                        if let Some(source) = &mut pane.source {
                            source.document = document.clone();
                        }
                        pane.install(document, body, cx);
                    }
                    _ => pane.load_failed = true,
                }
                cx.notify();
            });
        }));
    }

    fn install(&mut self, document: bot::Document, body: String, cx: &mut Context<Self>) {
        // Keep the scroll and selection owner when only metadata has changed.
        if let Some(loaded) = self.loaded.as_mut()
            && loaded.document.kind == document.kind
            && loaded.body == body
        {
            loaded.document = document;
            return;
        }
        self.hide_html(cx);
        let reader = if document.kind == "html" {
            DocumentReader::Html(cx.new_entity(|_| Html::new(body.clone())))
        } else {
            DocumentReader::Markdown(cx.new_entity(|cx| TranscriptView::document(body.clone(), cx)))
        };
        self.loaded = Some(LoadedDocument {
            document,
            body,
            reader,
        });
    }
}

impl vorkui::Render for BotDocumentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title();
        let body: AnyElement = if let Some(html) = self.visible_html() {
            html.clone().into_any_element()
        } else if let Some(loaded) = &self.loaded {
            match &loaded.reader {
                DocumentReader::Markdown(transcript) => transcript.clone().into_any_element(),
                DocumentReader::Html(_) => div().into_any_element(),
            }
        } else if self.load_failed {
            page::empty(
                icon("file", 24.),
                "Document unavailable",
                "The saved document could not be loaded.",
            )
            .into_any_element()
        } else if self.source.is_some() {
            page::empty(icon("file", 24.), "Loading document…", "").into_any_element()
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
                    .when(self.load_failed, |toolbar| {
                        toolbar.child(
                            page::action("retry-bot-document", "Retry loading document", true)
                                .child("Retry")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_load(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        page::icon_action(
                            "copy-bot-document",
                            "Copy document",
                            self.loaded.is_some(),
                        )
                        .child(icon("response-copy", page::ICON_SIZE))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(loaded) = &this.loaded {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    loaded.body.clone(),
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
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };
    use vorkspace_core::store::Store;
    use vorkui::TestAppContext;

    fn database() -> Database {
        Arc::new(Mutex::new(
            Store::open_vorkspace(Path::new(":memory:")).unwrap(),
        ))
    }

    fn markdown_reader(pane: &BotDocumentPane) -> &Entity<TranscriptView> {
        let DocumentReader::Markdown(reader) = &pane.loaded.as_ref().unwrap().reader else {
            panic!("expected a Markdown reader");
        };
        reader
    }

    #[test]
    fn covered_html_loads_on_demand_and_keeps_its_reader_when_revealed() {
        let cx = &mut TestAppContext::new();
        let initial = test_document(&database(), "bot", "report", "html", "<p>Report</p>");
        let pane = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "report".into(), Some(initial), cx)
        });
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| {
            assert!(pane.load.is_none());
            assert!(pane.loaded.is_none());
        });
        pane.update(cx, |pane, cx| {
            pane.cover_html(true, cx);
            pane.set_active(true, cx);
            assert!(pane.loaded.is_none());
        });
        cx.run_until_parked();
        pane.update(cx, |pane, cx| {
            assert_eq!(pane.loaded.as_ref().unwrap().body, "<p>Report</p>");
            assert!(pane.visible_html().is_none());
            pane.cover_html(false, cx);
            let original = pane.visible_html().unwrap().clone();
            pane.cover_html(true, cx);
            assert!(pane.visible_html().is_none());
            pane.cover_html(false, cx);
            assert_eq!(pane.visible_html(), Some(&original));
            pane.set_active(false, cx);
            assert!(pane.visible_html().is_none());
            pane.set_active(true, cx);
            assert!(pane.load.is_none());
            assert_eq!(pane.visible_html(), Some(&original));
        });
    }

    #[test]
    fn separate_bot_documents_keep_independent_readers_when_only_metadata_changes() {
        let cx = &mut TestAppContext::new();
        let db = database();
        let initial = test_document(&db, "bot", "first", "document", "First body");
        let first = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "first".into(), Some(initial.clone()), cx)
        });
        let second_source = test_document(&db, "bot", "second", "document", "Second body");
        let second = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "second".into(), Some(second_source), cx)
        });
        for pane in [&first, &second] {
            pane.update(cx, |pane, cx| pane.set_active(true, cx));
        }
        cx.run_until_parked();
        let first_reader = first.read_with(cx, |pane, _| markdown_reader(pane).clone());
        let second_reader = second.read_with(cx, |pane, _| markdown_reader(pane).clone());
        assert_ne!(first_reader, second_reader);
        first.update(cx, |pane, cx| {
            pane.set_document(initial, cx);
            assert!(pane.load.is_none());
        });
        let same_body = test_document(&db, "bot", "first", "document", "First body");
        let updated_at = same_body.document.updated_at;
        first.update(cx, |pane, cx| pane.set_document(same_body, cx));
        cx.run_until_parked();
        first.read_with(cx, |pane, _| {
            assert_eq!(
                pane.loaded.as_ref().unwrap().document.updated_at,
                updated_at
            );
            assert_eq!(markdown_reader(pane), &first_reader);
        });
        let updated = test_document(&db, "bot", "first", "document", "Updated body");
        first.update(cx, |pane, cx| pane.set_document(updated, cx));
        cx.run_until_parked();
        first.read_with(cx, |pane, _| {
            assert_ne!(markdown_reader(pane), &first_reader);
            assert_eq!(pane.loaded.as_ref().unwrap().body, "Updated body");
        });
        second.read_with(cx, |pane, _| {
            assert_eq!(pane.reference(), ("bot", "second"));
            assert_eq!(pane.loaded.as_ref().unwrap().body, "Second body");
            assert_eq!(markdown_reader(pane), &second_reader);
        });
    }

    #[test]
    fn only_listed_documents_with_matching_bot_and_document_ids_load() {
        let cx = &mut TestAppContext::new();
        let db = database();
        let wrong_bot = test_document(&db, "another-bot", "first", "document", "Wrong Bot");
        let pane = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "first".into(), Some(wrong_bot), cx)
        });
        pane.read_with(cx, |pane, _| {
            assert!(pane.source.is_none());
        });
        let wrong_document = test_document(&db, "bot", "second", "document", "Wrong document");
        pane.update(cx, |pane, cx| {
            pane.set_active(true, cx);
            pane.set_document(wrong_document, cx);
            assert!(pane.source.is_none());
        });
        let correct = test_document(&db, "bot", "first", "document", "Owned document");
        pane.update(cx, |pane, cx| pane.set_document(correct, cx));
        cx.run_until_parked();
        pane.update(cx, |pane, cx| {
            assert_eq!(pane.loaded.as_ref().unwrap().body, "Owned document");
            pane.clear_document(cx);
            assert!(pane.loaded.is_none());
            assert!(pane.source.is_none());
        });
    }

    #[test]
    fn hiding_and_superseding_a_read_drop_its_queued_completion() {
        let cx = &mut TestAppContext::new();
        let db = database();
        let old = test_document(&db, "bot", "report", "document", "Old body");
        let pane = cx.new_entity(|cx| {
            BotDocumentPane::new("bot".into(), "report".into(), Some(old.clone()), cx)
        });
        cx.run_until_parked();
        pane.update(cx, |pane, cx| pane.set_active(true, cx));
        let executor = cx.executor();
        assert!(executor.tick()); // Start the foreground task and queue the SQLite read.
        assert!(executor.tick()); // Finish the read with publication still queued.
        let newest = test_document(&db, "bot", "report", "document", "Newest body");
        pane.update(cx, |pane, cx| {
            assert!(pane.load.is_some());
            assert!(pane.loaded.is_none());
            pane.set_active(false, cx);
            pane.set_document(newest, cx);
            pane.set_document(old, cx);
            assert!(pane.load.is_none());
        });
        cx.run_until_parked();
        pane.update(cx, |pane, cx| {
            assert!(pane.loaded.is_none());
            assert!(!pane.load_failed);
            pane.set_active(true, cx);
        });
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| {
            assert_eq!(pane.loaded.as_ref().unwrap().body, "Newest body");
        });
    }

    #[test]
    fn retry_reads_the_current_row_when_another_connection_saved_the_report() {
        let cx = &mut TestAppContext::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.db");
        let db = Arc::new(Mutex::new(Store::open_vorkspace(&path).unwrap()));
        let other = Arc::new(Mutex::new(Store::open_existing(&path).unwrap()));
        let mut source = test_document(&db, "bot", "other", "document", "Other");
        source.document.id = "report".into();
        let pane = cx
            .new_entity(|cx| BotDocumentPane::new("bot".into(), "report".into(), Some(source), cx));
        pane.update(cx, |pane, cx| pane.set_active(true, cx));
        cx.run_until_parked();
        pane.update(cx, |pane, cx| {
            assert!(pane.load_failed);
            assert!(pane.load.is_none());
            assert!(pane.loaded.is_none());
            pane.start_load(cx);
            assert!(pane.load.is_some());
            assert!(!pane.load_failed);
        });
        test_document(&other, "bot", "report", "document", "First body");
        let latest = test_document(&other, "bot", "report", "html", "Newest body");
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| {
            assert!(!pane.load_failed);
            assert_eq!(pane.source.as_ref().unwrap().document, latest.document);
            let loaded = pane.loaded.as_ref().unwrap();
            assert_eq!(loaded.body, "Newest body");
            assert!(matches!(loaded.reader, DocumentReader::Html(_)));
        });
    }
}
