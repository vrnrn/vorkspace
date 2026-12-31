//! Workspace fallback for orphaned VorkUI focus and embedded AppKit previews.
//! Focused VorkUI inputs use the ordinary keymap and context ordering.
use super::*;
use std::{cell::Cell, rc::Rc};
use vorkui::{Action, KeyContext, WeakEntity};

mod macos;

pub(crate) fn bind_keys(cx: &mut App) {
    session_groups::bind(cx);
    // More specific contexts in focused inputs, pickers and menus take priority.
    let context = Some("Workspace");
    cx.bind_keys([
        KeyBinding::new("cmd-=", crate::image_lightbox::ZoomIn, context),
        KeyBinding::new("cmd-+", crate::image_lightbox::ZoomIn, context),
        KeyBinding::new("cmd--", crate::image_lightbox::ZoomOut, context),
        KeyBinding::new("cmd-0", crate::image_lightbox::ResetZoom, context),
        KeyBinding::new("cmd-m", MinimizeWindow, context),
        KeyBinding::new("cmd-n", NewCodex, context),
        KeyBinding::new("cmd-t", NewCodex, context),
        KeyBinding::new("cmd-alt-n", NewClaude, context),
        KeyBinding::new("cmd-o", OpenProject, context),
        KeyBinding::new("cmd-p", GoToFile, context),
        KeyBinding::new("cmd-shift-p", OpenCommandPalette, context),
        KeyBinding::new("cmd-,", OpenSettings, context),
        KeyBinding::new("cmd-w", CloseTab, context),
        KeyBinding::new("cmd-alt-w", CloseAllTabs, context),
        KeyBinding::new("cmd-[", VisitBack, context),
        KeyBinding::new("cmd-]", VisitForward, context),
        KeyBinding::new("escape", vorkspace_ui::actions::DismissMenu, context),
        KeyBinding::new("cmd-b", ToggleSidebar, context),
        KeyBinding::new("cmd-shift-h", ShowHome, context),
        KeyBinding::new("cmd-j", ShowNextWaiting, context),
        KeyBinding::new("cmd-k", FocusSearch, context),
        KeyBinding::new("cmd-shift-f", SearchFiles, context),
        KeyBinding::new("cmd-alt-t", CloseOtherTabs, context),
        KeyBinding::new("cmd-shift-]", NextTab, context),
        KeyBinding::new("cmd-}", NextTab, context),
        KeyBinding::new("cmd-shift-[", PreviousTab, context),
        KeyBinding::new("cmd-{", PreviousTab, context),
        KeyBinding::new("cmd-1", ActivateTab(0), context),
        KeyBinding::new("cmd-2", ActivateTab(1), context),
        KeyBinding::new("cmd-3", ActivateTab(2), context),
        KeyBinding::new("cmd-4", ActivateTab(3), context),
        KeyBinding::new("cmd-5", ActivateTab(4), context),
        KeyBinding::new("cmd-6", ActivateTab(5), context),
        KeyBinding::new("cmd-7", ActivateTab(6), context),
        KeyBinding::new("cmd-8", ActivateTab(7), context),
        KeyBinding::new("cmd-9", ActivateTab(-1), context),
        KeyBinding::new("cmd-shift-up", PreviousSession, context),
        KeyBinding::new("cmd-shift-down", NextSession, context),
        KeyBinding::new("cmd-up", PreviousSessionInTab, context),
        KeyBinding::new("cmd-down", NextSessionInTab, context),
        KeyBinding::new("cmd-shift-left", PreviousProject, context),
        KeyBinding::new("cmd-shift-right", NextProject, context),
        KeyBinding::new("cmd-.", SwitchModel, context),
        KeyBinding::new("cmd-shift-b", ToggleRightPanel, context),
        KeyBinding::new("cmd-alt-b", ToggleTaskPanel, context),
        KeyBinding::new("cmd-d", SplitRight, context),
        KeyBinding::new("cmd-shift-d", SplitDown, context),
        KeyBinding::new("cmd-alt-left", FocusPaneLeft, context),
        KeyBinding::new("cmd-alt-right", FocusPaneRight, context),
        KeyBinding::new("cmd-alt-up", FocusPaneUp, context),
        KeyBinding::new("cmd-alt-down", FocusPaneDown, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
        KeyBinding::new("tab", FocusNext, context),
        KeyBinding::new("shift-tab", FocusPrevious, context),
    ]);
}

#[derive(Default)]
struct Forwarding {
    native: Cell<bool>,
    handled: Cell<bool>,
}
pub(super) struct Shortcuts {
    _keys: Subscription,
    _native: Option<macos::NativeKeys>,
}

fn workspace_action(action: &dyn Action) -> bool {
    let name = action.name();
    (name.starts_with("workspace::")
        && !matches!(
            name,
            "workspace::FocusNext" | "workspace::FocusPrevious" | "workspace::DismissMenu"
        ))
        || matches!(
            name,
            "application::Quit"
                | "application::CloseWindow"
                | "file_viewer::Find"
                | "file_viewer::FindNext"
                | "file_viewer::FindPrevious"
                | "image_lightbox::ZoomIn"
                | "image_lightbox::ZoomOut"
                | "image_lightbox::ResetZoom"
        )
}

pub(super) fn install(owner: WeakEntity<Shell>, window: &Window, cx: &mut App) -> Shortcuts {
    let window_id = window.window_handle().window_id();
    let forwarding = Rc::new(Forwarding::default());
    let native = macos::NativeKeys::new(window, forwarding.clone());
    let context = KeyContext::parse("Workspace").expect("static workspace key context");
    let keys = cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle().window_id() != window_id {
            return;
        }
        let native = forwarding.native.get();
        if native {
            // The monitor passes unmatched events back to the native first responder.
            // Never deliver a duplicate to a previously focused VorkUI input.
            cx.stop_propagation();
        }
        let Some(owner) = owner.upgrade() else {
            return;
        };
        let root = owner.read(cx).focus.clone();
        let workspace_focused = root.contains_focused(window, cx);
        if !native && workspace_focused {
            return;
        }
        // Search can hide the previous composer before its focus is retired.
        // Recover Escape for Search without forwarding it to Stop or AppKit.
        let dismiss_search = !native && !workspace_focused && owner.read(cx).pages.search.is_some();
        let action = cx
            .key_bindings()
            .actions_for_input(&event.keystroke, std::slice::from_ref(&context), |action| {
                workspace_action(action)
                    || (dismiss_search && action.name() == "workspace::DismissMenu")
            })
            .into_iter()
            .next();
        let Some(action) = action else { return };
        if !native {
            // Embedded AppKit views must retain their own first responder.
            owner.update(cx, |shell, cx| shell.focus_workspace(window, cx));
        }
        root.dispatch_action(action.as_ref(), window, cx);
        forwarding.handled.set(true);
        cx.stop_propagation();
    });
    Shortcuts {
        _keys: keys,
        _native: native,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn sidebar_shortcut_recovers_an_orphaned_focus() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| {
            crate::input::bind(cx);
            super::super::bind_keys(cx);
            vorkspace_ui::clock::use_test_clock(cx);
        });
        let (window, _, _) = super::super::tests::window(cx);
        cx.refresh().unwrap();
        let _orphan = window
            .update(cx, |_, window, cx| {
                let orphan = cx.focus_handle();
                window.focus(&orphan, cx);
                orphan
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "cmd-b");
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert!(!shell.workspace.project_rail_open)
            })
            .unwrap();
    }
}
