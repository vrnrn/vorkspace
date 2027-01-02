//! All Cocoa to Rust calls go through this main-thread boundary. AppKit
//! can ask synchronous text questions while a modal or a view is changing.
//! Such a query sees no focused editor until the outer operation completes.
use crate::*;
use crate::{
    app::Store,
    editing::{Edit, Reply},
};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_void},
    ops::Range,
    path::Path,
    ptr::NonNull,
    sync::Arc,
};

#[repr(C)]
#[derive(Default)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
impl From<Bounds<Pixels>> for Rect {
    fn from(b: Bounds<Pixels>) -> Self {
        Self {
            x: b.left().into(),
            y: b.top().into(),
            width: b.size.width.into(),
            height: b.size.height.into(),
        }
    }
}
#[repr(C)]
struct NativeEvent {
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
    kind: u32,
    modifiers: u32,
    button: u32,
    count: u32,
    flags: u32,
    key: *const c_char,
    characters: *const c_char,
}
#[repr(C)]
struct TextEvent {
    start: usize,
    length: usize,
    selection: usize,
    selected_length: usize,
    bounds: Rect,
    bytes: *const u8,
    count: usize,
    context: *mut c_void,
    respond: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
}
unsafe extern "C" {
    fn vk_run();
    fn vk_end();
    fn vk_activate(others: bool);
    fn vk_hide();
    fn vk_hide_others();
    fn vk_show_others();
    fn vk_screen(rect: *mut Rect) -> bool;
    fn vk_url(text: *const c_char);
    fn vk_reveal(path: *const c_char);
    fn vk_menu(json: *const c_char);
    fn vk_new_window(
        id: u64,
        frame: Rect,
        min_w: f64,
        min_h: f64,
        title: *const c_char,
        custom: bool,
        owns_drag: bool,
        background: u8,
        lights: TrafficLights,
    ) -> *mut c_void;
    fn vk_destroy(host: *mut c_void);
    fn vk_view(host: *mut c_void) -> *mut c_void;
    fn vk_layer(host: *mut c_void) -> *mut c_void;
    fn vk_scale(host: *mut c_void) -> f64;
    fn vk_fullscreen(host: *mut c_void) -> bool;
    fn vk_show(host: *mut c_void);
    fn vk_ui_scale(host: *mut c_void, scale: f32);
    fn vk_order_out(host: *mut c_void);
    fn vk_start_dictation(host: *mut c_void);
    fn vk_focus_content(host: *mut c_void);
    fn vk_background(host: *mut c_void, appearance: u8);
    fn vk_blur(host: *mut c_void, radius: u32) -> bool;
    fn vk_light(host: *mut c_void, light: bool);
    fn vk_toggle_fullscreen(host: *mut c_void);
    fn vk_zoom(host: *mut c_void);
    fn vk_minimize(host: *mut c_void);
    fn vk_double_click(host: *mut c_void);
    fn vk_drag(host: *mut c_void);
    fn vk_cursor(host: *mut c_void, kind: u8);
    fn vk_invalidate(host: *mut c_void);
    fn vk_animate(host: *mut c_void);
}

type Launch = Box<dyn FnOnce(&mut App)>;
thread_local! {
    static MAIN:RefCell<Option<Store>>=const{RefCell::new(None)};
    static START:RefCell<Option<Launch>>=const{RefCell::new(None)};
}
pub(crate) fn run(store: Store, start: Launch) {
    MAIN.set(Some(store));
    START.set(Some(start));
    unsafe {
        vk_run();
    }
    if let Some(app) = MAIN.take() {
        app.borrow().executor.1.stop();
    }
}
fn transaction<R>(event: impl FnOnce(&mut App) -> R) -> Option<R> {
    let state = MAIN.with_borrow(Clone::clone)?;
    let mut app = state.try_borrow_mut().ok()?;
    let result = event(&mut app);
    app.finish();
    Some(result)
}
fn event<R>(id: u64, job: impl FnOnce(&mut Window, &mut App) -> R) -> Option<R> {
    transaction(|app| {
        let handle = app.windows.get(&WindowId(id))?.window_handle();
        handle.update(app, |_, window, app| job(window, app)).ok()
    })?
}
pub(crate) fn post(id: WindowId, work: impl FnOnce(&mut Window, &mut App) + Send + 'static) {
    executor::on_queue(true, move || {
        event(id.0, work);
    });
}
pub(crate) fn exit() {
    unsafe {
        vk_end();
    }
}
pub(crate) fn activate(others: bool) {
    unsafe {
        vk_activate(others);
    }
}
pub(crate) fn hide() {
    unsafe {
        vk_hide();
    }
}
pub(crate) fn hide_others() {
    unsafe {
        vk_hide_others();
    }
}
pub(crate) fn show_others() {
    unsafe {
        vk_show_others();
    }
}
pub(crate) fn open_url(s: &str) {
    if let Ok(text) = CString::new(s) {
        unsafe {
            vk_url(text.as_ptr());
        }
    }
}
pub(crate) fn reveal(path: &Path) {
    if let Ok(s) = CString::new(path.as_os_str().as_encoded_bytes()) {
        unsafe { vk_reveal(s.as_ptr()) }
    }
}
pub(crate) fn screen() -> Option<Screen> {
    let mut b = Rect::default();
    if !unsafe { vk_screen(&mut b) } {
        return None;
    }
    Some(Screen(Bounds::new(
        point(px(b.x as f32), px(b.y as f32)),
        size(px(b.width as f32), px(b.height as f32)),
    )))
}

fn menu_shortcut<'a>(keys: &'a Keymap, action: &dyn Action) -> (&'a str, u8) {
    // AppKit accepts a single key equivalent. Respect the last matching
    // shortcut, as we do when dispatching a key in the focused window.
    let Some(binding) = keys
        .bindings()
        .rfind(|binding| binding.action().name() == action.name())
    else {
        return ("", 0);
    };
    let stroke = binding.keystroke();
    let name = match stroke.key.as_str() {
        "tab" => "\t",
        "enter" => "\r",
        "escape" => "\u{1b}",
        "backspace" => "\u{8}",
        "space" => " ",
        single if single.chars().count() == 1 => single,
        _ => "",
    };
    let m = stroke.modifiers;
    let mask =
        m.platform as u8 | (m.alt as u8) << 1 | (m.control as u8) << 2 | (m.shift as u8) << 3;
    (name, mask)
}

fn menu_definition(menu: Menu, keys: &Keymap, actions: &mut Vec<Box<dyn Action>>) -> Value {
    let children = menu
        .items
        .into_iter()
        .map(|item| match item {
            MenuItem::Separator => json!({}),
            MenuItem::Submenu(child) => menu_definition(child, keys, actions),
            MenuItem::System(name, SystemMenuType::Services) => {
                json!({"name": name, "services": true, "children": []})
            }
            MenuItem::Action {
                name,
                action,
                os_action,
                checked,
            } => {
                let index = actions.len();
                let (key, modifiers) = menu_shortcut(keys, &*action);
                let selector = os_action.map(|action| match action {
                    OsAction::Undo => "undo:",
                    OsAction::Redo => "redo:",
                    OsAction::Copy => "copy:",
                    OsAction::Cut => "cut:",
                    OsAction::Paste => "paste:",
                    OsAction::SelectAll => "selectAll:",
                });
                actions.push(action);
                json!({
                    "name": name, "key": key, "modifiers": modifiers,
                    "index": index, "edit": selector, "checked": checked,
                })
            }
        })
        .collect::<Vec<_>>();
    json!({"name": menu.name, "children": children})
}

pub(crate) fn install_menu(menus: Vec<Menu>, keys: &Keymap) -> Vec<Box<dyn Action>> {
    let mut actions = vec![];
    let menu = menus
        .into_iter()
        .map(|menu| menu_definition(menu, keys, &mut actions))
        .collect::<Vec<_>>();
    let data = CString::new(serde_json::to_vec(&menu).unwrap()).unwrap();
    unsafe {
        vk_menu(data.as_ptr());
    }
    actions
}

pub(crate) struct NativeWindow {
    host: NonNull<c_void>,
    accessibility: RefCell<Option<accesskit_macos::SubclassingAdapter>>,
}
impl NativeWindow {
    pub fn new(id: WindowId, bounds: Bounds<Pixels>, opts: &WindowOptions) -> Result<Self> {
        let title = opts.titlebar.as_ref();
        let name = CString::new(
            title
                .and_then(|t| t.title.as_deref())
                .unwrap_or("Vorkspace"),
        )?;
        let lights = title.and_then(|t| t.traffic_lights).unwrap_or_default();
        let min = opts.window_min_size.unwrap_or_default();
        let host = NonNull::new(unsafe {
            vk_new_window(
                id.0,
                bounds.into(),
                min.width.into(),
                min.height.into(),
                name.as_ptr(),
                title.is_some_and(|t| t.appears_transparent),
                opts.app_owns_titlebar_drag,
                opts.window_background as u8,
                lights,
            )
        })
        .ok_or_else(|| anyhow!("could not open Mac window"))?;
        let adapter = unsafe {
            accesskit_macos::SubclassingAdapter::new(
                vk_view(host.as_ptr()),
                access::Delegate(id),
                access::Delegate(id),
            )
        };
        Ok(Self {
            host,
            accessibility: RefCell::new(Some(adapter)),
        })
    }
    pub fn view(&self) -> NonNull<c_void> {
        NonNull::new(unsafe { vk_view(self.ptr()) }).unwrap()
    }
    pub fn layer(&self) -> NonNull<c_void> {
        NonNull::new(unsafe { vk_layer(self.ptr()) }).unwrap()
    }
    fn ptr(&self) -> *mut c_void {
        self.host.as_ptr()
    }
    pub fn scale(&self) -> f32 {
        unsafe { vk_scale(self.ptr()) as f32 }
    }
    pub fn fullscreen(&self) -> bool {
        unsafe { vk_fullscreen(self.ptr()) }
    }
    pub fn show(&self) {
        unsafe {
            vk_show(self.ptr());
        }
    }
    pub(crate) fn blur(&self, radius: u32) -> bool {
        unsafe { vk_blur(self.ptr(), radius) }
    }
    pub(crate) fn light(&self, light: bool) {
        unsafe { vk_light(self.ptr(), light) }
    }
    pub fn background(&self, mode: WindowBackgroundAppearance) {
        unsafe {
            vk_background(self.ptr(), mode as u8);
        }
    }
    pub fn set_ui_scale(&self, scale: f32) {
        unsafe { vk_ui_scale(self.ptr(), scale) }
    }
    pub fn hide(&self) {
        unsafe { vk_order_out(self.ptr()) }
    }
    pub fn start_dictation(&self) {
        unsafe { vk_start_dictation(self.ptr()) }
    }
    pub fn focus_content(&self) {
        unsafe { vk_focus_content(self.ptr()) }
    }
    pub fn zoom(&self) {
        unsafe {
            vk_zoom(self.ptr());
        }
    }
    pub fn minimize(&self) {
        unsafe {
            vk_minimize(self.ptr());
        }
    }
    pub fn toggle_fullscreen(&self) {
        unsafe {
            vk_toggle_fullscreen(self.ptr());
        }
    }
    pub fn double_click(&self) {
        unsafe {
            vk_double_click(self.ptr());
        }
    }
    pub fn drag(&self) {
        unsafe {
            vk_drag(self.ptr());
        }
    }
    pub fn cursor(&self, style: CursorStyle) {
        unsafe {
            vk_cursor(self.ptr(), style as u8);
        }
    }
    pub fn invalidate(&self) {
        unsafe {
            vk_invalidate(self.ptr());
        }
    }
    pub fn animate(&self) {
        unsafe {
            vk_animate(self.ptr());
        }
    }
    pub fn focus(&self, value: bool) {
        let events = self
            .accessibility
            .borrow_mut()
            .as_mut()
            .and_then(|a| a.update_view_focus_state(value));
        if let Some(events) = events {
            events.raise();
        }
    }
    fn publish(
        &self,
        access: &mut access::Tree,
        frame: &cache::Frame,
        focus: Option<&FocusHandle>,
    ) {
        let events = self
            .accessibility
            .borrow_mut()
            .as_mut()
            .and_then(|a| a.update_if_active(|| access.take_update(frame, focus)));
        if let Some(events) = events {
            events.raise();
        }
    }
}
impl Drop for NativeWindow {
    fn drop(&mut self) {
        self.accessibility.take();
        unsafe {
            vk_destroy(self.ptr());
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn vk_launch() {
    if let Some(start) = START.take() {
        transaction(start);
    }
}
#[unsafe(no_mangle)]
extern "C" fn vk_reopen() {
    transaction(|app| {
        if let Some(mut reopen) = app.reopen.take() {
            reopen(app);
            app.reopen = Some(reopen);
        }
    });
}
#[unsafe(no_mangle)]
extern "C" fn vk_terminate() {
    transaction(|app| {
        if let Some(a) = app
            .menu
            .iter()
            .find(|a| a.name().ends_with("::Quit"))
            .cloned()
        {
            app.dispatch_action(&*a);
        } else {
            app.quit();
        }
    });
}
#[unsafe(no_mangle)]
extern "C" fn vk_command(index: usize) {
    transaction(|app| {
        if let Some(action) = app.menu.get(index).cloned() {
            if let Some(window) = app.active_window() {
                let _ = window.update(app, |_, w, cx| w.dispatch_action(action, cx));
            } else {
                app.dispatch_action(&*action);
            }
        }
    });
}
#[unsafe(no_mangle)]
extern "C" fn vk_request_close(id: u64) {
    post(WindowId(id), Window::close_requested);
}
#[unsafe(no_mangle)]
extern "C" fn vk_state(id: u64, width: f64, height: f64, scale: f64, active: bool, visible: bool) {
    event(id, |w, cx| {
        let extent = size(px(width as f32), px(height as f32));
        if w.extent != extent || w.scale != scale as f32 {
            w.extent = extent;
            w.scale = scale as f32;
            w.refresh();
            w.signals.bounds.snapshot().for_each(|f| f(w, cx));
        }
        w.active = active;
        w.visible = visible;
    });
}
#[unsafe(no_mangle)]
extern "C" fn vk_frame(id: u64) {
    event(id, |w, cx| {
        let clock = cx.executor.1.clone();
        clock.measure(timing::Work::Frame, || {
            if !w.begin_frame(cx) || !w.needs_frame() {
                return;
            }
            let redrawn = w.draw_pending(cx);
            if let Some(host) = &w.native {
                let layer = host.layer();
                let dimensions = w
                    .extent
                    .map(|p| DevicePixels((p.0 * w.scale).round() as i32));
                if w.renderer.is_none() {
                    match render::Renderer::new(Some((layer, WindowId(id))), Arc::clone(&cx.text)) {
                        Ok(renderer) => w.renderer = Some(renderer),
                        Err(error) => {
                            eprintln!("Cannot start renderer: {error}");
                            return;
                        }
                    }
                }
                let Some(renderer) = &mut w.renderer else {
                    return;
                };
                if let Err(error) = clock.measure(timing::Work::Present, || {
                    renderer.present(&w.frame.scene, dimensions)
                }) {
                    eprintln!("Could not present frame: {error}");
                    w.frame_complete(false);
                    return;
                }
                clock.emit(timing::Event::Presented);
                if redrawn && w.access.enabled {
                    host.publish(&mut w.access, &w.frame, w.input.focus.as_ref());
                }
                // Coalesce input until Metal is ready. A burst after idle can
                // otherwise strand an older drawable on screen.
                w.frame_submitted();
            }
        });
    });
}
#[unsafe(no_mangle)]
extern "C" fn vk_frame_complete(id: u64, success: bool) {
    event(id, |w, _| w.frame_complete(success));
}
fn string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}
#[unsafe(no_mangle)]
extern "C" fn vk_event(id: u64, raw: &NativeEvent) -> bool {
    event(id, |w, cx| {
        let position = point(px(raw.x as f32), px(raw.y as f32));
        let modifiers = Modifiers {
            platform: raw.modifiers & 1 != 0,
            alt: raw.modifiers & 2 != 0,
            control: raw.modifiers & 4 != 0,
            shift: raw.modifiers & 8 != 0,
        };
        let button = match raw.button {
            1 => MouseButton::Right,
            2 => MouseButton::Middle,
            _ => MouseButton::Left,
        };
        let click_count = raw.count as usize;
        let input = match raw.kind {
            1 => PlatformInput::MouseDown(MouseDownEvent {
                position,
                modifiers,
                button,
                click_count,
            }),
            2 => PlatformInput::MouseUp(MouseUpEvent {
                position,
                modifiers,
                button,
                click_count,
            }),
            3 => PlatformInput::MouseMove(MouseMoveEvent {
                position,
                modifiers,
                pressed_button: (raw.button != u32::MAX).then_some(button),
            }),
            4 => {
                let v = point(raw.dx as f32, raw.dy as f32);
                let delta = if raw.flags != 0 {
                    ScrollDelta::Pixels(v.map(px))
                } else {
                    ScrollDelta::Lines(v)
                };
                PlatformInput::ScrollWheel(ScrollWheelEvent {
                    position,
                    modifiers,
                    delta,
                })
            }
            5 => PlatformInput::Pinch(PinchEvent {
                position,
                delta: raw.dx as f32,
            }),
            6 => PlatformInput::MouseExit(MouseExitEvent),
            7 | 8 => {
                let text = string(raw.characters);
                let keystroke = Keystroke {
                    modifiers,
                    key: string(raw.key),
                    key_char: (!text.is_empty()).then_some(text),
                };
                if raw.kind == 7 {
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: raw.flags != 0,
                    })
                } else {
                    PlatformInput::KeyUp(KeyUpEvent { keystroke })
                }
            }
            9 => PlatformInput::FileDropExit(FileDropExitEvent),
            _ => return false,
        };
        w.dispatch_event(input, cx)
    })
    .unwrap_or(false)
}
#[unsafe(no_mangle)]
extern "C" fn vk_drop_files(id: u64, bytes: *const u8, n: usize) {
    if let Ok(paths) = serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, n) }) {
        event(id, |_, cx| {
            cx.drag = Some(Drag::external(ExternalPaths(paths)))
        });
    }
}
fn cocoa_range(start: usize, len: usize) -> Option<Range<usize>> {
    (start < isize::MAX as usize).then(|| start..start.saturating_add(len))
}
#[unsafe(no_mangle)]
extern "C" fn vk_edit(id: u64, kind: u32, raw: &mut TextEvent) -> bool {
    event(id, |w, cx| {
        let scale = w.ui_scale();
        let range = cocoa_range(raw.start, raw.length);
        let data = if raw.count == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(raw.bytes, raw.count) })
                .into_owned()
        };
        let request = match kind {
            1 => Edit::Selection,
            2 => Edit::Marked,
            3 => Edit::ClearMark,
            4 => Edit::Text(range.unwrap_or_default()),
            5 => Edit::Bounds(range.unwrap_or_default()),
            6 => Edit::Hit(point(px(raw.bounds.x as f32), px(raw.bounds.y as f32)) / scale),
            7 => Edit::Insert(range, data),
            8 => Edit::Mark(range, data, cocoa_range(raw.selection, raw.selected_length)),
            _ => return false,
        };
        match w.edit_text(request, cx) {
            Reply::Missing => return false,
            Reply::Range(range) => {
                raw.start = range.start;
                raw.length = range.len();
            }
            Reply::Index(i) => raw.start = i,
            Reply::Text(text, range) => {
                raw.start = range.start;
                raw.length = range.len();
                if let Some(send) = raw.respond {
                    send(raw.context, text.as_ptr(), text.len());
                }
            }
            Reply::Bounds(b) => raw.bounds = b.map(|p| p * scale).into(),
            Reply::Done => {}
        }
        true
    })
    .unwrap_or(false)
}
