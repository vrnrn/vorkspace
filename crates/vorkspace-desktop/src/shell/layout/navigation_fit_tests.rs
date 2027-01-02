use super::*;
use crate::shell::tests::window;
use vorkspace_ui::radius;

#[test]
fn the_open_rail_holds_navigation_at_low_zoom() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, _) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1100.), px(800.)));
    for scale in [60, 80, 100, 160] {
        window
            .update(visual, |shell, w, cx| {
                shell.workspace.project_rail_open = true;
                shell.workspace.project_rail_width = 180.;
                shell.workspace.preferences.ui_scale = scale;
                cx.set_global(shell.workspace.preferences.clone());
                w.set_ui_scale(scale as f32 / 100., cx);
                shell.focus_search(w, cx);
                shell.invalidate_chrome(cx);
                cx.notify();
            })
            .unwrap();
        vorkspace_ui::clock::settle_animations(window, visual);
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        let forward = visual.debug_bounds("toggle-explorer").unwrap();
        let pane = visual.debug_bounds("main-pane-frame").unwrap();
        let header = visual.debug_bounds("app-search-header").unwrap();
        assert!(
            forward.right() <= rail.right(),
            "{scale}%: {forward:?} {rail:?}"
        );
        // Search shares one title row with the other workspace tabs.
        assert_eq!(header.top(), pane.top() + px(TITLE_BAR_HEIGHT), "{scale}%");
        // The saved width is untouched for when zoom rises again.
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.project_rail_width, 180., "{scale}%")
            })
            .unwrap();
    }
}

#[test]
fn the_icon_rail_divider_curves_into_the_title_rule() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, session) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1000.), px(700.)));
    let lead_rule_left = |visual: &mut vorkui::VisualTestContext| {
        window
            .update(visual, |_, w, _| {
                let scale = w.scale_factor();
                w.painted_quads()
                    .iter()
                    .filter(|q| {
                        q.border_widths.bottom.0 > 0.
                            && q.border_color.a > 0.
                            && q.bounds.top().0 == 0.
                            && (q.bounds.size.height.0 / scale - TITLE_BAR_HEIGHT).abs() < 0.5
                    })
                    .map(|q| q.bounds.left().0 / scale)
                    .fold(f32::INFINITY, f32::min)
            })
            .unwrap()
    };
    window
        .update(visual, |shell, w, cx| {
            shell.workspace.project_rail_open = false;
            shell.open(session, w, cx);
            shell.set_sidebar_visible(false);
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    let rail = visual.debug_bounds("classic-project-rail").unwrap();
    window
        .update(visual, |shell, _, _| assert!(shell.rail_meets_title_rule()))
        .unwrap();
    // The rule leaves the corner to the divider's curve.
    assert_eq!(
        lead_rule_left(visual),
        rail.right().as_f32() + radius::SURFACE,
        "rail={rail:?} pane={:?}",
        visual.debug_bounds("main-pane-frame")
    );
    // A left sidebar takes the overhang, and the rule, in its own row.
    window
        .update(visual, |shell, _, cx| {
            shell.set_sidebar_visible(true);
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    let rail = visual.debug_bounds("classic-project-rail").unwrap();
    let row = visual.debug_bounds("sidebar-navigation-row").unwrap();
    let sidebar = visual.debug_bounds("sidebar-frame").unwrap();
    let pane = visual.debug_bounds("main-pane-frame").unwrap();
    assert_eq!(row.left(), rail.right());
    assert_eq!(row.right(), sidebar.right());
    assert_eq!(
        lead_rule_left(visual),
        rail.right().as_f32() + radius::SURFACE
    );
    // The pane's tabs start at its edge; navigation does not reach it.
    // Inside the pane's own 1px border beside the sidebar.
    let strip = visual.debug_bounds("title-tab-strip").unwrap();
    assert_eq!(strip.left(), pane.left() + px(1.));
}

#[test]
fn the_open_rail_narrows_to_its_contents_and_no_further() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, _) = window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1400.), px(900.)));
    for scale in [60, 85, 100, 160] {
        window
            .update(visual, |shell, w, cx| {
                shell.workspace.project_rail_open = true;
                shell.workspace.preferences.ui_scale = scale;
                cx.set_global(shell.workspace.preferences.clone());
                w.set_ui_scale(scale as f32 / 100., cx);
                shell.drag_resize(crate::shell::ResizeTarget::ProjectRail, 10., cx);
                shell.invalidate_chrome(cx);
                cx.notify();
            })
            .unwrap();
        vorkspace_ui::clock::settle_animations(window, visual);
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        let buttons = visual.debug_bounds("toggle-explorer").unwrap();
        let logo = visual.debug_bounds("status-mark").unwrap();
        // The title bar's buttons set the limit, or the logo at high zoom.
        let spare = rail.right() - buttons.right().max(logo.right() + px(12.));
        assert!(spare >= px(0.) && spare <= px(8.), "{scale}%: {spare:?}");
    }
}
