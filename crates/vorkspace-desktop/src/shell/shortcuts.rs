//! Workspace fallback for orphaned VorkUI focus and embedded AppKit previews.
//! Normal focused inputs keep the keymap's context ordering. Resolve from the
//! live keymap, including user overrides, rather than maintaining another list
//! of physical shortcuts.
use super::*;
use std::time::Instant;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use vorkui::{Action, KeyContext, Keystroke, WeakEntity};

mod macos;

#[derive(Default)]
struct Forwarding {
    native: Cell<bool>,
    handled: Cell<bool>,
    chord_deadline: Cell<Option<Instant>>,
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
                | "image_lightbox::ZoomIn"
                | "image_lightbox::ZoomOut"
                | "image_lightbox::ResetZoom"
        )
}

fn candidates(
    keys: &[Keystroke],
    dismiss_search: bool,
    cx: &App,
) -> (Option<Box<dyn Action>>, bool) {
    let context = KeyContext::parse("Workspace").expect("static workspace key context");
    let (actions, pending) =
        cx.key_bindings()
            .borrow()
            .actions_for_input(keys, &[context], |action| {
                workspace_action(action)
                    || (dismiss_search && action.name() == "workspace::DismissMenu")
            });
    (actions.into_iter().next(), pending)
}

pub(super) fn install(owner: WeakEntity<Shell>, window: &Window, cx: &mut App) -> Shortcuts {
    let window_id = window.window_handle().window_id();
    let forwarding = Rc::new(Forwarding::default());
    let native = macos::NativeKeys::new(window, forwarding.clone());
    let pending = RefCell::new(Vec::<Keystroke>::new());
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
        if owner.read(cx).management_modal_focus(cx).is_some() {
            pending.borrow_mut().clear();
            forwarding.chord_deadline.set(None);
            return;
        }
        let root = owner.read(cx).focus.clone();
        let now = Instant::now();
        if forwarding
            .chord_deadline
            .get()
            .is_some_and(|until| now >= until)
        {
            pending.borrow_mut().clear();
            forwarding.chord_deadline.set(None);
        }
        let workspace_focused = root.contains_focused(window, cx);
        if !native && workspace_focused && pending.borrow().is_empty() {
            return;
        }
        // Search can hide the previous composer before its focus is retired.
        // Recover Escape for Search without forwarding it to Stop or AppKit.
        let dismiss_search = !native && !workspace_focused && owner.read(cx).pages.search.is_some();
        let mut sequence = pending.borrow_mut();
        sequence.push(event.keystroke.clone());
        let (mut action, mut more) = candidates(&sequence, dismiss_search, cx);
        if action.is_none() && !more && sequence.len() > 1 {
            sequence.clear();
            sequence.push(event.keystroke.clone());
            (action, more) = candidates(&sequence, dismiss_search, cx);
        }
        let partial = action.is_none() && more;
        if !partial {
            sequence.clear();
        }
        drop(sequence);
        forwarding
            .chord_deadline
            .set(partial.then(|| now + Duration::from_secs(1)));
        if let Some(action) = action {
            if !native && !workspace_focused {
                // Repair lost VorkUI focus without disturbing an embedded native
                // view's selection or its first-responder ownership.
                owner.update(cx, |shell, cx| shell.focus_workspace(window, cx));
            }
            root.dispatch_action(action.as_ref(), window, cx);
        } else if !partial {
            return;
        }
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
    fn lost_focus_shortcuts_follow_live_remaps_and_disabled_bindings() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| {
            crate::input::bind(cx);
            super::super::bind_keys(cx);
            vorkspace_ui::clock::use_test_clock(cx);
        });
        let (window, _, _) = super::super::tests::window(cx);
        cx.refresh().unwrap();
        let orphan = window
            .update(cx, |_, window, cx| {
                let orphan = cx.focus_handle();
                window.focus(&orphan, cx);
                orphan
            })
            .unwrap();
        let modifier = "cmd";
        cx.simulate_keystrokes(window.into(), &format!("{modifier}-b"));
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert!(!shell.workspace.project_rail_open)
            })
            .unwrap();
        for (binding, stroke, expected) in [
            (None, format!("{modifier}-b"), false),
            (
                Some(format!("{modifier}-alt-b")),
                format!("{modifier}-b"),
                false,
            ),
            (
                Some(format!("{modifier}-alt-b")),
                format!("{modifier}-alt-b"),
                true,
            ),
            (
                Some(format!("{modifier}-alt-y {modifier}-alt-b")),
                format!("{modifier}-alt-y {modifier}-alt-b"),
                false,
            ),
        ] {
            window
                .update(cx, |shell, window, cx| {
                    shell
                        .workspace
                        .preferences
                        .keybindings
                        .insert("App: Toggle Sidebar".into(), binding);
                    crate::settings::apply_keybindings(&shell.workspace.preferences, cx);
                    window.focus(&orphan, cx);
                })
                .unwrap();
            cx.simulate_keystrokes(window.into(), &stroke);
            cx.run_until_parked();
            window
                .update(cx, |shell, _, _| {
                    assert_eq!(shell.workspace.project_rail_open, expected)
                })
                .unwrap();
        }
    }
}
