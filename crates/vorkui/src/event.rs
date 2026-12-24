//! Window events are routed by painted bounds, frontmost first.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorStyle {
    #[default]
    Arrow,
    PointingHand,
    IBeam,
    Crosshair,
    OpenHand,
    ClosedHand,
    ResizeLeftRight,
    ResizeUpDown,
}

use crate::*;
use anyhow::{Result, bail};
use std::{any::Any, fmt::Debug, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchPhase {
    Capture,
    Bubble,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowControlArea {
    Drag,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub platform: bool,
}
impl Modifiers {
    #[cfg(feature = "test-support")]
    pub fn command() -> Self {
        Self {
            platform: true,
            ..Self::default()
        }
    }
    pub fn none(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keystroke {
    pub modifiers: Modifiers,
    pub key: String,
    pub key_char: Option<String>,
}
impl Keystroke {
    pub fn parse(spec: &str) -> Result<Self> {
        let mut m = Modifiers::default();
        let mut key = spec;
        while let Some((part, rest)) = key.split_once('-') {
            match part {
                "cmd" | "platform" | "command" => m.platform = true,
                "ctrl" | "control" => m.control = true,
                "alt" | "option" => m.alt = true,
                "shift" => m.shift = true,
                _ => break,
            }
            key = rest;
        }
        if key.is_empty() {
            bail!("A shortcut needs a key");
        }
        let key = key.to_owned();
        let key_char = if key == "space" {
            Some(" ".into())
        } else if key.chars().count() == 1 {
            Some(if m.shift {
                key.to_uppercase()
            } else {
                key.clone()
            })
        } else {
            None
        };
        Ok(Self {
            key,
            modifiers: m,
            key_char,
        })
    }
    pub fn unparse(&self) -> String {
        let mut out = String::new();
        let m = self.modifiers;
        for (on, prefix) in [
            (m.control, "ctrl-"),
            (m.alt, "alt-"),
            (m.platform, "cmd-"),
            (m.shift, "shift-"),
        ] {
            if on {
                out.push_str(prefix)
            }
        }
        out.push_str(&self.key);
        out
    }
}
#[derive(Clone, Debug, Default)]
pub struct KeyDownEvent {
    pub keystroke: Keystroke,
    pub is_held: bool,
}
#[derive(Clone, Debug, Default)]
pub struct KeyUpEvent {
    pub keystroke: Keystroke,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseDownEvent {
    pub button: MouseButton,
    pub position: Point<Pixels>,
    pub modifiers: Modifiers,
    pub click_count: usize,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseUpEvent {
    pub button: MouseButton,
    pub position: Point<Pixels>,
    pub modifiers: Modifiers,
    pub click_count: usize,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseMoveEvent {
    pub position: Point<Pixels>,
    pub pressed_button: Option<MouseButton>,
    pub modifiers: Modifiers,
}
impl MouseMoveEvent {
    pub fn dragging(&self) -> bool {
        self.pressed_button == Some(MouseButton::Left)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct PointerClick {
    pub down: MouseDownEvent,
    pub up: MouseUpEvent,
}
#[derive(Clone, Copy, Debug)]
pub enum ClickEvent {
    Mouse(PointerClick),
    Keyboard(Point<Pixels>, Modifiers),
}
impl ClickEvent {
    pub fn position(&self) -> Point<Pixels> {
        match self {
            Self::Mouse(p) => p.up.position,
            Self::Keyboard(p, _) => *p,
        }
    }
    pub fn click_count(&self) -> usize {
        match self {
            Self::Mouse(p) => p.up.click_count,
            Self::Keyboard(..) => 1,
        }
    }
    pub fn modifiers(&self) -> Modifiers {
        match self {
            Self::Mouse(p) => p.up.modifiers,
            Self::Keyboard(_, m) => *m,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum ScrollDelta {
    Pixels(Point<Pixels>),
    Lines(Point<f32>),
}
impl ScrollDelta {
    pub fn pixel_delta(&self, line: Pixels) -> Point<Pixels> {
        match self {
            Self::Pixels(p) => *p,
            Self::Lines(l) => l.map(|n| line * n),
        }
    }
}
impl Default for ScrollDelta {
    fn default() -> Self {
        Self::Pixels(Default::default())
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub struct ScrollWheelEvent {
    pub position: Point<Pixels>,
    pub modifiers: Modifiers,
    pub delta: ScrollDelta,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct PinchEvent {
    pub position: Point<Pixels>,
    pub delta: f32,
}
#[derive(Clone, Debug)]
pub struct ExternalPaths(pub Vec<PathBuf>);
impl ExternalPaths {
    pub fn paths(&self) -> &[PathBuf] {
        &self.0
    }
}
#[derive(Clone, Debug)]
pub struct DragMoveEvent {
    pub event: MouseMoveEvent,
    pub bounds: Bounds<Pixels>,
}
#[derive(Clone, Copy, Debug)]
pub struct MouseExitEvent;
#[derive(Clone, Copy, Debug)]
pub struct FileDropExitEvent;

pub trait InputEvent {
    fn to_platform_input(self) -> PlatformInput;
}
macro_rules! input_events {
    ($($case:ident($event:ty)),* $(,)?) => {
        #[derive(Clone, Debug)]
        pub enum PlatformInput {
            $($case($event)),*
        }
        $(
            impl InputEvent for $event {
                fn to_platform_input(self) -> PlatformInput {
                    PlatformInput::$case(self)
                }
            }
        )*
        impl PlatformInput {
            pub(crate) fn any(&self) -> &dyn Any {
                match self {
                    $(Self::$case(event) => event),*
                }
            }
        }
    };
}

input_events! {
    KeyDown(KeyDownEvent),
    KeyUp(KeyUpEvent),
    MouseDown(MouseDownEvent),
    MouseUp(MouseUpEvent),
    MouseMove(MouseMoveEvent),
    ScrollWheel(ScrollWheelEvent),
    Pinch(PinchEvent),
    MouseExit(MouseExitEvent),
    FileDropExit(FileDropExitEvent),
}

pub trait Action: Any + Debug {
    fn name(&self) -> &'static str;
    fn boxed_clone(&self) -> Box<dyn Action>;
}
impl dyn Action {
    pub fn downcast_ref<A: Action>(&self) -> Option<&A> {
        (self as &dyn Any).downcast_ref()
    }
}
impl Clone for Box<dyn Action> {
    fn clone(&self) -> Self {
        self.boxed_clone()
    }
}
#[macro_export]
macro_rules! action_type {
    ($namespace:ident,$item:ident) => {
        impl $crate::Action for $item {
            fn name(&self) -> &'static str {
                concat!(stringify!($namespace), "::", stringify!($item))
            }
            fn boxed_clone(&self) -> Box<dyn $crate::Action> {
                Box::new(self.clone())
            }
        }
    };
}
#[macro_export]
macro_rules! actions {
    ($namespace:ident, [$($(#[$attr:meta])* $item:ident),* $(,)?] $(,)?) => {
        $(
            $(#[$attr])*
            #[derive(Clone, Debug, Default, PartialEq, Eq, Copy)]
            pub struct $item;
            $crate::action_type!($namespace, $item);
        )*
    };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyContext(pub SharedString);
impl KeyContext {
    pub fn parse(name: &str) -> Result<Self> {
        if name.trim().is_empty() {
            bail!("empty key context")
        }
        Ok(Self(name.into()))
    }
}
#[derive(Clone, Debug)]
pub struct KeyBinding {
    keys: Vec<Keystroke>,
    action: Box<dyn Action>,
    context: Option<KeyContext>,
}
impl KeyBinding {
    pub fn new(keys: &str, action: impl Action, scope: Option<&str>) -> Self {
        let context = scope.map(|s| KeyContext::parse(s).expect("invalid keyboard context"));
        Self::parse(keys, Box::new(action), context).expect("invalid keyboard shortcut")
    }
    fn parse(spec: &str, action: Box<dyn Action>, context: Option<KeyContext>) -> Result<Self> {
        let keys = spec
            .split_whitespace()
            .map(Keystroke::parse)
            .collect::<Result<Vec<_>>>()?;
        if keys.is_empty() {
            bail!("empty keyboard shortcut")
        }
        Ok(Self {
            keys,
            action,
            context,
        })
    }
    pub fn rebind(&self, spec: &str) -> Result<Self> {
        Self::parse(spec, self.action.clone(), self.context.clone())
    }
    pub fn keystrokes(&self) -> &[Keystroke] {
        &self.keys
    }
    pub fn context(&self) -> Option<&str> {
        self.context.as_ref().map(|context| context.0.as_ref())
    }
    pub fn action(&self) -> &dyn Action {
        &*self.action
    }
    fn match_keystrokes(&self, seq: &[Keystroke]) -> Option<bool> {
        (seq.len() <= self.keys.len()
            && self
                .keys
                .iter()
                .zip(seq)
                .all(|(a, b)| a.key == b.key && a.modifiers == b.modifiers))
        .then_some(seq.len() < self.keys.len())
    }
    fn specificity(&self, contexts: &[KeyContext]) -> Option<usize> {
        let Some(condition) = &self.context else {
            return Some(0);
        };
        condition
            .0
            .split("||")
            .filter_map(|clause| {
                let mut depth = 0;
                for atom in clause.split("&&").map(str::trim) {
                    let name = atom.strip_prefix('!').unwrap_or(atom).trim();
                    let found = contexts.iter().rposition(|c| c.0 == name);
                    if atom.starts_with('!') {
                        if found.is_some() {
                            return None;
                        }
                    } else {
                        depth = depth.max(found? + 1);
                    }
                }
                Some(depth)
            })
            .max()
    }
}
#[derive(Default)]
pub struct Keymap(pub(crate) Vec<KeyBinding>);
impl Keymap {
    pub fn bindings(&self) -> impl DoubleEndedIterator<Item = &KeyBinding> {
        self.0.iter()
    }
    /// Prefer the deepest context, then the latest registration at that depth.
    pub fn actions_for_input(
        &self,
        keys: &[Keystroke],
        contexts: &[KeyContext],
        allowed: impl Fn(&dyn Action) -> bool,
    ) -> (Vec<Box<dyn Action>>, bool) {
        let mut complete = Vec::new();
        let mut pending = false;
        for binding in self.0.iter().rev() {
            let Some(partial) = binding.match_keystrokes(keys) else {
                continue;
            };
            let Some(depth) = binding.specificity(contexts) else {
                continue;
            };
            if !allowed(binding.action()) {
                continue;
            }
            if partial {
                pending = true;
            } else {
                complete.push((std::cmp::Reverse(depth), binding.action()));
            }
        }
        complete.sort_by_key(|(order, _)| *order);
        (
            complete
                .into_iter()
                .map(|(_, action)| action.boxed_clone())
                .collect(),
            pending,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}
#[derive(Clone, Copy, Debug)]
pub enum SystemMenuType {
    Services,
}
#[derive(Clone, Debug)]
pub enum MenuItem {
    Action {
        name: SharedString,
        action: Box<dyn Action>,
        os_action: Option<OsAction>,
        checked: bool,
    },
    Separator,
    System(SharedString, SystemMenuType),
    Submenu(Menu),
}
impl MenuItem {
    pub fn checked(mut self, value: bool) -> Self {
        if let Self::Action { checked, .. } = &mut self {
            *checked = value;
        }
        self
    }
    pub fn action(name: impl Into<SharedString>, action: impl Action) -> Self {
        Self::Action {
            name: name.into(),
            action: Box::new(action),
            os_action: None,
            checked: false,
        }
    }
    pub fn os_action(name: impl Into<SharedString>, action: impl Action, os: OsAction) -> Self {
        Self::Action {
            name: name.into(),
            action: Box::new(action),
            os_action: Some(os),
            checked: false,
        }
    }
    pub fn separator() -> Self {
        Self::Separator
    }
    pub fn os_submenu(name: impl Into<SharedString>, kind: SystemMenuType) -> Self {
        Self::System(name.into(), kind)
    }
}
impl From<Menu> for MenuItem {
    fn from(m: Menu) -> Self {
        Self::Submenu(m)
    }
}
#[derive(Clone, Debug)]
pub struct Menu {
    pub name: SharedString,
    pub items: Vec<MenuItem>,
}
impl Menu {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            items: vec![],
        }
    }
    pub fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.items.extend(items);
        self
    }
}
