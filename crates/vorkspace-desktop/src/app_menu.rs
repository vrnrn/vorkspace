//! Native menus dispatch through the same workspace, input, and file viewer actions.
use crate::{file_tools::file_viewer, image_lightbox, input, settings::Preferences, shell};
use vorkui::{Action, App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};

use crate::shell::workspace_target;

/// Menus can run while an embedded native view owns first responder or the
/// workspace is hidden. Select one live workspace and
/// dispatch through its retained focus and action context.
fn workspace_fallback<A: Action>(cx: &mut App) {
    cx.on_action(|action: &A, cx| {
        let Some(target) = workspace_target(cx) else {
            return;
        };
        let action = action.boxed_clone();
        cx.defer(move |cx| {
            let _ = target.update(cx, |root, window, cx| {
                let Ok(shell) = root.downcast::<shell::Shell>() else {
                    return;
                };
                let shell = shell.read(cx);
                let modal = shell.management_modal_focus(cx);
                if modal.is_some()
                    && !matches!(
                        action.name(),
                        "application::Quit"
                            | "application::Restart"
                            | "image_lightbox::ZoomIn"
                            | "image_lightbox::ZoomOut"
                            | "image_lightbox::ResetZoom"
                    )
                {
                    return;
                }
                // AppKit can deliver a menu action after deactivation. Keep
                // the retained focus target used by ordinary key dispatch.
                let focus = modal
                    .clone()
                    .or_else(|| {
                        window
                            .focused(cx)
                            .filter(|focus| window.is_action_available_in(action.as_ref(), focus))
                    })
                    .unwrap_or_else(|| shell.menu_focus());
                if !window.is_action_available_in(action.as_ref(), &focus) {
                    return;
                }
                cx.activate(true);
                window.activate_window();
                if modal.is_none() {
                    window.focus(&focus, cx);
                }
                focus.dispatch_action(action.as_ref(), window, cx);
            });
        });
    });
}

/// A Dock click brings back the main window.
pub(crate) fn reopen_workspace(cx: &mut App) {
    let Some(target) = workspace_target(cx) else {
        return;
    };
    cx.activate(true);
    let _ = target.update(cx, |_, window, _| {
        window.activate_window();
    });
}

actions!(
    application_menu,
    [About, Hide, HideOthers, ShowAll, ShowRunningWork,]
);

pub(crate) fn init(cx: &mut App) {
    crate::menu_bar::install(build, cx);
    cx.on_action(|_: &crate::CloseWindow, cx| {
        with_workspace(cx, |_, window, _| {
            vorkspace_ui::traffic_lights::hide(window)
        });
    });
    cx.on_action(|_: &ShowRunningWork, cx| with_workspace(cx, shell::Shell::show_running_work));
    macro_rules! workspace_commands {
        ($($action:ty),+ $(,)?) => { $(workspace_fallback::<$action>(cx);)+ };
    }
    workspace_commands!(
        crate::Quit,
        crate::Restart,
        shell::OpenSettings,
        shell::OpenProject,
        shell::GoToFile,
        shell::SearchFiles,
        shell::OpenCommandPalette,
        shell::NewCodex,
        shell::SplitRight,
        shell::SplitDown,
        shell::CloseTab,
        shell::CloseOtherTabs,
        shell::CloseAllTabs,
        shell::PreviousTab,
        shell::NextTab,
        shell::ToggleSidebar,
        shell::ToggleRightPanel,
        shell::FocusSearch,
        shell::SwitchModel,
        shell::VisitBack,
        shell::VisitForward,
        shell::FocusPaneLeft,
        shell::FocusPaneRight,
        shell::FocusPaneUp,
        shell::FocusPaneDown,
        shell::OpenAppearance,
        file_viewer::Find,
        file_viewer::ReloadFile,
        file_viewer::ToggleWordWrap,
        input::FoldCode,
        input::UnfoldCode,
        input::FoldAll,
        input::UnfoldAll,
        image_lightbox::ZoomIn,
        image_lightbox::ZoomOut,
        image_lightbox::ResetZoom,
    );
    cx.on_action(|_: &shell::MinimizeWindow, cx| {
        window_command(cx, |window| window.minimize_window())
    });
    cx.on_action(|_: &shell::ZoomWindow, cx| window_command(cx, |window| window.zoom_window()));
    cx.on_action(|_: &shell::ToggleFullScreen, cx| {
        window_command(cx, |window| window.toggle_fullscreen())
    });
    cx.on_action(|_: &About, _cx| {
        if let Some(main) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(main)
                .orderFrontStandardAboutPanel(None);
        }
    });
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.bind_keys([
        KeyBinding::new("cmd-shift-w", crate::CloseWindow, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", shell::MinimizeWindow, None),
        KeyBinding::new("ctrl-cmd-f", shell::ToggleFullScreen, None),
    ]);
}

fn with_workspace(
    cx: &mut App,
    action: impl FnOnce(&mut shell::Shell, &mut vorkui::Window, &mut vorkui::Context<shell::Shell>)
    + 'static,
) {
    if let Some(target) = workspace_target(cx).and_then(|window| window.downcast::<shell::Shell>())
    {
        cx.defer(move |cx| {
            let _ = target.update(cx, action);
        });
    }
}

fn window_command(cx: &mut App, command: impl FnOnce(&mut vorkui::Window) + 'static) {
    if let Some(target) = cx.active_window().or_else(|| workspace_target(cx)) {
        cx.defer(move |cx| {
            let _ = target.update(cx, |_, window, _| command(window));
        });
    }
}

pub(crate) fn build(prefs: &Preferences) -> Vec<Menu> {
    vec![
        Menu::new("vorkspace").items([
            MenuItem::action("About vorkspace", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", shell::OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Restart vorkspace", crate::Restart),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide vorkspace", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit vorkspace", crate::Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open Project…", shell::OpenProject),
            MenuItem::action("Go to File…", shell::GoToFile),
            MenuItem::action("Find in Files…", shell::SearchFiles),
            MenuItem::action("Command Palette…", shell::OpenCommandPalette),
            MenuItem::separator(),
            MenuItem::action("Reload File", file_viewer::ReloadFile),
            MenuItem::separator(),
            MenuItem::action("New Session", shell::NewCodex),
            MenuItem::action("Split Right", shell::SplitRight),
            MenuItem::action("Split Down", shell::SplitDown),
            MenuItem::separator(),
            MenuItem::action("Close Tab", shell::CloseTab),
            MenuItem::action("Close Other Tabs", shell::CloseOtherTabs),
            MenuItem::action("Close All Tabs", shell::CloseAllTabs),
            MenuItem::separator(),
            MenuItem::action("Previous Tab", shell::PreviousTab),
            MenuItem::action("Next Tab", shell::NextTab),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find", file_viewer::Find),
            MenuItem::action("Word Wrap", file_viewer::ToggleWordWrap)
                .checked(prefs.file_word_wrap),
            MenuItem::separator(),
            MenuItem::action("Fold", input::FoldCode),
            MenuItem::action("Unfold", input::UnfoldCode),
            MenuItem::action("Fold All", input::FoldAll),
            MenuItem::action("Unfold All", input::UnfoldAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Project Rail", shell::ToggleSidebar),
            MenuItem::action("Toggle Workspace Sidebar", shell::ToggleRightPanel),
            MenuItem::separator(),
            MenuItem::action("Search", shell::FocusSearch),
            MenuItem::action("Switch Model…", shell::SwitchModel),
            MenuItem::action("Running Work…", ShowRunningWork),
            MenuItem::separator(),
            MenuItem::action("Back", shell::VisitBack),
            MenuItem::action("Forward", shell::VisitForward),
            MenuItem::action("Focus Left", shell::FocusPaneLeft),
            MenuItem::action("Focus Right", shell::FocusPaneRight),
            MenuItem::action("Focus Up", shell::FocusPaneUp),
            MenuItem::action("Focus Down", shell::FocusPaneDown),
            MenuItem::separator(),
            MenuItem::action("Zoom In", image_lightbox::ZoomIn),
            MenuItem::action("Zoom Out", image_lightbox::ZoomOut),
            MenuItem::action("Reset Zoom", image_lightbox::ResetZoom),
            MenuItem::action("Appearance…", shell::OpenAppearance),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Close Window", crate::CloseWindow),
            MenuItem::separator(),
            MenuItem::action("Minimize", shell::MinimizeWindow),
            MenuItem::action("Zoom", shell::ZoomWindow),
            MenuItem::action("Toggle Full Screen", shell::ToggleFullScreen),
        ]),
    ]
}
