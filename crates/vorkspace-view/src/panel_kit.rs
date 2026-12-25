//! Shared controls and styling for the project tool panels.
use std::sync::Arc;
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, FontFeatures, FontWeight, Hsla, Role, SharedString, div, prelude::*, px};

pub fn stroke() -> Hsla {
    content(0.04)
}
/// The line between panes, stronger than the rules inside one.
pub fn divider() -> Hsla {
    content(0.14)
}
pub fn selection() -> Hsla {
    content(0.1)
}

/// The rail's right edge follows the adjacent pane's rounded corners.
/// `cap_top` is the pane's top offset, or the title rule beside a compact rail.
pub fn rail_divider(cap_top: Option<f32>) -> impl IntoElement {
    vorkui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let edge = bounds.right().as_f32();
            let top = bounds.top().as_f32();
            let bottom = bounds.bottom().as_f32();
            let start = top + cap_top.map_or(TITLE_BAR_HEIGHT, |cap| cap + radius::SURFACE);
            let end = bottom - radius::SURFACE;
            let divider = content(0.08);
            if end > start {
                window.paint_quad(vorkui::fill(
                    vorkui::Bounds::new(
                        vorkui::point(px(edge - 1.), px(start)),
                        vorkui::size(px(1.), px(end - start)),
                    ),
                    divider,
                ));
            }
            let x = edge - 0.5;
            let at = |x, y| vorkui::point(px(x), px(y));
            let mut corners = vorkui::PathBuilder::stroke(px(1.));
            if let Some(cap) = cap_top {
                let rule = top + cap - 0.5;
                corners.move_to(at(x, top + cap + radius::SURFACE));
                corners.curve_to(at(edge + radius::SURFACE, rule), at(x, rule));
                if let Ok(path) = corners.build() {
                    window.paint_path(path, divider);
                }
                corners = vorkui::PathBuilder::stroke(px(1.));
            }
            corners.move_to(at(x, end));
            corners.curve_to(
                at(edge + radius::SURFACE, bottom + 0.5),
                at(x, bottom + 0.5),
            );
            if let Ok(path) = corners.build() {
                window.paint_path(path, divider);
            }
        },
    )
    .absolute()
    .inset_0()
}
// Tailwind v4.

pub fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// Tool headers share the open-file tab bar's height and bottom rule.
pub fn pane_header(id: &'static str, label: &'static str) -> vorkui::Div {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Toolbar)
        .aria_label(label)
        .h(px(PANE_HEADER_HEIGHT))
        .flex_shrink_0()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .border_b_1()
        .border_color(stroke())
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.85))
}

/// A 20px toolbar button with a 14px icon.
pub fn icon_action(
    id: impl Into<vorkui::ElementId>,
    label: impl Into<SharedString>,
    path: &'static str,
    enabled: bool,
) -> vorkui::Div {
    let id = id.into();
    let group: SharedString = format!("icon-action-{id:?}").into();
    let label = label.into();
    crate::controls::button(id, label.clone(), enabled)
        .tooltip(move |_, cx| {
            cx.new_entity(|_| crate::controls::Tooltip(label.clone()))
                .into()
        })
        .group(group.clone())
        .size(px(20.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::SMALL))
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
        })
        .child(
            icon(path, 14.)
                .text_color(content(0.55))
                .when(enabled, |i| {
                    i.group_hover(group, |s| s.text_color(content(1.)))
                }),
        )
}

/// The busy indicator: Loader, three cells counting up,
/// sized to the icon slot it replaces.
pub fn spinner(id: impl Into<vorkui::ElementId>, side: f32) -> AnyElement {
    Loader {
        id: id.into(),
        side,
    }
    .into_any_element()
}

/// How long each count of the loader holds.
const LOADER_STEP: std::time::Duration = std::time::Duration::from_millis(300);

/// The loader's count, advanced by its own timer. A repeating animation would
/// redraw its view on every display refresh for an image that changes three
/// times a cycle; this wakes the view only when a cell turns on. Dropped with
/// the element, which cancels the timer.
struct LoaderCount {
    shown: usize,
    _tick: vorkui::Task<()>,
}

struct Loader {
    id: vorkui::ElementId,
    side: f32,
}

vorkui::component!(Loader);
impl RenderOnce for Loader {
    fn render(self, window: &mut vorkui::Window, cx: &mut vorkui::App) -> impl IntoElement {
        // Reduce Motion: a still loader, all cells lit, and no timer.
        if cx.reduce_motion() {
            return loader_cells(self.side, 3);
        }
        let count = window.use_keyed_state(self.id, cx, |_, cx| LoaderCount {
            shown: 1,
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOADER_STEP).await;
                    if this
                        .update(cx, |count: &mut LoaderCount, cx| {
                            count.shown = count.shown % 3 + 1;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        });
        loader_cells(self.side, count.read(cx).shown)
    }
}

/// The loader's three cells with `shown` of them lit.
fn loader_cells(side: f32, shown: usize) -> vorkui::Div {
    // Three cells and two gaps of the same size fill the slot's width.
    let cell = (side / 5.).floor().max(2.);
    div()
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(cell))
        .children((0..3).map(|index| {
            div()
                .size(px(cell))
                .when(index < shown, |d| d.bg(content(0.6)))
                .when(index >= shown, |d| d.bg(content(0.1)))
        }))
}

/// A path as people read it: under the home folder it starts with `~`.
pub fn home_relative(path: &std::path::Path) -> String {
    std::env::var_os("HOME")
        .and_then(|home| {
            path.strip_prefix(home).ok().map(|rest| {
                if rest.as_os_str().is_empty() {
                    "~".to_owned()
                } else {
                    format!("~/{}", rest.display())
                }
            })
        })
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod loader_tests {
    use super::*;
    use vorkui::VisualTestContext;

    struct Host;
    impl vorkui::Render for Host {
        fn render(
            &mut self,
            _: &mut vorkui::Window,
            _: &mut vorkui::Context<Self>,
        ) -> impl IntoElement {
            div().size_full().child(spinner("loader-under-test", 14.))
        }
    }

    /// Cells lit, read from the painted quads: lit cells are solid ink.
    fn lit(visual: &mut VisualTestContext) -> usize {
        visual.update(|window, _| {
            window
                .painted_quads()
                .iter()
                .filter(|q| q.background == vorkui::Background::from(content(0.6)))
                .count()
        })
    }

    #[test]
    fn the_loader_counts_on_a_timer_and_never_asks_for_frames() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| cx.new_entity(|_| Host))
                .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(lit(visual), 1);
        // Nothing waits on the next display refresh: the view sleeps between
        // counts instead of redrawing every frame.
        let waiting = visual.update(|window, cx| window.simulate_next_frame(cx));
        assert_eq!(waiting, 0);
        visual.executor().advance_clock(LOADER_STEP);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(lit(visual), 2);
        visual.executor().advance_clock(LOADER_STEP * 2);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(lit(visual), 1, "after three it starts over");
    }

    #[test]
    fn under_reduce_motion_the_loader_holds_still() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| cx.new_entity(|_| Host))
                .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(lit(visual), 3);
        visual.executor().advance_clock(LOADER_STEP * 4);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(lit(visual), 3);
    }
}
