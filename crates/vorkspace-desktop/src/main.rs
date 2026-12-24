mod accounts;
mod activity;
mod app_menu;
mod assets;
mod avatar;
mod bot_header;
mod bots;
mod card_saves;
mod color_picker;
mod composer;
mod controls;
mod conversation;
mod dev_reload;
mod diagrams;
mod file_link;
mod file_tools;
mod fixtures;
#[cfg(test)]
mod framework_tests;
mod image_lightbox;
mod image_source;
mod input;
mod launch;
mod markdown;
mod menu_bar;
#[cfg(test)]
mod metal_tests;
mod native_view;
mod notifications;
mod panel_kit;
mod pickers;
mod popover;
mod preference_writes;
mod project_background;
mod project_mark;
mod resource_pressure;
mod response_actions;
mod search;
mod session_install;
mod settings;
mod shell;
mod sound;
mod syntax;
mod transcript;
mod visuals;
mod workspace;

use vorkui::{
    App, Bounds, KeyBinding, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};
actions!(application, [Quit, Restart, CloseWindow]);

#[derive(Clone, Copy)]
enum Exit {
    Quit,
    Restart,
}
impl vorkui::Global for Exit {}

fn quit(cx: &mut App) {
    request_exit(Exit::Quit, cx);
}

fn restart(cx: &mut App) {
    request_exit(Exit::Restart, cx);
}

fn request_exit(exit: Exit, cx: &mut App) {
    if cx.has_global::<Exit>() {
        return;
    }
    cx.set_global(exit);
    conversation::turn_driver::set_accepting(false, cx);
    cx.spawn(async move |cx| {
        cx.background_executor()
            .spawn(async move {
                vorkspace_core::process::shutdown_all();
            })
            .await;
        finish_exit(exit, cx).await;
    })
    .detach();
}

async fn finish_exit(exit: Exit, cx: &mut vorkui::AsyncApp) {
    loop {
        let waiting = cx.update(|cx| {
            let mut barriers = shell::bot_write_barriers(cx);
            barriers.extend(conversation::turn_driver::pending_stops(cx));
            if barriers.is_empty() {
                if matches!(exit, Exit::Restart)
                    && let Err(error) = vorkspace_macos::restart::relaunch_self()
                {
                    eprintln!("Could not schedule restart: {error}");
                    cx.remove_global::<Exit>();
                    conversation::turn_driver::set_accepting(true, cx);
                } else {
                    cx.quit();
                }
            }
            barriers
        });
        if waiting.is_empty() {
            return;
        }
        for barrier in waiting {
            let _ = barrier.recv().await;
        }
    }
}

/// Use the final frame before the launch window is shown. AppKit's zoom path
/// animates after creation, which exposes a small window before maximization.
fn launch_bounds(cx: &App) -> WindowBounds {
    let restore = Bounds::centered(None, size(px(1180.), px(800.)), cx);
    WindowBounds::Windowed(
        cx.primary_display()
            .map(|display| display.visible_bounds())
            .unwrap_or(restore),
    )
}

fn open_main_window(
    core: vorkui::Entity<shell::AppCore>,
    sessions: Vec<vorkspace_core::store::Session>,
    metadata: vorkspace_core::store::SessionSidebarMetadata,
    state: workspace::Workspace,
    cx: &mut App,
) -> vorkui::Result<vorkui::WindowHandle<shell::Shell>> {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(launch_bounds(cx)),
            show: false,
            window_min_size: Some(size(px(820.), px(520.))),
            window_background: WindowBackgroundAppearance::Blurred,
            // VorkUI owns the custom titlebar drag region.
            app_owns_titlebar_drag: true,
            titlebar: Some(TitlebarOptions {
                title: Some("vorkspace".into()),
                appears_transparent: true,
                traffic_light_y: Some(px((vorkspace_ui::theme::TITLE_BAR_HEIGHT
                    - vorkspace_ui::theme::TRAFFIC_LIGHT_SIZE)
                    / 2.)),
            }),
        },
        |window, cx| {
            let shell = cx.new_entity(|cx| {
                shell::Shell::new_with_metadata(core, &sessions, state, &metadata, cx)
            });
            shell.update(cx, |shell, cx| {
                shell.initialize_scale(window, cx);
                shell.focus_active(window, cx);
                // AppKit rebuilds the buttons on some titlebar changes.
                cx.observe_window_activation(window, |_, window, _| {
                    vorkspace_ui::traffic_lights::pin(window)
                })
                .detach();
            });
            vorkspace_ui::traffic_lights::pin(window);
            window.activate_window();
            shell
        },
    )
}

fn main() {
    let Some(launch::Startup {
        db,
        sessions,
        metadata,
        core,
        workspace,
        diagnostics_path,
        runner,
        active,
    }) = launch::prepare()
    else {
        return;
    };
    let application = vorkui::Application::new().with_assets(assets::Assets);
    application.on_reopen(app_menu::reopen_workspace);
    application.run(move |cx: &mut App| {
        vorkspace_macos::window_appearance::install_dark_appearance();
        if let Some(path) = diagnostics_path {
            vorkspace_macos::hang_diagnostics::start(cx, path);
        }
        cx.set_reduce_motion(vorkspace_macos::accessibility::reduce_motion());
        dev_reload::install(cx);
        vorkspace_ui::fluid::init(cx);
        vorkspace_macos::updater::start(cx);
        app_menu::init(cx);
        input::bind(cx);
        image_lightbox::bind(cx);
        composer::composer_completion::bind(cx);
        file_tools::file_viewer::bind(cx);
        popover::bind(cx);
        file_tools::explorer::bind(cx);
        let modifier = "cmd";
        cx.bind_keys([
            KeyBinding::new(&format!("{modifier}-q"), Quit, None),
            KeyBinding::new(&format!("{modifier}-alt-r"), Restart, None),
        ]);
        shell::bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if shell::workspace_target(cx).is_none() {
                quit(cx)
            }
        })
        .detach();
        conversation::turn_driver::install(runner, active, cx);
        let core = shell::AppCore::install(&db, core, cx);
        open_main_window(core, sessions, metadata, workspace, cx).expect("open VorkUI window");
        cx.activate(true);
    });
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use crate::{input, transcript::TranscriptView};
    use vorkspace_core::transcript::{Row, Transcript};
    use vorkui::{Context, Entity, Render, StyleRefinement, Window, div};
    use vorkui::{EntityInputHandler, ListOffset, point};
    struct Surface {
        transcript: Entity<TranscriptView>,
        input: Entity<input::Input>,
    }
    impl Render for Surface {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div().flex_1().min_h_0().child(
                        self.transcript
                            .clone()
                            .cached(StyleRefinement::default().size_full()),
                    ),
                )
                .child(
                    self.input
                        .clone()
                        .cached(StyleRefinement::default().w_full().h(px(76.))),
                )
        }
    }
    #[test]
    fn launch_uses_the_visible_display_frame_without_a_deferred_zoom() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| {
            let bounds = launch_bounds(cx);
            assert_eq!(
                bounds,
                WindowBounds::Windowed(cx.primary_display().unwrap().visible_bounds())
            );
        });
    }
    #[test]
    fn long_history_virtualizes_and_typing_does_not_rebuild_it() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(700.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new_entity(|cx| {
                        let transcript = cx.new_entity(|_| TranscriptView::new());
                        let mut history = Transcript::default();
                        for _ in 0..10_000 {
                            history.begin("assistant");
                            history.append("A bounded block of text.\nA second line.");
                        }
                        transcript.update(cx, |v, cx| v.patch(0, history.rows, cx));
                        Surface {
                            transcript,
                            input: cx.new_entity(input::Input::new),
                        }
                    })
                },
            )
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        let root = window.root(cx).unwrap();
        let transcript = root.read_with(cx, |v, _| v.transcript.clone());
        let (passes, rendered) = transcript.read_with(cx, |t, _| (t.render_passes, t.rendered));
        assert!(
            rendered > 0 && rendered < 100,
            "expected viewport-sized work, rendered {rendered} rows"
        );
        window
            .update(cx, |v, w, cx| {
                v.input.update(cx, |i, cx| {
                    i.replace_text_in_range(None, "Typing 🙂 stays local", w, cx)
                })
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            transcript.read_with(cx, |t, _| t.render_passes),
            passes,
            "typing must not rerender the transcript entity"
        );
        window
            .update(cx, |v, _, cx| {
                v.transcript.update(cx, |t, cx| {
                    t.list.pause_following_tail();
                    t.list.scroll_to(ListOffset {
                        item_ix: 5000,
                        offset_in_item: px(7.),
                    });
                    let anchor = t.list.logical_scroll_top();
                    t.patch(
                        9999,
                        vec![Row {
                            role: "assistant".into(),
                            text: "Changed streaming tail".into(),
                            first: true,
                            sent_at: None,
                        }],
                        cx,
                    );
                    assert_eq!(t.list.logical_scroll_top().item_ix, anchor.item_ix);
                    assert_eq!(
                        t.list.logical_scroll_top().offset_in_item,
                        anchor.offset_in_item
                    );
                });
            })
            .unwrap();
    }
}
