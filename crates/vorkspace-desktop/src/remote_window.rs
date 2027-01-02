//! Saved chats from Vorkspace on another Mac, read-only. This process opens no
//! database of its own: everything shown comes from the other Mac's runner.
use crate::{
    Quit, assets,
    controls::page,
    image_lightbox, input, popover,
    transcript::{PreparedHistory, StorageHistoryStale, TranscriptView},
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use vorkspace_core::{
    store::{HistorySource, IndexedHistoryPage},
    time::{now_ms, relative},
};
use vorkspace_runtime::runtime::runner::{Address, ConnectError, Feed, Link, Remote, SavedSession};
use vorkspace_ui::theme::{
    self, TITLE_BAR_HEIGHT, TRAFFIC_LIGHTS, content, icon, pane_fill, provider_icon,
};
use vorkui::{
    App, Bounds, Context, Entity, IntoElement, KeyBinding, ListState, Render, Role, SharedString,
    Subscription, Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, div, list, prelude::*, px, size,
};

const ROW_HEIGHT: f32 = 52.;
const TURNS: usize = 10;
const LONGEST_WAIT: Duration = Duration::from_secs(30);

enum Status {
    Connecting,
    Connected,
    /// Chats already read stay on screen.
    Offline {
        reason: String,
        retrying: bool,
    },
}

struct OpenChat {
    session: i64,
    /// The saved history on screen, once there is any.
    revision: Option<i64>,
    view: Entity<TranscriptView>,
    /// Replacing it drops the read it supersedes.
    read: Option<Task<()>>,
    error: Option<String>,
    _stale: Subscription,
}

pub(crate) struct RemoteWindow {
    name: String,
    source: Arc<dyn HistorySource>,
    status: Status,
    saved: HashMap<i64, SavedSession>,
    /// Newest first, without chats that never started.
    order: Vec<i64>,
    rows: ListState,
    chat: Option<OpenChat>,
    connection: Option<(Address, Arc<Link>, Task<()>)>,
}

pub(crate) fn run(address: Address) {
    let application = vorkui::Application::new().with_assets(assets::Assets);
    application.run(move |cx: &mut App| {
        vorkspace_macos::window_appearance::install_dark_appearance();
        cx.set_reduce_motion(vorkspace_macos::accessibility::reduce_motion());
        vorkspace_ui::fluid::init(cx);
        input::bind(cx);
        image_lightbox::bind(cx);
        popover::bind(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1080.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(640.), px(400.))),
            window_background: WindowBackgroundAppearance::Blurred,
            app_owns_titlebar_drag: true,
            titlebar: Some(TitlebarOptions {
                title: Some(address.host.clone().into()),
                appears_transparent: true,
                traffic_lights: Some(TRAFFIC_LIGHTS),
            }),
            ..Default::default()
        };
        cx.open_window(options, |_, cx| {
            cx.new_entity(|cx| {
                let link = Arc::new(Link::default());
                let mut window = RemoteWindow::new(address.host.clone(), link.clone());
                window.connect(address, link, cx);
                window
            })
        })
        .expect("open VorkUI window");
        cx.activate(true);
    });
}

impl RemoteWindow {
    fn new(name: String, source: Arc<dyn HistorySource>) -> Self {
        Self {
            name,
            source,
            status: Status::Connecting,
            saved: HashMap::new(),
            order: Vec::new(),
            rows: ListState::uniform(0, px(ROW_HEIGHT)),
            chat: None,
            connection: None,
        }
    }

    /// Stay connected until the window closes or trying again can't help.
    fn connect(&mut self, address: Address, link: Arc<Link>, cx: &mut Context<Self>) {
        self.status = Status::Connecting;
        let (to, current) = (address.clone(), link.clone());
        let task = cx.spawn(async move |this, cx| {
            let mut wait = Duration::from_secs(1);
            loop {
                let to = to.clone();
                let opened = cx
                    .background_executor()
                    .spawn(async move { Remote::connect(&to) })
                    .await;
                let error = match opened {
                    Ok((remote, feed)) => {
                        wait = Duration::from_secs(1);
                        current.set(Some(remote));
                        while let Ok(change) = feed.recv().await {
                            if this
                                .update(cx, |this, cx| this.receive(change, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                        ConnectError {
                            message: "The connection was lost.".into(),
                            retry: true,
                        }
                    }
                    Err(error) => error,
                };
                let retrying = error.retry;
                let shown = this.update(cx, |this, cx| {
                    this.status = Status::Offline {
                        reason: error.message,
                        retrying,
                    };
                    cx.notify();
                });
                if shown.is_err() || !retrying {
                    return;
                }
                cx.background_executor().timer(wait).await;
                wait = (wait * 2).min(LONGEST_WAIT);
            }
        });
        self.connection = Some((address, link, task));
        cx.notify();
    }

    fn receive(&mut self, feed: Feed, cx: &mut Context<Self>) {
        self.status = Status::Connected;
        match feed {
            Feed::All(all) => {
                self.saved = all.into_iter().map(|s| (s.session.id, s)).collect();
            }
            Feed::Changed { saved, removed } => {
                for id in removed {
                    self.saved.remove(&id);
                }
                self.saved
                    .extend(saved.into_iter().map(|s| (s.session.id, s)));
            }
        }
        let count = self.order.len();
        self.order = self
            .saved
            .values()
            .filter(|saved| saved.session.has_messages)
            .map(|saved| saved.session.id)
            .collect();
        self.order.sort_unstable_by_key(|id| {
            let session = &self.saved[id].session;
            std::cmp::Reverse((session.updated_at, session.id))
        });
        if count != self.order.len() {
            let top = self.rows.logical_scroll_top();
            self.rows
                .reset_with_uniform_height(self.order.len(), px(ROW_HEIGHT));
            self.rows.scroll_to(top);
        }
        if let Some(chat) = &self.chat
            && !self.saved.contains_key(&chat.session)
        {
            self.chat = None;
        }
        self.read_newer(cx);
        cx.notify();
    }

    fn open(&mut self, session: i64, cx: &mut Context<Self>) {
        if self.chat.as_ref().is_some_and(|c| c.session == session) {
            return;
        }
        let provider = self.saved[&session].session.provider.clone();
        let view = cx.new_entity(|cx| {
            let mut view = TranscriptView::new();
            view.elsewhere = true;
            view.identity(&provider, "");
            view.visible(true, cx);
            view
        });
        let stale = cx.subscribe(&view, |this, _, _: &StorageHistoryStale, cx| {
            if let Some(chat) = &mut this.chat {
                chat.revision = None;
                this.read(cx);
            }
        });
        self.chat = Some(OpenChat {
            session,
            revision: None,
            view,
            read: None,
            error: None,
            _stale: stale,
        });
        self.read(cx);
        cx.notify();
    }

    /// Read again when the other Mac saved more than is on screen.
    fn read_newer(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &self.chat
            && chat.read.is_none()
            && chat.revision != Some(self.saved[&chat.session].revision)
        {
            self.read(cx);
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else { return };
        chat.error = None;
        let (source, session) = (self.source.clone(), chat.session);
        let work = cx.background_executor().spawn(async move {
            let page = source.history_page(session, None, TURNS)?;
            let prepared = PreparedHistory::new(page.rows.clone());
            Ok::<_, String>((page, prepared))
        });
        chat.read = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| this.show(result, cx));
        }));
    }

    fn show(
        &mut self,
        result: Result<(IndexedHistoryPage, PreparedHistory), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = &mut self.chat else { return };
        chat.read = None;
        match result {
            Ok((mut page, prepared)) => {
                let (source, session) = (self.source.clone(), chat.session);
                let revision = page.revision;
                let fresh = chat.revision.is_none();
                chat.view.update(cx, |view, cx| {
                    if fresh || !view.refresh_storage_history(&mut page, cx) {
                        page.rows = Vec::new();
                        view.install_storage_history(page, prepared, source, session, cx);
                    }
                });
                chat.revision = Some(revision);
                // More may have been saved while this page was on its way.
                if self.saved[&session].revision > revision {
                    self.read(cx);
                }
            }
            // The next change or connection reads again.
            Err(error) => chat.error = Some(error),
        }
        cx.notify();
    }

    fn row(&mut self, at: usize, cx: &mut Context<Self>) -> vorkui::AnyElement {
        let Some(saved) = self.order.get(at).and_then(|id| self.saved.get(id)) else {
            return div().into_any_element();
        };
        let session = &saved.session;
        let id = session.id;
        let selected = self.chat.as_ref().is_some_and(|chat| chat.session == id);
        let folder = session.cwd.rsplit('/').next().unwrap_or_default();
        let detail = format!("{folder} · {}", relative(session.updated_at, now_ms()));
        div()
            .h(px(ROW_HEIGHT))
            .px_2()
            .child(
                page::row(
                    SharedString::from(format!("remote-chat-{id}")),
                    format!("{}, {detail}", session.title),
                    selected,
                )
                .debug_selector(move || format!("remote-chat-{id}"))
                .h_full()
                .flex()
                .items_center()
                .gap_2()
                .child(provider_icon(&session.provider, 16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(page::LABEL_SIZE))
                                .child(session.title.clone()),
                        )
                        .child(page::meta().truncate().child(detail)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open(id, cx))),
            )
            .into_any_element()
    }

    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, retry) = match &self.status {
            Status::Connecting => ("Connecting…".to_owned(), false),
            Status::Connected => ("Connected · read-only".to_owned(), false),
            Status::Offline { reason, retrying } => {
                let next = if *retrying { " Trying again…" } else { "" };
                (format!("{reason}{next}"), true)
            }
        };
        div()
            .id("remote-status")
            .role(Role::Status)
            .aria_label(text.clone())
            .p_3()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(page::meta().w_full().child(text))
            .when(retry, |d| {
                d.child(
                    page::action("remote-retry", "Connect now", true)
                        // Line its text up with the reason above.
                        .ml(px(-9.))
                        .child("Connect now")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some((address, link, _)) = this.connection.take() {
                                this.connect(address, link, cx);
                            }
                        })),
                )
            })
    }

    fn body(&self, cx: &mut Context<Self>) -> vorkui::AnyElement {
        let Some(chat) = &self.chat else {
            return page::empty(icon("message", 24.), "Choose a chat", "").into_any_element();
        };
        if chat.revision.is_some() {
            return chat.view.clone().into_any_element();
        }
        let Some(error) = &chat.error else {
            return page::empty(icon("message", 24.), "Opening chat…", "").into_any_element();
        };
        page::empty(
            icon("message", 24.),
            "Could not open this chat",
            error.clone(),
        )
        .child(
            page::action("remote-read-again", "Try again", true)
                .child("Try again")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.read(cx);
                    cx.notify();
                })),
        )
        .into_any_element()
    }
}

impl Render for RemoteWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inset = theme::traffic_light_inset(1., window.is_fullscreen());
        let title = self
            .chat
            .as_ref()
            .and_then(|chat| self.saved.get(&chat.session))
            .map(|saved| saved.session.title.clone())
            .unwrap_or_default();
        div()
            .size_full()
            .flex()
            .bg(pane_fill())
            .text_color(content(0.9))
            .child(
                div()
                    .w(px(280.))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(content(0.08))
                    .child(
                        title_bar(&self.name)
                            .pl(px(inset))
                            .font_weight(vorkui::FontWeight::MEDIUM),
                    )
                    .child(
                        list(
                            self.rows.clone(),
                            cx.processor(|this, at, _, cx| this.row(at, cx)),
                        )
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    )
                    .child(self.status(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(title_bar(&title).pl_4())
                    .child(div().flex_1().min_h_0().child(self.body(cx))),
            )
    }
}

fn title_bar(text: &str) -> vorkui::Div {
    div()
        .h(px(TITLE_BAR_HEIGHT))
        .flex_shrink_0()
        .pr_4()
        .flex()
        .items_center()
        .text_size(px(13.))
        .window_control_area(vorkui::WindowControlArea::Drag)
        .child(div().min_w_0().truncate().child(text.to_owned()))
}

#[cfg(test)]
mod tests;
