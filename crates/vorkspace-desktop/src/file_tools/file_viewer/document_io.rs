//! A visible file owns one event listener and one coalescing refresh loop.
use super::*;
use futures::future::{Either, select};
use std::pin::pin;
use vorkspace_macos::events::FileWatch;

pub(super) struct Watch {
    refresh: async_channel::Sender<()>,
    #[cfg(test)]
    pub(super) changed: async_channel::Sender<()>,
    _task: Task<()>,
}

impl Watch {
    pub(super) fn start(viewer: &FileViewer, cx: &mut Context<FileViewer>) -> Self {
        let (refresh, requests) = async_channel::bounded(1);
        let (changed, changes) = async_channel::bounded(1);
        let notify = changed.clone();
        let path = PathBuf::from(&viewer.path);
        let task = cx.spawn(async move |viewer, cx| {
            let mut watch = None;
            let mut check_assets = true;
            loop {
                check_assets |= requests.try_recv().is_ok();
                let _ = changes.try_recv();
                let Ok((known, force, assets)) = viewer.update(cx, |viewer, _| {
                    let assets = if check_assets {
                        viewer.assets.clone()
                    } else {
                        None
                    };
                    (viewer.disk_revision, viewer.force_reload, assets)
                }) else {
                    break;
                };
                let path = path.clone();
                let notify = notify.clone();
                let (next, snapshot) = cx
                    .background_executor()
                    .spawn(async move {
                        // Arm before the first read. Replacement can invalidate the
                        // old file descriptor, so reopen after every wake.
                        let next = FileWatch::start(&path, notify);
                        (next, snapshot(&path, known, assets.as_ref(), force))
                    })
                    .await;
                drop(watch.replace(next));
                if force && matches!(&snapshot, Ok(None)) {
                    // A forced read cannot be unchanged. The file was
                    // replaced during the read, so keep its reload pending.
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(16))
                        .await;
                    continue;
                }
                if viewer
                    .update(cx, |viewer, cx| {
                        if force && matches!(&snapshot, Ok(Some(_))) {
                            viewer.force_reload = false;
                        }
                        viewer.install(snapshot, force, cx);
                        // Wait for the first visible snapshot before analyzing
                        // retained source that may have changed while hidden.
                        viewer.sync_analysis(cx);
                    })
                    .is_err()
                {
                    break;
                }
                // Explicit requests get their own wakeup even if a native
                // event is queued or its debounce is already underway.
                let automatic = async {
                    changes.recv().await?;
                    for _ in 0..4 {
                        let mut delay = cx.background_executor().timer(Duration::from_millis(64));
                        let mut changed = false;
                        while let Either::Right((event, _)) =
                            select(&mut delay, pin!(changes.recv())).await
                        {
                            event?;
                            changed = true;
                        }
                        if !changed {
                            break;
                        }
                    }
                    Ok::<(), async_channel::RecvError>(())
                };
                match select(pin!(requests.recv()), pin!(automatic)).await {
                    Either::Left((Ok(()), _)) => check_assets = true,
                    Either::Right((Ok(()), _)) => check_assets = false,
                    _ => break,
                }
            }
        });
        Self {
            refresh,
            #[cfg(test)]
            changed,
            _task: task,
        }
    }
}

struct Loaded {
    revision: Option<document::LocalRevision>,
    document: Document,
    assets: Option<AssetRoot>,
    reload_assets: bool,
}

fn snapshot(
    path: &Path,
    known: Option<document::LocalRevision>,
    current_assets: Option<&AssetRoot>,
    force: bool,
) -> Result<Option<Loaded>, String> {
    let revision = document::local_revision(path);
    let parent = path.parent().filter(|_| document::is_html(path));
    let reload_assets = !force
        && current_assets.is_some_and(|root| {
            parent.is_some_and(|parent| !root.still_names(parent))
                || root.requested_assets_changed()
        });
    if !force && !reload_assets && revision.is_some() && revision == known {
        return Ok(None);
    }
    // Bind the document's asset authority before reading. A replacement
    // parent can race the path read, so verify the parent once more before
    // the new page receives any local resource access.
    let assets = parent.and_then(AssetRoot::open);
    let document = document::read_document(path).and_then(media::prepare_document);
    if revision != document::local_revision(path) {
        return Ok(None);
    }
    document.map(|document| {
        let assets = assets.filter(|root| {
            matches!(document, Document::Text(_))
                && parent.is_some_and(|path| root.still_names(path))
        });
        Some(Loaded {
            revision,
            document,
            assets,
            reload_assets,
        })
    })
}

impl FileViewer {
    pub(crate) fn refresh(&self) {
        if let Some(watch) = &self.watch {
            let _ = watch.refresh.try_send(());
        }
    }

    pub(super) fn reload(&mut self) {
        self.force_reload = true;
        self.refresh();
    }

    fn install(
        &mut self,
        snapshot: Result<Option<Loaded>, String>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let Loaded {
            revision,
            document,
            assets,
            reload_assets,
        } = match snapshot {
            Ok(Some(loaded)) => loaded,
            Ok(None) => return,
            Err(error) => {
                self.disk_revision = None;
                if self.load_error.as_ref() != Some(&error) {
                    self.load_error = Some(error);
                    cx.notify();
                }
                return;
            }
        };
        self.disk_revision = revision;
        self.load_error = None;
        self.unavailable = None;
        match document {
            Document::Text(text) => {
                self.media = None;
                self.install_text(text, assets, force, reload_assets, cx);
            }
            Document::Image {
                bytes,
                format,
                width,
                height,
                original_size,
            } => {
                self.clear_text(cx);
                let file_format = if format == "tiff" { "avif" } else { format };
                let format = match format {
                    "jpeg" => ImageFormat::Jpeg,
                    "webp" => ImageFormat::Webp,
                    "gif" => ImageFormat::Gif,
                    "bmp" => ImageFormat::Bmp,
                    "ico" => ImageFormat::Ico,
                    "tiff" => ImageFormat::Tiff,
                    _ => ImageFormat::Png,
                };
                let image = Arc::new(Image::from_bytes(format, bytes));
                if let Some(media) = &self.media {
                    media.update(cx, |media, cx| {
                        media.replace_image(image, width, height, original_size, file_format, cx);
                    });
                } else {
                    self.media = Some(cx.new_entity(|_| {
                        media::MediaPreview::image(
                            self.path.clone(),
                            image,
                            width,
                            height,
                            original_size,
                            file_format,
                        )
                    }));
                }
            }
            Document::External => {
                self.media = None;
                self.clear_text(cx);
                self.unavailable = Some("This file opens in its default macOS app.".into());
            }
            Document::Unsupported(reason) => {
                self.media = None;
                self.clear_text(cx);
                self.unavailable = Some(reason);
            }
        }
        cx.notify();
    }

    fn install_text(
        &mut self,
        text: String,
        assets: Option<AssetRoot>,
        force: bool,
        reload_assets: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.source.as_deref() != Some(text.as_str());
        let reload_html = self.is_html() && (force || reload_assets || self.assets != assets);
        if !changed && !reload_html {
            return;
        }
        let first = self.source.is_none();
        let preserve = self.source_available;
        self.source_available = text
            .lines()
            .all(|line| line.len() <= document::MAX_LINE_BYTES);
        let text: SharedString = text.into();
        self.source = Some(text.clone());
        if first {
            let prefers_preview = cx
                .try_global::<vorkspace_ui::preferences::Preferences>()
                .is_none_or(|prefs| prefs.file_view_mode != "source");
            self.preview =
                self.is_html() || (prefers_preview && (self.is_markdown() || self.is_svg()));
        }
        // Reuse the sandbox only for automatic refreshes under the same directory.
        // Explicit Reload File also recovers a stalled or crashed WebKit process.
        if !force
            && self.preview
            && self.assets == assets
            && let Some(html) = &self.html
        {
            html.update(cx, |view, cx| view.reload_local(text.clone(), cx));
        } else {
            self.hide_html(cx);
            self.html = None;
            self.assets = assets;
        }
        self.svg = None;
        if self.source_available && changed {
            self.analysis = None;
            self.input.update(cx, |input, cx| {
                input.reload_file(text.clone(), preserve, cx)
            });
            self.selection.dismiss();
            self.find_matches(FindIntent::PreserveSelection, cx);
        } else if !self.source_available {
            self.analysis = None;
            self.clear_search(cx);
            self.input.update(cx, |input, cx| {
                input.reload_file(SharedString::default(), false, cx)
            });
            self.preview = true;
        }
        self.apply_navigation(cx);
        self.update_preview(cx);
        self.sync_markdown_visibility(cx);
    }

    fn clear_text(&mut self, cx: &mut Context<Self>) {
        self.selection.dismiss();
        self.hide_html(cx);
        self.html = None;
        self.assets = None;
        self.svg = None;
        self.markdown = None;
        self.analysis = None;
        if std::mem::take(&mut self.source_available) {
            self.input.update(cx, |input, cx| {
                input.reload_file(SharedString::default(), false, cx)
            });
        }
        self.source = None;
        self.preview = false;
        self.clear_search(cx);
    }
}
