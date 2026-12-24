//! AppKit panels are asynchronous. Only the isolated test backend holds
//! dialog replies and clipboard contents in memory.
use crate::*;
use futures::channel::oneshot::{self, Receiver, Sender};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::PathBuf,
    sync::Arc,
};

#[derive(Debug, Clone)]
pub enum ClipboardEntry {
    String(String),
    ExternalPaths(ExternalPaths),
    Image(Arc<Image>),
}
#[derive(Debug, Clone)]
pub struct ClipboardItem {
    pub entries: Vec<ClipboardEntry>,
}
impl ClipboardItem {
    pub fn new_string(text: String) -> Self {
        Self {
            entries: vec![ClipboardEntry::String(text)],
        }
    }
    pub fn entries(&self) -> &[ClipboardEntry] {
        &self.entries
    }
    pub fn text(&self) -> Option<String> {
        self.entries.iter().find_map(|entry| match entry {
            ClipboardEntry::String(text) => Some(text.clone()),
            _ => None,
        })
    }
}
pub struct PathPromptOptions {
    pub files: bool,
    pub directories: bool,
    pub multiple: bool,
    pub prompt: Option<SharedString>,
}
#[derive(Clone, Copy)]
pub enum PromptLevel {
    Warning,
    Critical,
}
type Paths = Result<Option<Vec<PathBuf>>>;
#[cfg(feature = "test-support")]
#[derive(Default)]
pub(crate) struct Dialogs {
    pub pending: std::collections::VecDeque<(String, Vec<String>, Sender<usize>)>,
}

unsafe extern "C" {
    fn vk_read_clipboard(
        context: *mut c_void,
        add: extern "C" fn(*mut c_void, u32, *const u8, usize),
    );
    fn vk_write_clipboard(kind: u32, bytes: *const u8, length: usize);
    fn vk_open_panel(
        options: *const c_char,
        context: *mut c_void,
        finish: extern "C" fn(*mut c_void, *const c_char),
    );
    fn vk_alert(
        view: *mut c_void,
        details: *const c_char,
        context: *mut c_void,
        finish: extern "C" fn(*mut c_void, usize),
    );
}
extern "C" fn add_entry(data: *mut c_void, kind: u32, bytes: *const u8, n: usize) {
    // AppKit passes an immutable range while it owns the pasteboard item.
    let payload = if n == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, n) }
    };
    let item = unsafe { &mut *data.cast::<ClipboardItem>() };
    let entry = match kind {
        1 => ClipboardEntry::String(String::from_utf8_lossy(payload).into_owned()),
        2 => ClipboardEntry::ExternalPaths(ExternalPaths(
            serde_json::from_slice(payload).unwrap_or_default(),
        )),
        3 => ClipboardEntry::Image(Arc::new(Image::from_bytes(
            ImageFormat::Png,
            payload.to_vec(),
        ))),
        _ => return,
    };
    item.entries.push(entry);
}
extern "C" fn open_complete(data: *mut c_void, paths: *const c_char) {
    // Each panel calls its completion exactly once, including on cancel.
    let sender = unsafe { Box::from_raw(data.cast::<Sender<Paths>>()) };
    let picked = if paths.is_null() {
        Ok(None)
    } else {
        serde_json::from_slice(unsafe { CStr::from_ptr(paths) }.to_bytes())
            .map(Some)
            .map_err(Into::into)
    };
    let _ = sender.send(picked);
}
extern "C" fn alert_complete(data: *mut c_void, choice: usize) {
    let sender = unsafe { Box::from_raw(data.cast::<Sender<usize>>()) };
    let _ = sender.send(choice);
}
impl App {
    pub fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        if self.is_test() {
            return self.clipboard.clone();
        }
        let mut data = ClipboardItem { entries: vec![] };
        unsafe {
            vk_read_clipboard((&mut data as *mut ClipboardItem).cast(), add_entry);
        }
        (!data.entries.is_empty()).then_some(data)
    }
    pub fn write_to_clipboard(&mut self, item: ClipboardItem) {
        if self.is_test() {
            self.clipboard = Some(item);
            return;
        }
        match item.entries.first() {
            Some(ClipboardEntry::String(s)) => unsafe {
                vk_write_clipboard(1, s.as_ptr(), s.len())
            },
            Some(ClipboardEntry::ExternalPaths(p)) => {
                if let Ok(bytes) = serde_json::to_vec(p.paths()) {
                    unsafe {
                        vk_write_clipboard(2, bytes.as_ptr(), bytes.len());
                    }
                }
            }
            Some(ClipboardEntry::Image(image)) => unsafe {
                vk_write_clipboard(3, image.bytes().as_ptr(), image.bytes().len())
            },
            None => {}
        }
    }
    pub fn prompt_for_paths(&self, options: PathPromptOptions) -> Receiver<Paths> {
        let (tx, rx) = oneshot::channel();
        if self.is_test() {
            let _ = tx.send(Ok(None));
            return rx;
        }
        let payload = serde_json::json!({"files":options.files,"directories":options.directories,
            "multiple":options.multiple,"prompt":options.prompt});
        let bytes = CString::new(payload.to_string()).unwrap();
        unsafe {
            vk_open_panel(
                bytes.as_ptr(),
                Box::into_raw(Box::new(tx)).cast(),
                open_complete,
            );
        }
        rx
    }
}
impl Window {
    pub fn prompt(
        &mut self,
        level: PromptLevel,
        title: &str,
        detail: Option<&str>,
        buttons: &[&str],
        cx: &mut App,
    ) -> Receiver<usize> {
        let (tx, rx) = oneshot::channel();
        if let Some(host) = &self.native {
            let payload = serde_json::json!({"title":title,"detail":detail,"critical":matches!(level,PromptLevel::Critical),"buttons":buttons});
            let bytes = CString::new(payload.to_string()).unwrap();
            unsafe {
                vk_alert(
                    host.view().as_ptr(),
                    bytes.as_ptr(),
                    Box::into_raw(Box::new(tx)).cast(),
                    alert_complete,
                );
            }
        } else if cx.is_test() {
            #[cfg(feature = "test-support")]
            cx.dialogs.pending.push_back((
                title.to_string(),
                buttons.iter().map(|s| s.to_string()).collect(),
                tx,
            ));
        }
        rx
    }
}
