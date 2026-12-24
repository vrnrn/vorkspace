//! Rebuild overrides from the original native keymap, preserving each action's
//! focus predicate. Resetting restores defaults without accumulating bindings.
use super::Preferences;
use std::collections::{HashMap, HashSet};
use vorkui::{App, Global, KeyBinding};
struct Defaults {
    bindings: Vec<KeyBinding>,
    applied: HashMap<String, Option<String>>,
}
impl Global for Defaults {}

pub(super) const TAB_SLOTS: &str = "Tab: Activate 1–8";

pub(super) fn tab_shortcut(recorded: &str, digit: &str) -> String {
    let prefix = recorded.rsplit_once('-').map_or("", |(mods, _)| mods);
    format!("{prefix}-{digit}")
}

/// An explicit shortcut wins over an overlapping range in saved settings.
pub(super) fn assigned<'a>(prefs: &'a Preferences, command: &str) -> Option<&'a Option<String>> {
    let saved = prefs.keybindings.get(command)?;
    if command == TAB_SLOTS
        && let Some(stroke) = saved
    {
        let (prefix, _) = stroke.rsplit_once('-')?;
        if prefs.keybindings.iter().any(|(action, key)| {
            action != command
                && key
                    .as_deref()
                    .and_then(|s| s.rsplit_once('-'))
                    .is_some_and(|(mods, key)| {
                        mods == prefix && matches!(key.as_bytes(), [b'1'..=b'8'])
                    })
        }) {
            return None;
        }
    }
    Some(saved)
}

pub(crate) fn apply(prefs: &Preferences, cx: &mut App) {
    if !cx.has_global::<Defaults>() {
        let bindings = cx.key_bindings().borrow().bindings().cloned().collect();
        cx.set_global(Defaults {
            bindings,
            applied: HashMap::new(),
        });
    }
    if cx.global::<Defaults>().applied == prefs.keybindings {
        return;
    }
    let baseline = &cx.global::<Defaults>().bindings;
    let mut bindings = Vec::with_capacity(baseline.len());
    let mut rebound = HashSet::new();
    for binding in baseline {
        let Some(command) = default_command(binding) else {
            bindings.push(binding.clone());
            continue;
        };
        let Some(override_) = assigned(prefs, command) else {
            bindings.push(binding.clone());
            continue;
        };
        let Some(shortcut) = override_ else { continue };
        let custom = if command == TAB_SLOTS {
            binding.rebind(&tab_shortcut(shortcut, &binding.keystrokes()[0].key))
        } else if rebound.insert((command, binding.context())) {
            binding.rebind(shortcut)
        } else {
            continue;
        };
        if let Ok(custom) = custom {
            bindings.push(custom);
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.global_mut::<Defaults>().applied = prefs.keybindings.clone();
}
pub(super) fn default_command(binding: &KeyBinding) -> Option<&'static str> {
    let keys = binding.keystrokes().first()?.unparse();
    Some(match binding.action().name() {
        "workspace::GoToFile" => "App: Go to File",
        "workspace::OpenCommandPalette" => "App: Command Palette",
        "workspace::OpenSettings" => "App: Settings",
        "workspace::FocusSearch" => "App: Search",
        "workspace::SearchFiles" => "App: Find in Files",
        "workspace::ActivateTab" if keys == "cmd-9" => "Tab: Activate Last",
        "workspace::ActivateTab" => TAB_SLOTS,
        "workspace::OpenProject" => "App: Open Project",
        "application::CloseWindow" => "App: Close Window",
        "workspace::NewClaude" => "App: New Claude Session",
        "workspace::ToggleSidebar" => "App: Toggle Sidebar",
        "workspace::ToggleRightPanel" => "App: Toggle Session Sidebar",
        "workspace::SwitchModel" => "App: Switch Model",
        "workspace::NewCodex" if keys.ends_with("-t") => "Tab: New",
        "workspace::CloseOtherTabs" => "Tab: Close Others",
        "workspace::CloseAllTabs" => "Tab: Close All",
        "workspace::NextTab" if keys == "ctrl-tab" => "Tab: Cycle Next",
        "workspace::PreviousTab" if keys == "ctrl-shift-tab" => "Tab: Cycle Previous",
        "workspace::NextTab" => "Tab: Next",
        "workspace::PreviousTab" => "Tab: Previous",
        "workspace::VisitBack" => "Tab: Back",
        "workspace::VisitForward" => "Tab: Forward",
        "workspace::CloseTab" => "Pane: Close",
        "workspace::PreviousSession" => "Session: Previous",
        "workspace::NextSession" => "Session: Next",
        "workspace::PreviousSessionInTab" => "Session: Previous in Current Tab",
        "workspace::NextSessionInTab" => "Session: Next in Current Tab",
        "workspace::PreviousProject" => "Project: Previous",
        "workspace::NextProject" => "Project: Next",
        "workspace::SplitRight" => "Pane: Split Right",
        "workspace::SplitDown" => "Pane: Split Down",
        "workspace::FocusPaneLeft" => "Pane: Focus Left",
        "workspace::FocusPaneRight" => "Pane: Focus Right",
        "workspace::FocusPaneUp" => "Pane: Focus Up",
        "workspace::FocusPaneDown" => "Pane: Focus Down",
        "file_viewer::Find" => "File Viewer: Find",
        "image_lightbox::ZoomIn" => "View: Zoom In",
        "image_lightbox::ZoomOut" => "View: Zoom Out",
        "image_lightbox::ResetZoom" => "View: Reset Zoom",
        _ => return None,
    })
}
