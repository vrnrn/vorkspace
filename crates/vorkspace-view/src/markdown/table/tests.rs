use super::*;
use vorkspace_model::markdown_model::parse_full;
use vorkui::{
    Context, HeadlessAppContext, InputEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render,
    ScrollDelta, ScrollWheelEvent, WindowHandle,
};

const ID: &str = "table-layout";
const COMPACT: &str = "| Job | Stage | Start | Finish | Code | Run |\n| --- | --- | --- | --- | --- | --- |\n| Lint | Static | 12:15 | 12:16 | 0 | #47 |";

fn wide_table() -> String {
    let headers = (0..6)
        .map(|index| format!("Continuous integration check {index}"))
        .collect::<Vec<_>>()
        .join(" | ");
    let values =
        ["The integration test has a detailed failure message for this column"; 6].join(" | ");
    format!("| {headers} |\n| --- | --- | --- | --- | --- | --- |\n| {values} |")
}

struct Surface {
    row: MarkdownRow,
    scroll: ScrollHandle,
}

impl Render for Surface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut table = render(&self.row, ID.into(), Tone::Normal, None, &None);
        table.scroll = Some(self.scroll.clone());
        div()
            .size_full()
            .font_family(vorkspace_ui::fonts::UI)
            .bg(rgb(0x161616))
            .child(div().w_full().p(px(12.)).child(table))
    }
}

struct Fixture {
    cx: HeadlessAppContext,
    window: WindowHandle<Surface>,
    scroll: ScrollHandle,
}

impl Fixture {
    fn new(width: f32, markdown: &str) -> Self {
        Self::with_scale(width, markdown, 1.)
    }

    fn with_scale(width: f32, markdown: &str, scale: f32) -> Self {
        let mut cx = HeadlessAppContext::new(crate::assets::Assets);
        let row = rows(&parse_full(markdown).blocks[0].block).remove(0);
        let scroll = ScrollHandle::new();
        let handle = scroll.clone();
        let window = cx
            .open_window(size(px(width), px(450.)), |window, cx| {
                window.set_ui_scale(scale, cx);
                cx.new_entity(|_| Surface {
                    row,
                    scroll: handle,
                })
            })
            .unwrap();
        let mut fixture = Self { cx, window, scroll };
        fixture.draw();
        fixture
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx);
            })
            .unwrap();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.window
            .update(&mut self.cx, |_, window, _| window.debug_bounds(selector))
            .unwrap()
    }

    fn cue(&mut self, direction: &str) -> bool {
        self.bounds(&format!("markdown-table-more-{direction}-{ID}"))
            .is_some()
    }

    fn event(&mut self, event: impl InputEvent) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(event.to_platform_input(), cx);
            })
            .unwrap();
        self.draw();
    }

    fn click(&mut self, direction: &str) {
        let bounds = self
            .bounds(&format!("markdown-table-scroll-{direction}-{ID}"))
            .unwrap();
        let position = self
            .window
            .update(&mut self.cx, |_, window, _| {
                bounds
                    .center()
                    .map(|coordinate| coordinate * window.ui_scale())
            })
            .unwrap();
        self.event(MouseMoveEvent {
            position,
            ..Default::default()
        });
        self.event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        });
        self.event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        });
    }

    fn resize(&mut self, width: f32) {
        self.window
            .update(&mut self.cx, |_, window, _| {
                window.resize(size(px(width), px(450.)))
            })
            .unwrap();
        self.draw();
    }
}

#[test]
fn six_compact_columns_fit_without_a_hidden_last_column_or_an_overflow_strip() {
    let mut fixture = Fixture::new(430., COMPACT);
    let viewport = fixture.scroll.bounds();
    assert_eq!(fixture.scroll.max_offset().x, px(0.));
    assert!(
        fixture
            .bounds(&format!("markdown-table-overflow-{ID}"))
            .is_none()
    );
    for column in 0..6 {
        let header = fixture
            .bounds(&format!("markdown-table-cell-{ID}-0-{column}"))
            .unwrap();
        let value = fixture
            .bounds(&format!("markdown-table-cell-{ID}-1-{column}"))
            .unwrap();
        assert!(header.left() >= viewport.left() && header.right() <= viewport.right() + px(0.5));
        assert_eq!(header.left(), value.left());
        assert_eq!(header.size.width, value.size.width);
        assert!(header.size.width >= px(COMPACT_MIN));
    }
}

#[test]
fn exactly_five_visible_columns_still_reveal_the_sixth_with_a_persistent_mouse_control() {
    // 24px page padding and 2px frame leave exactly 800px for five 160px columns.
    let mut fixture = Fixture::new(826., &wide_table());
    let viewport = fixture.scroll.bounds();
    assert!((viewport.size.width - px(800.)).abs() <= px(0.5));
    let sixth = fixture
        .bounds(&format!("markdown-table-cell-{ID}-0-5"))
        .unwrap();
    assert!(sixth.left() >= viewport.right() - px(0.5));
    assert!(fixture.cue("right"));
    assert!(!fixture.cue("left"));
    let hint = fixture
        .bounds(&format!("markdown-table-overflow-{ID}"))
        .unwrap();
    assert!(
        hint.top() >= viewport.bottom(),
        "the cue must never cover table data"
    );
    fixture.click("right");
    assert_eq!(fixture.scroll.offset().x, -fixture.scroll.max_offset().x);
    assert!(fixture.cue("left"));
    assert!(!fixture.cue("right"));
    let sixth = fixture
        .bounds(&format!("markdown-table-cell-{ID}-0-5"))
        .unwrap();
    assert!(sixth.right() <= fixture.scroll.bounds().right() + px(0.5));
    fixture.click("left");
    assert_eq!(fixture.scroll.offset().x, px(0.));
    assert!(fixture.cue("right"));
}

#[test]
fn wheel_and_resize_update_both_directions_and_remove_the_cue_when_every_column_fits() {
    let mut fixture = Fixture::new(506., &wide_table());
    let position = fixture.scroll.bounds().center();
    fixture.event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
        ..Default::default()
    });
    assert!(fixture.scroll.offset().x < px(0.));
    assert!(fixture.cue("both"));
    assert!(!fixture.cue("right"));
    fixture.resize(1300.);
    assert_eq!(fixture.scroll.max_offset().x, px(0.));
    assert_eq!(fixture.scroll.offset().x, px(0.));
    assert!(
        fixture
            .bounds(&format!("markdown-table-overflow-{ID}"))
            .is_none()
    );
    fixture.resize(506.);
    assert!(fixture.cue("right"));
    assert!(!fixture.cue("both"));
}

#[test]
fn virtual_table_chunks_share_widths_sampled_from_the_entire_table() {
    let mut markdown = String::from("| Key | Value |\n| --- | --- |\n");
    for index in 0..30 {
        markdown.push_str(&format!(
            "| {index} | {} |\n",
            if index == 29 {
                "The last chunk contains a much longer descriptive value"
            } else {
                "Short"
            }
        ));
    }
    let chunks = rows(&parse_full(&markdown).blocks[0].block);
    assert_eq!(chunks.len(), 2);
    let Part::Table { columns: first, .. } = &chunks[0].part else {
        panic!()
    };
    let Part::Table { columns: last, .. } = &chunks[1].part else {
        panic!()
    };
    assert!(Arc::ptr_eq(first, last));
    assert_eq!(first[0], COMPACT_MIN);
    assert!(first[1] > PROSE_MIN);
}

#[test]
fn fitting_columns_have_no_phantom_scroll_range_at_width_and_zoom_boundaries() {
    let mut fixture = Fixture::new(410., COMPACT);
    for width in [410., 410.25, 410.5, 411., 430., 431., 506.] {
        fixture.resize(width);
        assert!(fixture.scroll.bounds().size.width >= px(384.));
        assert_eq!(fixture.scroll.max_offset().x, px(0.), "width {width}");
        assert_eq!(fixture.scroll.offset().x, px(0.));
        assert!(
            fixture
                .bounds(&format!("markdown-table-overflow-{ID}"))
                .is_none()
        );
    }
    for scale in [0.8, 0.9, 1., 1.1, 1.25] {
        let mut fixture = Fixture::with_scale(600., COMPACT, scale);
        for width in [600., 601., 430., 600.] {
            fixture.resize(width);
            let overflows = fixture.scroll.bounds().size.width < px(383.5);
            if overflows {
                assert!(fixture.scroll.max_offset().x > px(0.));
                assert!(fixture.cue("right"));
            } else {
                assert_eq!(
                    fixture.scroll.max_offset().x,
                    px(0.),
                    "width {width} at zoom {scale}"
                );
                assert_eq!(fixture.scroll.offset().x, px(0.));
                assert!(
                    fixture
                        .bounds(&format!("markdown-table-overflow-{ID}"))
                        .is_none()
                );
            }
        }
    }
}
