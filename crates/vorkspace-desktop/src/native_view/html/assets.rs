//! WebKit can request ordinary assets below one document directory.
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::ProtocolObject,
};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSString, NSURL,
    NSURLErrorDomain, NSURLErrorFileDoesNotExist,
};
use objc2_web_kit::{WKURLSchemeHandler, WKURLSchemeTask, WKWebView, WKWebViewConfiguration};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::CString,
    fs::{File, Metadata},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(super) const SCHEME: &str = "vorkspace-preview";
pub(super) const BASE: &str = "vorkspace-preview://local/";
const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ACTIVE_REQUESTS: usize = 32;
const MAX_TRACKED_ASSETS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Revision {
    inode: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for Revision {
    fn from(info: &Metadata) -> Self {
        Self {
            inode: info.ino(),
            len: info.len(),
            modified: (info.mtime(), info.mtime_nsec()),
            changed: (info.ctime(), info.ctime_nsec()),
        }
    }
}

#[derive(Clone)]
pub(crate) struct AssetRoot {
    directory: Arc<File>,
    identity: (u64, u64),
    requested: Arc<Mutex<HashMap<PathBuf, Option<Revision>>>>,
}

impl PartialEq for AssetRoot {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

impl Eq for AssetRoot {}

impl AssetRoot {
    pub(crate) fn open(path: &Path) -> Option<Self> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(path)
            .ok()?;
        let info = file.metadata().ok()?;
        Some(Self {
            directory: Arc::new(file),
            identity: (info.dev(), info.ino()),
            requested: Default::default(),
        })
    }

    pub(crate) fn still_names(&self, directory: &Path) -> bool {
        std::fs::metadata(directory).is_ok_and(|info| (info.dev(), info.ino()) == self.identity)
    }

    pub(super) fn clear_requests(&self) {
        if let Ok(mut requested) = self.requested.lock() {
            requested.clear();
        }
    }

    pub(crate) fn requested_assets_changed(&self) -> bool {
        let Ok(requested) = self.requested.lock().map(|paths| paths.clone()) else {
            return false;
        };
        requested
            .iter()
            .any(|(path, revision)| self.open_asset(path).map(|(_, current)| current) != *revision)
    }

    fn open_asset(&self, path: &Path) -> Option<(File, Revision)> {
        // Every component is relative to an already-open directory. Never
        // follow a symlink or reopen an absolute path after validation.
        let mut parent = None::<File>;
        let mut components = path.components().peekable();
        while let Some(std::path::Component::Normal(segment)) = components.next() {
            let name = CString::new(segment.as_encoded_bytes()).ok()?;
            let directory = parent.as_ref().unwrap_or(&self.directory);
            let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            let flags = if components.peek().is_some() {
                flags | libc::O_DIRECTORY
            } else {
                flags
            };
            // Neither the directory fd nor the C string can be dropped during openat.
            let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
            if fd < 0 {
                return None;
            }
            // openat returned a fresh owned descriptor.
            parent = Some(unsafe { File::from_raw_fd(fd) });
        }
        let file = parent?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_ASSET_BYTES || meta.dev() != self.identity.0 {
            return None;
        }
        Some((file, Revision::from(&meta)))
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        let asset = self.open_asset(path);
        if let Ok(mut requested) = self.requested.lock()
            && (requested.len() < MAX_TRACKED_ASSETS || requested.contains_key(path))
        {
            requested.insert(
                path.to_owned(),
                asset.as_ref().map(|(_, revision)| *revision),
            );
        }
        let (file, _) = asset?;
        let mut bytes = Vec::new();
        file.take(MAX_ASSET_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_ASSET_BYTES).then_some(bytes)
    }
}

fn asset_path(url: &str) -> Option<(PathBuf, &'static str)> {
    let relative = url.strip_prefix(BASE)?.split(['?', '#']).next()?;
    if relative.len() > 4 * libc::PATH_MAX as usize {
        return None;
    }
    let mut path = PathBuf::new();
    for encoded in relative.split('/') {
        let component = NSString::from_str(encoded)
            .stringByRemovingPercentEncoding()?
            .to_string();
        if component.is_empty()
            || component.starts_with('.')
            || component.contains(['/', '\\', '\0'])
        {
            return None;
        }
        path.push(component);
    }
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let mime = match extension.as_str() {
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "ttf" => "font/ttf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => return None,
    };
    Some((path, mime))
}

struct Handler {
    root: AssetRoot,
    app: vorkui::AsyncApp,
    pending: Rc<RefCell<HashMap<usize, vorkui::Task<()>>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "VorkspaceDocumentAssets"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Handler]
    struct AssetHandler;
    unsafe impl NSObjectProtocol for AssetHandler {}
    unsafe impl WKURLSchemeHandler for AssetHandler {
        #[unsafe(method(webView:startURLSchemeTask:))]
        unsafe fn start(&self, _: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            let request = unsafe { task.request() };
            let resolved = (|| {
                if request.HTTPMethod()?.to_string() != "GET" {
                    return None;
                }
                let url = request.URL()?;
                let (path, mime) = asset_path(&url.absoluteString()?.to_string())?;
                Some((url, path, mime))
            })();
            let state = self.ivars();
            let Some((url, path, mime)) =
                resolved.filter(|_| state.pending.borrow().len() < MAX_ACTIVE_REQUESTS)
            else {
                fail(task);
                return;
            };
            let key = std::ptr::from_ref(task) as usize;
            // WebKit owns this task for the callback. Keep it alive while its
            // asynchronous read runs and release it promptly on cancellation.
            let task = unsafe { Retained::retain(std::ptr::from_ref(task).cast_mut()) }
                .expect("WebKit passed a non-null task");
            let root = state.root.clone();
            let read = state
                .app
                .background_executor()
                .spawn(async move { root.read(&path) });
            let pending = Rc::downgrade(&state.pending);
            let job = state.app.foreground_executor().spawn(async move {
                let data = read.await;
                let Some(pending) = pending.upgrade() else {
                    return;
                };
                let Some(_current) = pending.borrow_mut().remove(&key) else {
                    return;
                };
                if let Some(bytes) = data {
                    deliver(&task, &url, mime, &bytes);
                } else {
                    fail(&task);
                }
            });
            state.pending.borrow_mut().insert(key, job);
        }
        #[unsafe(method(webView:stopURLSchemeTask:))]
        unsafe fn stop(&self, _: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            let key = std::ptr::from_ref(task) as usize;
            self.ivars().pending.borrow_mut().remove(&key);
        }
    }
);

fn fail(task: &ProtocolObject<dyn WKURLSchemeTask>) {
    unsafe {
        task.didFailWithError(&NSError::errorWithDomain_code_userInfo(
            NSURLErrorDomain,
            NSURLErrorFileDoesNotExist,
            None,
        ));
    }
}

fn deliver(task: &ProtocolObject<dyn WKURLSchemeTask>, url: &NSURL, mime: &str, bytes: &[u8]) {
    let length = bytes.len().to_string();
    let headers = NSDictionary::from_slices(
        &[
            &*NSString::from_str("Content-Type"),
            &*NSString::from_str("Content-Length"),
            &*NSString::from_str("Access-Control-Allow-Origin"),
            &*NSString::from_str("Cache-Control"),
            &*NSString::from_str("X-Content-Type-Options"),
        ],
        &[
            &*NSString::from_str(mime),
            &*NSString::from_str(&length),
            &*NSString::from_str("*"),
            &*NSString::from_str("no-store"),
            &*NSString::from_str("nosniff"),
        ],
    );
    let Some(response) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        url,
        200,
        Some(&NSString::from_str("HTTP/1.1")),
        Some(&headers),
    ) else {
        fail(task);
        return;
    };
    unsafe {
        task.didReceiveResponse(&response);
        task.didReceiveData(&NSData::with_bytes(bytes));
        task.didFinish();
    }
}

pub(super) fn install(
    config: &WKWebViewConfiguration,
    root: AssetRoot,
    app: vorkui::AsyncApp,
    mtm: MainThreadMarker,
) {
    let handler = AssetHandler::alloc(mtm).set_ivars(Handler {
        root,
        app,
        pending: Default::default(),
    });
    // The configuration retains its handler for the lifetime of the WKWebView.
    unsafe {
        let handler: Retained<AssetHandler> = msg_send![super(handler), init];
        config.setURLSchemeHandler_forURLScheme(
            Some(ProtocolObject::from_ref(&*handler)),
            &NSString::from_str(SCHEME),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_requested_assets_invalidate_a_page() {
        let directory = tempfile::tempdir().unwrap();
        let root = AssetRoot::open(directory.path()).unwrap();
        let script = Path::new("script.js");
        let missing = Path::new("missing.css");
        std::fs::write(directory.path().join(script), "old").unwrap();
        assert_eq!(root.read(script).unwrap(), b"old");
        assert!(root.read(missing).is_none());
        assert!(!root.requested_assets_changed());

        let replacement = directory.path().join("replacement.js");
        std::fs::write(&replacement, "new").unwrap();
        assert!(!root.requested_assets_changed());
        std::fs::rename(&replacement, directory.path().join(script)).unwrap();
        assert!(root.requested_assets_changed());

        let root = AssetRoot::open(directory.path()).unwrap();
        assert_eq!(root.read(script).unwrap(), b"new");
        assert!(root.read(missing).is_none());
        assert!(!root.requested_assets_changed());
        std::fs::write(directory.path().join(missing), "p {}").unwrap();
        assert!(root.requested_assets_changed());
    }

    #[test]
    fn only_scoped_assets_are_available_even_when_links_or_directories_are_replaced() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let public = project.path().join("assets");
        let private = other.path().join("secret.js");
        std::fs::create_dir(&public).unwrap();
        std::fs::write(public.join("view #1.js"), "public").unwrap();
        std::fs::write(&private, "private").unwrap();
        let root = AssetRoot::open(project.path()).unwrap();
        let (path, mime) =
            asset_path("vorkspace-preview://local/assets/view%20%231.js?v=2").unwrap();
        assert_eq!(mime, "text/javascript");
        assert_eq!(root.read(&path).unwrap(), b"public");
        for remote in [
            "https://example.com/view.css",
            "vorkspace-preview://elsewhere/view.js",
            "vorkspace-preview://local/%2e%2e/secret.js",
            "vorkspace-preview://local/%2Fsecret.js",
            "vorkspace-preview://local/.private/view.js",
            "vorkspace-preview://local/credentials.json",
        ] {
            assert!(asset_path(remote).is_none(), "{remote}");
        }
        std::os::unix::fs::symlink(private, public.join("alias.js")).unwrap();
        assert!(root.read(Path::new("assets/alias.js")).is_none());
        std::fs::rename(public, project.path().join("previous")).unwrap();
        std::os::unix::fs::symlink(other.path(), project.path().join("assets")).unwrap();
        assert!(root.read(Path::new("assets/secret.js")).is_none());
    }
}
