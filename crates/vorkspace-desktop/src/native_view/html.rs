//! Opaque HTML surfaces for generated artifacts and local documents.
use crate::native_view::invalidate_parent_cursor_rects;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class,
    encode::{Encoding, RefEncode},
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, ProtocolObject},
};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType, NSView, NSWindowOrderingMode};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{
    WKContentWorld, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationType, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
};
use vorkspace_ui::radius;
use vorkui::{Bounds, Context, Pixels, SharedString, Window, canvas, prelude::*};

mod assets;
pub(crate) use assets::AssetRoot;

struct Navigation {
    app: vorkui::AsyncApp,
    artifact: bool,
}

define_class!(
    #[unsafe(super(NSView))]
    #[name = "VorkspaceArtifactClip"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<(NSRect, Option<NSRect>)>]
    struct ArtifactClip;
    unsafe impl NSObjectProtocol for ArtifactClip {}
    impl ArtifactClip {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, at: NSPoint) -> Option<Retained<NSView>> {
            if let Some(parent) = unsafe { self.superview() }
                && self.notification_at(self.convertPoint_fromView(at, Some(&parent)))
            {
                None
            } else {
                unsafe { msg_send![super(self), hitTest: at] }
            }
        }
    }
);

// The Objective-C path accessor and setter pass an opaque Core Graphics path.
#[repr(C)]
struct CGPath {
    _private: [u8; 0],
}

unsafe impl RefEncode for CGPath {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGPath", &[]));
}

impl ArtifactClip {
    fn notification_at(&self, at: NSPoint) -> bool {
        self.ivars()
            .get()
            .1
            .is_some_and(|covered| self.mouse_inRect(at, covered))
    }

    fn cover_notifications(&self, in_parent: Option<NSRect>, parent: &NSView) {
        let bounds = self.bounds();
        let covered = in_parent
            .map(|rect| self.convertRect_fromView(rect, Some(parent)))
            .and_then(|rect| intersection(rect, bounds));
        let previous = self.ivars().get();
        if previous == (bounds, covered) || (previous.1.is_none() && covered.is_none()) {
            return;
        }
        unsafe {
            let layer: Option<Retained<AnyObject>> = msg_send![self, layer];
            let Some(layer) = layer else { return };
            let mask = covered.and_then(|covered| {
                let path_class = AnyClass::get(c"NSBezierPath")?;
                let shape_class = AnyClass::get(c"CAShapeLayer")?;
                let outer = self.convertRectToLayer(bounds);
                let mut hole = self.convertRectToLayer(covered);
                hole.origin.x -= outer.origin.x;
                hole.origin.y -= outer.origin.y;
                let path: Retained<AnyObject> = msg_send![path_class,
                    bezierPathWithRect: NSRect::new(NSPoint::ZERO, outer.size)];
                let _: () = msg_send![&path, appendBezierPathWithRect: hole];
                let cg_path: *const CGPath = msg_send![&path, CGPath];
                let shape: Retained<AnyObject> = msg_send![shape_class, new];
                let _: () = msg_send![&shape, setFrame: outer];
                let _: () = msg_send![&shape, setFillRule: &*NSString::from_str("even-odd")];
                let _: () = msg_send![&shape, setPath: cg_path];
                Some(shape)
            });
            let transaction = AnyClass::get(c"CATransaction").expect("AppKit uses QuartzCore");
            let _: () = msg_send![transaction, begin];
            let _: () = msg_send![transaction, setDisableActions: true];
            let _: () = msg_send![&layer, setMask: mask.as_deref()];
            let _: () = msg_send![transaction, commit];
            self.ivars()
                .set((bounds, covered.filter(|_| mask.is_some())));
        }
    }
}

fn intersection(a: NSRect, b: NSRect) -> Option<NSRect> {
    let x = a.origin.x.max(b.origin.x);
    let y = a.origin.y.max(b.origin.y);
    let width = a.max().x.min(b.max().x) - x;
    let height = a.max().y.min(b.max().y) - y;
    (width > 0. && height > 0.).then(|| NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)))
}

/// The notification stack paints after workspace panes, including cached panes.
/// Cut out only its overlap without resizing or replacing any WebKit view.
pub(crate) fn cover_notifications(window: &Window, bounds: Bounds<Pixels>) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // VorkUI keeps its AppKit content view alive throughout paint.
    let parent = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
    let covered = (!bounds.is_empty()).then(|| host_rect(parent, window, bounds));
    let children = parent.subviews();
    for index in 0..children.count() {
        if let Ok(clip) = children.objectAtIndex(index).downcast::<ArtifactClip>() {
            clip.cover_notifications(covered, parent);
        }
    }
}

fn host_rect(parent: &NSView, window: &Window, bounds: Bounds<Pixels>) -> NSRect {
    let scale = f64::from(window.ui_scale());
    let x = f64::from(bounds.left()) * scale;
    let y = f64::from(bounds.top()) * scale;
    let width = f64::from(bounds.size.width) * scale;
    let height = f64::from(bounds.size.height) * scale;
    let y = if parent.isFlipped() {
        y
    } else {
        parent.bounds().size.height - y - height
    };
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "VorkspaceArtifactNavigation"]
    #[thread_kind=MainThreadOnly]
    #[ivars=Navigation]
    struct NavigationGuard;
    unsafe impl NSObjectProtocol for NavigationGuard {}
    unsafe impl WKNavigationDelegate for NavigationGuard {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn decide(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            reply: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { action.request().URL() }.and_then(|url| url.absoluteString());
            if self.ivars().artifact
                && unsafe { action.navigationType() } == WKNavigationType::LinkActivated
                && let Some(url) = url.as_ref()
                && (url.to_string().starts_with("https://")
                    || url.to_string().starts_with("http://"))
            {
                let url = url.to_string();
                self.ivars().app.clone().update(|cx| cx.open_url(&url));
            }
            let allowed = url.is_none_or(|url| {
                let s = url.to_string();
                matches!(s.split('#').next(), Some("about:blank" | "about:srcdoc"))
            });
            reply.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
    }
);
struct Hosted {
    clip: Retained<ArtifactClip>,
    web: Retained<WKWebView>,
    _guard: Retained<NavigationGuard>,
    _pointer: Option<PointerFocus>,
}
/// AppKit owns mouse input inside WebKit. Mirror only the native document's
/// pointer press/release so the existing split and file focus handlers run.
struct PointerFocus(Retained<AnyObject>);

impl PointerFocus {
    fn install(clip: &Retained<ArtifactClip>, mtm: MainThreadMarker) -> Option<Self> {
        let clip = clip.clone();
        let sent_down = Cell::new(false);
        let listener = block2::RcBlock::new(move |event: NonNull<NSEvent>| {
            let original = event.as_ptr();
            let event = unsafe { event.as_ref() };
            let Some(window) = clip.window().filter(|window| {
                event
                    .window(mtm)
                    .is_some_and(|event_window| std::ptr::eq(&**window, &*event_window))
            }) else {
                return original;
            };
            if clip.isHiddenOrHasHiddenAncestor() {
                return original;
            }
            let Some(parent) = (unsafe { clip.superview() }) else {
                return original;
            };
            if event.r#type() == NSEventType::LeftMouseDown {
                let at = clip.convertPoint_fromView(event.locationInWindow(), None);
                let bounds = clip.bounds();
                let inside = (bounds.origin.x..bounds.origin.x + bounds.size.width).contains(&at.x)
                    && (bounds.origin.y..bounds.origin.y + bounds.size.height).contains(&at.y)
                    && !clip.notification_at(at);
                let already_focused = window
                    .firstResponder()
                    .and_then(|responder| responder.downcast::<NSView>().ok())
                    .is_some_and(|responder| responder.isDescendantOf(&clip));
                sent_down.set(inside && !already_focused);
                if sent_down.get() {
                    parent.mouseDown(event);
                }
            } else if sent_down.replace(false) {
                parent.mouseUp(event);
            }
            original
        });
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp,
                &listener,
            )
            .map(Self)
        }
    }
}

impl Drop for PointerFocus {
    fn drop(&mut self) {
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

pub(crate) struct Html {
    markup: SharedString,
    local: bool,
    assets: Option<AssetRoot>,
    view: Rc<RefCell<Option<Hosted>>>,
}
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn sandbox(body: &str) -> String {
    let color = |value: vorkui::Hsla| {
        let value: vorkui::Rgba = value.into();
        format!(
            "#{:02x}{:02x}{:02x}",
            (value.r * 255.) as u8,
            (value.g * 255.) as u8,
            (value.b * 255.) as u8
        )
    };
    let foreground = color(vorkspace_ui::theme::content(1.));
    let accent = color(vorkspace_ui::theme::accent_color());
    let background = "#141414";
    let muted = "#969696";
    let surface = "#222222";
    let border = "#383838";
    let source = format!(
        "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'unsafe-inline' https:; style-src 'unsafe-inline' https:; img-src data: blob: https:; font-src data: https:; media-src data: blob: https:; worker-src blob:; connect-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'\"><meta name=viewport content=\"width=device-width,initial-scale=1\"><style>:root{{--background:{background};--foreground:{foreground};--muted:{muted};--surface:{surface};--border:{border};--accent:{accent};--link:{accent};--positive:#10b981;--negative:#f43f5e;--chart-1:{accent};--chart-2:#10b981;--chart-3:#f59e0b;--chart-4:#f43f5e;--chart-5:#a78bfa;--chart-6:#22d3ee;--font-sans:system-ui;--font-bot:ui-monospace,monospace;--radius:{corner}px;color-scheme:dark}}body{{font:14px var(--font-sans);margin:20px;color:var(--foreground);background:var(--background)}}a{{color:var(--link)}}</style>{body}{diagrams}",
        corner = radius::SURFACE,
        diagrams = mermaid_support(body),
    );
    iframe(&source, background)
}

fn local_source(body: &str) -> String {
    let base = assets::BASE;
    // The asset base also changes where WebKit resolves a bare fragment link.
    // Keep those clicks in the current opaque document.
    let navigation = r##"<script>
document.addEventListener('click', event => {
  if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  const link = event.target instanceof Element && event.target.closest('a[href], area[href]');
  const href = link && link.getAttribute('href')?.trim();
  const target = link && link.getAttribute('target');
  if (!href || !href.startsWith('#') || (target && target.toLowerCase() !== '_self') || link.hasAttribute('download')) return;
  event.preventDefault();
  location.assign('about:srcdoc' + href);
});
addEventListener('message', event => {
  if (event.source !== parent) return;
  if (event.data === 'read-position') event.ports[0]?.postMessage({scrollX, scrollY});
  else if (Number.isFinite(event.data?.scrollY)) {
    scrollTo({left:event.data.scrollX, top:event.data.scrollY, behavior:'instant'});
  }
});
</script>"##;
    format!(
        "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'unsafe-inline' {base}; style-src 'unsafe-inline' {base}; img-src data: blob: {base}; font-src data: {base}; media-src data: blob: {base}; connect-src 'none'; worker-src 'none'; frame-src 'none'; base-uri {base}; form-action 'none'\"><meta name=\"referrer\" content=\"no-referrer\"><base href=\"{base}\">{navigation}{body}",
    )
}

fn local_sandbox(body: &str) -> String {
    iframe(&local_source(body), "#ffffff")
}

// The outer document relays only the old frame's numeric scroll position.
// No messages cross into the app. The source is passed as data, never as script.
const RELOAD_FRAME: &str = r#"
const frame = document.querySelector('iframe');
const {port1, port2} = new MessageChannel();
frame.pendingReload = port1;
const position = await new Promise(resolve => {
  const timeout = setTimeout(resolve, 100);
  port1.onmessage = event => {
    clearTimeout(timeout);
    const {scrollX, scrollY} = event.data ?? {};
    resolve(Number.isFinite(scrollX) && Number.isFinite(scrollY) ? {scrollX, scrollY} : null);
  };
  frame.contentWindow.postMessage('read-position', '*', [port2]);
});
port1.close();
if (frame.pendingReload !== port1) return;
if (position) frame.addEventListener('load', () => {
  if (frame.pendingReload === port1) frame.contentWindow.postMessage(position, '*');
}, {once:true});
frame.srcdoc = source;
"#;

fn iframe(source: &str, background: &str) -> String {
    format!(
        "<!doctype html><style>html,body,iframe{{margin:0;border:0;width:100%;height:100%;overflow:hidden;background:{background}}}</style><iframe title=\"HTML document\" sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" srcdoc=\"{}\"></iframe>",
        escape(source)
    )
}

/// Pele draws `<pre class="mermaid">` and ```mermaid code blocks in the
/// document's own sandbox, themed by its variables. Only documents that use
/// Mermaid carry the renderer.
fn mermaid_support(body: &str) -> String {
    if !uses_mermaid_class(body) {
        return String::new();
    }
    format!(
        "<style>.pele{{--pele-bg:var(--background);--pele-fg:var(--foreground);--pele-muted:var(--muted);--pele-line:var(--muted);--pele-surface:var(--surface);--pele-surface-alt:var(--border);--pele-border:var(--border);--pele-accent:var(--accent);--pele-font:var(--font-sans)}}</style><script>{}</script><script>for(const el of document.querySelectorAll('pre.mermaid,code.language-mermaid')){{const host=el.tagName==='CODE'&&el.parentElement&&el.parentElement.tagName==='PRE'?el.parentElement:el;try{{pele.mount(host,el.textContent)}}catch(e){{}}}}</script>",
        include_str!("../../assets/pele.global.js")
    )
}
/// Whether any `class` attribute holds a `mermaid` or `language-mermaid`
/// token, in any quote style or order. The mount script's selectors then
/// decide what is drawn.
fn uses_mermaid_class(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("class") {
        let before = rest[..at].chars().next_back();
        let after = rest[at + "class".len()..].trim_start();
        rest = &rest[at + "class".len()..];
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            continue;
        };
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or_default(),
        };
        if value
            .split_whitespace()
            .any(|token| matches!(token, "mermaid" | "language-mermaid"))
        {
            return true;
        }
    }
    false
}
impl Html {
    pub(crate) fn new(body: String) -> Self {
        Self {
            markup: sandbox(&body).into(),
            local: false,
            assets: None,
            view: Default::default(),
        }
    }

    pub(crate) fn local(body: SharedString, assets: Option<AssetRoot>) -> Self {
        Self {
            markup: body,
            local: true,
            assets,
            view: Default::default(),
        }
    }

    pub(crate) fn reload_local(&mut self, body: SharedString, cx: &mut Context<Self>) {
        debug_assert!(self.local);
        self.markup = body;
        if let Some(root) = &self.assets {
            root.clear_requests();
        }
        let view = self.view.borrow();
        let Some(host) = view.as_ref() else {
            cx.notify();
            return;
        };
        let web = &host.web;
        let mtm = web.mtm();
        // The named argument is an NSString in WebKit's isolated client world.
        unsafe {
            if web.isLoading() || web.URL().is_none() {
                web.loadHTMLString_baseURL(&NSString::from_str(&local_sandbox(&self.markup)), None);
                return;
            }
            let source = NSString::from_str(&local_source(&self.markup));
            let args = NSDictionary::from_slices(
                &[&*NSString::from_str("source")],
                &[&*source as &AnyObject],
            );
            web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(RELOAD_FRAME),
                Some(&args),
                None,
                &WKContentWorld::defaultClientWorld(mtm),
                None,
            );
        }
    }

    pub(crate) fn hide(&self) {
        if let Some(view) = self.view.borrow().as_ref()
            && !view.clip.isHidden()
        {
            view.clip.setHidden(true);
            invalidate_parent_cursor_rects(&view.clip);
        }
    }
}
impl vorkui::Render for Html {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        {
            let view = self.view.clone();
            let html = self.markup.clone();
            let app = cx.to_async();
            let local = self.local;
            let assets = self.assets.clone();
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let Ok(handle) = HasWindowHandle::window_handle(window) else {
                        return;
                    };
                    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                        return;
                    };
                    // VorkUI keeps its AppKit content view alive throughout paint.
                    let parent = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
                    let clipped = bounds.intersect(&window.content_mask().bounds);
                    let mut view = view.borrow_mut();
                    if clipped.size.width <= vorkui::px(0.) || clipped.size.height <= vorkui::px(0.)
                    {
                        if let Some(view) = view.as_ref()
                            && !view.clip.isHidden()
                        {
                            view.clip.setHidden(true);
                            invalidate_parent_cursor_rects(&view.clip);
                        }
                        return;
                    }
                    let scale = f64::from(window.ui_scale());
                    let width = f64::from(bounds.size.width) * scale;
                    let height = f64::from(bounds.size.height) * scale;
                    let rect = host_rect(parent, window, clipped);
                    // Keep the document at its full layout size while its
                    // native host follows VorkUI's moving content mask.
                    let web_rect = NSRect::new(
                        NSPoint::new(
                            f64::from(bounds.left() - clipped.left()) * scale,
                            f64::from(bounds.top() - clipped.top()) * scale,
                        ),
                        NSSize::new(width, height),
                    );
                    if view.is_none() {
                        let Some(mtm) = MainThreadMarker::new() else {
                            return;
                        };
                        // The artifact WebView has no script message handlers.
                        let hosted = unsafe {
                            let clip = ArtifactClip::alloc(mtm).set_ivars(Cell::default());
                            let clip: Retained<ArtifactClip> =
                                msg_send![super(clip), initWithFrame: rect];
                            clip.setWantsLayer(true);
                            clip.setClipsToBounds(true);
                            let config = WKWebViewConfiguration::new(mtm);
                            vorkspace_macos::webkit::name_process(&config);
                            config
                                .preferences()
                                .setJavaScriptCanOpenWindowsAutomatically(false);
                            config.setWebsiteDataStore(
                                &WKWebsiteDataStore::nonPersistentDataStore(mtm),
                            );
                            if let Some(root) = assets.clone() {
                                assets::install(&config, root, app.clone(), mtm);
                            }
                            let web = WKWebView::initWithFrame_configuration(
                                WKWebView::alloc(mtm),
                                web_rect,
                                &config,
                            );
                            let guard = NavigationGuard::alloc(mtm).set_ivars(Navigation {
                                app: app.clone(),
                                artifact: !local,
                            });
                            let guard: Retained<NavigationGuard> = msg_send![super(guard), init];
                            web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*guard)));
                            let page = if local {
                                NSString::from_str(&local_sandbox(&html))
                            } else {
                                NSString::from_str(&html)
                            };
                            web.loadHTMLString_baseURL(&page, None);
                            clip.addSubview(&web);
                            let pointer = if local {
                                PointerFocus::install(&clip, mtm)
                            } else {
                                None
                            };
                            Hosted {
                                clip,
                                web,
                                _guard: guard,
                                _pointer: pointer,
                            }
                        };
                        *view = Some(hosted);
                    }
                    if let Some(view) = view.as_mut() {
                        let mut cursor_rects_changed = unsafe { view.clip.superview() }
                            .as_deref()
                            .is_none_or(|superview| !std::ptr::eq(superview, parent));
                        // Paint order is stacking order: a departing page painted last
                        // has to rise back above the page that arrived after it.
                        let frontmost = parent
                            .subviews()
                            .lastObject()
                            .is_some_and(|last| std::ptr::eq(&*last, &**view.clip));
                        if !frontmost {
                            parent.addSubview_positioned_relativeTo(
                                &view.clip,
                                NSWindowOrderingMode::Above,
                                None,
                            );
                        }
                        if view.clip.frame() != rect {
                            view.clip.setFrame(rect);
                            cursor_rects_changed = true;
                        }
                        view.web.setFrame(web_rect);
                        // The owned WebKit view is used only on the main thread.
                        unsafe {
                            if view.web.pageZoom() != scale {
                                view.web.setPageZoom(scale);
                            }
                        }
                        if view.clip.isHidden() {
                            view.clip.setHidden(false);
                            cursor_rects_changed = true;
                        }
                        if cursor_rects_changed {
                            invalidate_parent_cursor_rects(&view.clip);
                        }
                    }
                },
            )
            .size_full()
            .into_any_element()
        }
    }
}
impl Drop for Html {
    fn drop(&mut self) {
        if let Some(view) = self.view.borrow_mut().take() {
            view.clip.removeFromSuperview();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_markup_runs_in_the_opaque_frame_with_only_scoped_asset_sources() {
        let markup = local_sandbox(r#""><script>document.title = 'ready'</script>"#);
        assert!(markup.contains("sandbox=\"allow-scripts\""));
        assert!(markup.contains("srcdoc=\""));
        assert!(!markup.contains("allow-same-origin"));
        assert!(!markup.contains("allow-popups"));
        assert!(!markup.contains("file://"));
        assert!(!markup.contains("https:"));
        assert!(markup.contains("vorkspace-preview://local/"));
        assert!(markup.contains("connect-src 'none'"));
        assert!(markup.contains("&lt;script&gt;"));
        assert!(!markup.contains("<script>"));
    }

    #[test]
    fn generated_markup_cannot_escape_the_opaque_iframe() {
        let html = sandbox("\"><script>window.top.postMessage('x','*')</script>");
        assert!(html.contains("sandbox=\"allow-scripts\""));
        assert!(!html.contains("allow-same-origin"));
        assert!(html.contains("connect-src 'none'"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
    }
    #[test]
    fn only_mermaid_documents_carry_pele() {
        assert!(!sandbox("<p>No diagrams</p>").contains("pele.mount"));
        let html = sandbox("<pre class=\"mermaid\">flowchart LR\n A --> B</pre>");
        assert!(html.contains("pele.mount"));
        assert!(html.contains("--pele-bg:var(--background)"));
        // Still inside the opaque iframe's escaped source.
        assert!(!html.contains("<script>"));
        // Any quote style or class order.
        for body in [
            "<pre class='mermaid'>flowchart LR\n A --> B</pre>",
            "<pre class=\"diagram mermaid\">flowchart LR\n A --> B</pre>",
            "<PRE CLASS = mermaid>flowchart LR\n A --> B</PRE>",
            "<pre><code class=\"hljs language-mermaid\">flowchart LR</code></pre>",
        ] {
            assert!(sandbox(body).contains("pele.mount"), "{body}");
        }
        // Mentions and lookalike classes carry nothing.
        for body in [
            "<p>Mermaid diagrams are supported.</p>",
            "<pre class=\"mermaid-like\">x</pre>",
            "<pre data-class=\"mermaid\">x</pre>",
        ] {
            assert!(!sandbox(body).contains("pele.mount"), "{body}");
        }
    }
}
