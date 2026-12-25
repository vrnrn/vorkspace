//! Read-only file tabs. Disk reads and syntax parsing stay off the UI thread.
use crate::{
    input::{self, Input},
    native_view::html::{AssetRoot, Html},
    panel_kit::{icon_action, stroke},
    transcript::TranscriptView,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use vorkspace_core::files::{
    self,
    document::{self, Document},
};
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Image,
    ImageFormat, KeyBinding, ObjectFit, Role, SharedString, Subscription, Task, Window, actions,
    div, img, prelude::*, px,
};

mod chrome;
mod document_io;
mod media;
mod search;
mod selection;
#[cfg(test)]
mod tests;
use search::{FindIntent, FindState, SearchOption};

actions!(
    file_viewer,
    [
        ToggleWordWrap,
        ReloadFile,
        Find,
        FindNext,
        FindPrevious,
        DismissSearch,
        MatchCase,
        WholeWord,
        Regex
    ]
);

pub(crate) fn bind(cx: &mut App) {
    let viewer = Some("FileViewer");
    // The Shell offers the same commands to the open chat.
    let workspace = Some("Workspace");
    let chat = Some("ChatFind");
    cx.bind_keys([
        KeyBinding::new("cmd-f", Find, workspace),
        KeyBinding::new("cmd-g", FindNext, workspace),
        KeyBinding::new("cmd-shift-g", FindPrevious, workspace),
        KeyBinding::new("shift-enter", FindPrevious, chat),
        KeyBinding::new("escape", DismissSearch, chat),
        KeyBinding::new("cmd-f", Find, viewer),
        KeyBinding::new("alt-z", ToggleWordWrap, viewer),
        KeyBinding::new("alt-c", MatchCase, viewer),
        KeyBinding::new("alt-w", WholeWord, viewer),
        KeyBinding::new("alt-r", Regex, viewer),
        KeyBinding::new("f3", FindNext, viewer),
        KeyBinding::new("shift-f3", FindPrevious, viewer),
        KeyBinding::new("cmd-g", FindNext, viewer),
        KeyBinding::new("cmd-shift-g", FindPrevious, viewer),
        KeyBinding::new("escape", DismissSearch, viewer),
    ]);
}

pub(crate) enum FileEvent {
    WordWrap(bool),
    AddToChat(String),
}

pub(crate) struct FileViewer {
    pub path: String,
    cwd: String,
    focus: FocusHandle,
    pub input: Entity<Input>,
    selection: selection::Selection,
    search: Entity<Input>,
    search_open: bool,
    find_state: FindState,
    match_case: bool,
    whole_word: bool,
    regex: bool,
    analysis: Option<Task<()>>,
    source: Option<SharedString>,
    source_available: bool,
    media: Option<Entity<media::MediaPreview>>,
    svg: Option<Arc<Image>>,
    markdown: Option<Entity<TranscriptView>>,
    html: Option<Entity<Html>>,
    assets: Option<AssetRoot>,
    native_covered: bool,
    unavailable: Option<String>,
    load_error: Option<String>,
    action_error: Option<String>,
    disk_revision: Option<document::LocalRevision>,
    watch: Option<document_io::Watch>,
    force_reload: bool,
    visible: bool,
    preview: bool,
    navigation: Option<(usize, usize)>,
    focus_events: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FileEvent> for FileViewer {}
impl Focusable for FileViewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl FileViewer {
    pub(crate) fn new(path: String, cwd: String, cx: &mut Context<Self>) -> Self {
        let input = cx.new_entity(Input::viewer);
        let search = cx.new_entity(|cx| {
            let mut field = Input::field("Find", "Find", content(0.35), cx);
            field.set_font_size(12.);
            field
        });
        let subscriptions = vec![
            cx.observe(&input, |this, _, cx| {
                this.observe_code_selection(cx);
                cx.notify();
            }),
            cx.subscribe(&search, |this, _, _: &input::Changed, cx| {
                this.find_matches(FindIntent::SelectMatch, cx)
            }),
            cx.subscribe(&search, |this, _, _: &input::Submitted, cx| {
                this.step_match(false, cx)
            }),
            cx.observe_global::<vorkspace_ui::preferences::Preferences>(|this, cx| {
                let wrap = cx
                    .global::<vorkspace_ui::preferences::Preferences>()
                    .file_word_wrap;
                this.input
                    .update(cx, |input, cx| input.set_word_wrap(wrap, cx));
            }),
        ];
        Self {
            path,
            cwd,
            focus: cx.focus_handle(),
            input,
            selection: Default::default(),
            search,
            search_open: false,
            find_state: Default::default(),
            match_case: false,
            whole_word: false,
            regex: false,
            analysis: None,
            source: None,
            source_available: false,
            media: None,
            svg: None,
            markdown: None,
            html: None,
            assets: None,
            native_covered: false,
            unavailable: None,
            load_error: None,
            action_error: None,
            disk_revision: None,
            watch: None,
            force_reload: false,
            visible: false,
            preview: false,
            navigation: None,
            focus_events: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn navigate(&mut self, line: usize, column: usize, cx: &mut Context<Self>) {
        self.navigation = Some((line, column));
        self.apply_navigation(cx);
    }

    fn apply_navigation(&mut self, cx: &mut Context<Self>) {
        if !self.source_available {
            return;
        }
        let Some((line, column)) = self.navigation.take() else {
            return;
        };
        self.show_preview(false, cx);
        self.input
            .update(cx, |input, cx| input.jump_to(line, column, cx));
        cx.notify();
    }

    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.watch = Some(document_io::Watch::start(self, cx));
        } else {
            self.selection.dismiss();
            self.watch = None;
            self.hide_html(cx);
            self.sync_analysis(cx);
        }
        self.sync_markdown_visibility(cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn is_watching(&self) -> bool {
        self.watch.is_some()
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

    fn hide_html(&self, cx: &App) {
        if let Some(html) = &self.html {
            html.read(cx).hide();
        }
    }

    fn is_markdown(&self) -> bool {
        Path::new(&self.path).extension().is_some_and(|ext| {
            ["md", "mdx", "markdown"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
    }

    fn is_svg(&self) -> bool {
        Path::new(&self.path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    }

    fn is_html(&self) -> bool {
        document::is_html(Path::new(&self.path))
    }

    fn sync_analysis(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.preview || !self.source_available {
            // Keep completed analysis for an unchanged source. An in-flight
            // task can drop its result without updating a hidden editor.
            if self
                .analysis
                .as_ref()
                .is_some_and(|task| !task.is_finished())
            {
                self.analysis = None;
            }
            return;
        }
        if self.analysis.is_some() {
            return;
        }
        let text = self.input.read(cx).content.clone();
        let path = self.path.clone();
        self.analysis = Some(cx.spawn(async move |this, cx| {
            let source = text.clone();
            let syntax = cx
                .background_executor()
                .spawn(async move {
                    if vorkspace_editor::editor_syntax::supports(&path) {
                        vorkspace_editor::editor_syntax::analyze(&path, &source)
                    } else {
                        vorkspace_editor::editor_analysis::analyze(&path, &source)
                    }
                })
                .await;
            let Ok(syntax) = syntax else { return };
            let _ = this.update(cx, |this, cx| {
                if this.visible
                    && !this.preview
                    && this.source_available
                    && this.input.read(cx).content == text
                {
                    this.input
                        .update(cx, |input, cx| input.set_editor_analysis(syntax, cx));
                }
            });
        }));
    }

    fn toggle_word_wrap(&mut self, cx: &mut Context<Self>) {
        if !self.source_available || self.preview {
            cx.propagate();
            return;
        }
        let wrap = !self.input.read(cx).word_wrap();
        self.input
            .update(cx, |input, cx| input.set_word_wrap(wrap, cx));
        cx.emit(FileEvent::WordWrap(wrap));
        cx.notify();
    }

    fn update_preview(&mut self, cx: &mut Context<Self>) {
        if !self.preview {
            return;
        }
        let Some(source) = &self.source else { return };
        if self.is_html() && self.html.is_none() {
            self.html = Some(cx.new_entity(|_| Html::local(source.clone(), self.assets.clone())));
        } else if self.is_svg() && self.svg.is_none() {
            self.svg = Some(Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                source.as_bytes().to_vec(),
            )));
        } else if self.is_markdown() {
            if let Some(markdown) = &self.markdown {
                // The retained preview may have missed file writes while Source was shown.
                if markdown
                    .read(cx)
                    .source_rows()
                    .first()
                    .is_none_or(|row| row.text != source.as_str())
                {
                    markdown.update(cx, |view, cx| {
                        view.set_document_text(source.to_string(), cx)
                    });
                }
                return;
            }
            let base = files::parent_path(&self.path);
            self.markdown = Some(cx.new_entity(|cx| {
                let mut view = TranscriptView::document(source.to_string(), cx);
                view.file_source = Some(crate::file_link::Source::new(
                    crate::file_link::Owner::Document,
                    base,
                ));
                view
            }));
        }
    }

    fn sync_markdown_visibility(&self, cx: &mut Context<Self>) {
        if let Some(markdown) = &self.markdown {
            let visible = self.visible && self.preview;
            markdown.update(cx, |view, cx| view.visible(visible, cx));
        }
    }

    fn show_preview(&mut self, preview: bool, cx: &mut Context<Self>) {
        if self.preview != preview {
            self.preview = preview;
            self.selection.dismiss();
            if preview {
                self.clear_search(cx);
                self.update_preview(cx);
            } else {
                self.hide_html(cx);
            }
            self.sync_analysis(cx);
            self.sync_markdown_visibility(cx);
        }
    }

    fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_preview(!self.preview, cx);
        if !self.is_html() {
            let mode = if self.preview { "preview" } else { "source" };
            crate::preference_writes::remember(cx, |prefs| prefs.file_view_mode = mode.into());
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn file_action(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let path = PathBuf::from(&self.path);
        let work = cx.background_executor().spawn(async move {
            if reveal {
                files::reveal_path(&path)
            } else {
                files::open_path_with_default_app(&path)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.action_error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(media) = &self.media {
            return media.clone().into_any_element();
        }
        if self.preview {
            if let Some(html) = &self.html {
                return if !self.visible || self.native_covered {
                    div().into_any_element()
                } else {
                    html.clone().into_any_element()
                };
            }
            if let Some(image) = &self.svg {
                return div()
                    .size_full()
                    .p_4()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .with_fallback(|| {
                                div()
                                    .text_size(px(12.))
                                    .text_color(content(0.5))
                                    .child("Couldn’t decode this image")
                                    .into_any_element()
                            }),
                    )
                    .into_any_element();
            }
            if let Some(markdown) = &self.markdown {
                return markdown.clone().into_any_element();
            }
        }
        if self.source_available {
            return self.input.clone().into_any_element();
        }
        let reason = self.load_error.clone().or_else(|| self.unavailable.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .text_size(px(12.))
            .text_color(content(0.55))
            .child(reason.clone().unwrap_or_else(|| "Opening file…".into()))
            .when(reason.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            icon_action("retry-file", "Reload File", "refresh-cw", true)
                                .on_click(cx.listener(|this, _, _, _| this.reload())),
                        )
                        .child(
                            icon_action("reveal-file", "Reveal in Finder", "folder-open", true)
                                .on_click(cx.listener(|this, _, _, cx| this.file_action(true, cx))),
                        )
                        .child(
                            icon_action("copy-file-path", "Copy Path", "copy", true).on_click(
                                cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        this.path.clone(),
                                    ));
                                }),
                            ),
                        ),
                )
            })
            .into_any_element()
    }
}

impl vorkui::Render for FileViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_events.is_none() {
            self.focus_events = Some(cx.on_focus(
                &self.input.focus_handle(cx),
                window,
                |this, _, _| this.refresh(),
            ));
        }
        let show_source = self.source_available && !self.preview;
        let source_focus = self.input.focus_handle(cx);
        if (!show_source && source_focus.is_focused(window))
            || (!self.search_open && self.search.focus_handle(cx).is_focused(window))
        {
            window.focus(&self.focus, cx);
        }
        if show_source && self.focus.is_focused(window) {
            window.focus(&source_focus, cx);
        }
        let controls = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1p5()
            .when(show_source, |d| d.child(self.word_wrap_control(cx)))
            .when(
                self.source_available && (self.is_markdown() || self.is_svg() || self.is_html()),
                |d| d.child(self.view_mode_control(cx)),
            )
            .when(
                self.is_html() && self.preview && self.source_available,
                |d| {
                    d.child(
                        icon_action("find-html-source", "Find in Source", "search", true).on_click(
                            cx.listener(|this, _, window, cx| this.open_search(window, cx)),
                        ),
                    )
                },
            )
            .child(
                icon_action(
                    "open-file-externally",
                    "Open in Default App",
                    "external-link",
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.file_action(false, cx))),
            )
            .into_any_element();
        let selection_menu = self.code_selection_menu(window, cx);
        let body = self.body(cx);
        div()
            .id("file-viewer")
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .key_context("FileViewer")
            .track_focus(&self.focus)
            .when(self.preview && self.is_html(), |d| {
                d.on_mouse_down(
                    vorkui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                )
            })
            .on_mouse_up(
                vorkui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_code_selection(window, cx)),
            )
            .capture_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.selection.dismiss();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, w, cx| {
                if this.search_open
                    && event.keystroke.key == "enter"
                    && event.keystroke.modifiers.shift
                    && this.search.focus_handle(cx).is_focused(w)
                {
                    this.step_match(true, cx);
                    cx.stop_propagation();
                } else if let Some(media) = &this.media {
                    media.update(cx, |m, cx| m.zoom_key(event, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleWordWrap, _, cx| this.toggle_word_wrap(cx)))
            .on_action(cx.listener(|this, _: &ReloadFile, _, _| this.reload()))
            .on_action(cx.listener(|this, _: &Find, w, cx| this.open_search(w, cx)))
            .on_action(cx.listener(|this, _: &MatchCase, _, cx| {
                this.toggle_search_option(SearchOption::Case, cx)
            }))
            .on_action(cx.listener(|this, _: &WholeWord, _, cx| {
                this.toggle_search_option(SearchOption::Word, cx)
            }))
            .on_action(cx.listener(|this, _: &Regex, _, cx| {
                this.toggle_search_option(SearchOption::Regex, cx)
            }))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.step_match(false, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.step_match(true, cx)))
            .on_action(cx.listener(|this, _: &DismissSearch, w, cx| this.dismiss_search(w, cx)))
            .child(self.path_header(controls))
            .when(self.search_open, |d| d.child(self.search_panel(cx)))
            .when_some(
                self.action_error.clone().or_else(|| {
                    (self.source.is_some() || self.media.is_some())
                        .then_some(self.load_error.clone())
                        .flatten()
                }),
                |d, error| {
                    d.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_size(px(12.))
                            .text_color(warning())
                            .child(error),
                    )
                },
            )
            .child(div().flex_1().min_h_0().min_w_0().child(body))
            .when(show_source, |d| d.child(self.status_footer(cx)))
            .child(self.selection_surface(cx))
            .children(selection_menu)
    }
}
