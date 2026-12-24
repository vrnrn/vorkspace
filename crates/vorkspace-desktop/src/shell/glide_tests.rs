//! Title tab selection fills and Settings segment animation.
use super::*;
use vorkui::{VisualTestContext, WindowHandle, point, size};

/// Bounds of every solid `content(0.1)` thumb painted with control corners.
fn thumbs(window: WindowHandle<Shell>, visual: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    window
        .update(visual, |_, window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| {
                    quad.background
                        .as_solid()
                        .is_some_and(|color| (color.a - 0.1).abs() < 0.001)
                        && (quad.corner_radii.top_left.0 - 6. * scale).abs() < 0.5
                })
                .map(|quad| {
                    Bounds::new(
                        point(
                            px(quad.bounds.left().0 / scale),
                            px(quad.bounds.top().0 / scale),
                        ),
                        size(
                            px(quad.bounds.size.width.0 / scale),
                            px(quad.bounds.size.height.0 / scale),
                        ),
                    )
                })
                .collect()
        })
        .unwrap()
}

fn frame(window: WindowHandle<Shell>, visual: &mut VisualTestContext, elapsed_ms: u64) {
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(elapsed_ms));
    visual
        .update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx);
        })
        .unwrap();
}

fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    (a.left() - b.left()).abs() < px(0.5)
        && (a.top() - b.top()).abs() < px(0.5)
        && (a.size.width - b.size.width).abs() < px(0.5)
}

#[test]
fn title_tab_selection_fill_moves_in_the_first_frame() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, a, b) = super::tests::same_project_window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let plate = |visual: &mut VisualTestContext, id: i64| {
        visual
            .debug_bounds(Box::leak(format!("title-tab-plate-{id}").into_boxed_str()))
            .unwrap()
    };
    let active = window
        .update(visual, |shell, _, _| shell.workspace.active_tab())
        .unwrap()
        .unwrap();
    let other = if active == a { b } else { a };
    let from = plate(visual, active);
    let in_strip = |thumbs: Vec<Bounds<Pixels>>| -> Vec<Bounds<Pixels>> {
        thumbs
            .into_iter()
            .filter(|t| (t.top() - from.top()).abs() < px(0.5))
            .collect()
    };
    // At rest the thumb is the selected plate's fill, and only one is drawn.
    let resting = in_strip(thumbs(window, visual));
    assert_eq!(resting.len(), 1, "{resting:?}");
    assert!(near(resting[0], from), "{:?} vs {from:?}", resting[0]);

    let tab = visual
        .debug_bounds(Box::leak(format!("title-tab-{other}").into_boxed_str()))
        .unwrap();
    visual.simulate_click(tab.center(), Default::default());
    visual.run_until_parked();
    frame(window, visual, 0);
    let to = plate(visual, other);
    let landed = in_strip(thumbs(window, visual));
    assert_eq!(landed.len(), 1, "{landed:?}");
    assert!(near(landed[0], to), "{:?} vs {to:?}", landed[0]);
}

#[test]
fn a_settings_segment_thumb_slides_to_the_chosen_option() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, _) = super::tests::window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open_settings(crate::settings::Section::Chat, w, cx)
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    // Segment thumbs carry the frame's inner corners: control less its inset.
    let segments = |visual: &mut VisualTestContext, top: Pixels| -> Vec<Bounds<Pixels>> {
        window
            .update(visual, |_, window, _| {
                let scale = window.scale_factor();
                window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| {
                        quad.background
                            .as_solid()
                            .is_some_and(|color| (color.a - 0.1).abs() < 0.001)
                            && (quad.corner_radii.top_left.0
                                - (vorkspace_ui::radius::CONTROL - 3.) * scale)
                                .abs()
                                < 0.5
                            && (quad.bounds.top().0 / scale - top.as_f32()).abs() < 0.5
                    })
                    .map(|quad| {
                        Bounds::new(
                            point(
                                px(quad.bounds.left().0 / scale),
                                px(quad.bounds.top().0 / scale),
                            ),
                            size(
                                px(quad.bounds.size.width.0 / scale),
                                px(quad.bounds.size.height.0 / scale),
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap()
    };
    let from = visual
        .debug_bounds("settings-transcript-layout-chat")
        .unwrap();
    let to = visual
        .debug_bounds("settings-transcript-layout-full")
        .unwrap();
    let resting = segments(visual, from.top());
    assert_eq!(resting.len(), 1, "{resting:?}");
    assert!(near(resting[0], from), "{:?} vs {from:?}", resting[0]);

    visual.simulate_click(to.center(), Default::default());
    visual.run_until_parked();
    frame(window, visual, 16);
    frame(window, visual, 16);
    let moving = segments(visual, from.top());
    assert_eq!(moving.len(), 1, "one shape travels: {moving:?}");
    let (low, high) = if from.left() < to.left() {
        (from.left(), to.left())
    } else {
        (to.left(), from.left())
    };
    assert!(
        moving[0].left() > low + px(0.5) && moving[0].left() < high - px(0.5),
        "{:?} travels from {from:?} to {to:?}",
        moving[0]
    );
    for _ in 0..30 {
        frame(window, visual, 16);
    }
    let landed = segments(visual, to.top());
    assert_eq!(landed.len(), 1, "{landed:?}");
    assert!(near(landed[0], to), "{:?} vs {to:?}", landed[0]);
}
