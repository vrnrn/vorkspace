use std::{cell::RefCell, rc::Rc};
use vorkui::{
    Context, ListAlignment, ListOffset, ListState, Pixels, Render, ScrollDelta, ScrollWheelEvent,
    VisualTestContext, Window, div, list, point, prelude::*, px,
};

struct VariableRows {
    state: ListState,
    height: Pixels,
}

impl Render for VariableRows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let height = self.height;
        div().size_full().child(
            list(self.state.clone(), move |_, _, _| {
                div().h(height).into_any_element()
            })
            .w(px(300.))
            .h(px(150.)),
        )
    }
}

#[test]
fn list_preserves_a_remeasured_anchor_across_prepend_and_reports_the_applied_wheel() {
    let cx = &mut vorkui::TestAppContext::new();
    let state = ListState::new(20, ListAlignment::Top, px(200.));
    let event = Rc::new(RefCell::new(None::<usize>));
    state.set_scroll_handler({
        let event = event.clone();
        move |scrolled, _, _| *event.borrow_mut() = Some(scrolled.item_ix)
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| VariableRows {
                state: state.clone(),
                height: px(50.),
            })
        })
        .unwrap()
    });
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |_, _, cx| {
            state.scroll_to(ListOffset {
                item_ix: 3,
                offset_in_item: px(20.),
            });
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    assert_eq!(state.bounds_for_item(3).unwrap().size.height, px(50.));
    window
        .update(visual, |view, _, cx| {
            state.remeasure_items(0..state.item_count());
            state.splice(0..0, 1);
            view.height = px(100.);
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let anchor = state.logical_scroll_top();
    assert_eq!((anchor.item_ix, anchor.offset_in_item), (4, px(40.)));
    visual.simulate_event(ScrollWheelEvent {
        position: point(px(30.), px(60.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-110.))),
        modifiers: Default::default(),
    });
    let applied = state.logical_scroll_top();
    assert_eq!(applied.item_ix, 5);
    assert_eq!(event.borrow().unwrap(), applied.item_ix);
}

struct UniformRows {
    state: ListState,
    requested: Rc<RefCell<Vec<usize>>>,
}
impl Render for UniformRows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let requested = self.requested.clone();
        requested.borrow_mut().clear();
        div().size_full().child(
            list(self.state.clone(), move |ix, _, _| {
                requested.borrow_mut().push(ix);
                div().h(px(28.)).child(ix.to_string())
            })
            .w(px(240.))
            .h(px(96.)),
        )
    }
}
#[test]
fn uniform_rows_visit_only_the_last_page_and_clamp_when_the_list_shrinks() {
    let cx = &mut vorkui::TestAppContext::new();
    let requested = Rc::new(RefCell::new(vec![]));
    let state = ListState::uniform(100_000, px(28.));
    state.follow_tail();
    let (view, mut visual) = cx.add_window_view(|_, _| UniformRows {
        state: state.clone(),
        requested: requested.clone(),
    });
    assert_eq!(&*requested.borrow(), &[99_999, 99_998, 99_997, 99_996]);
    assert_eq!(
        state.bounds_for_item(99_999).unwrap().bottom(),
        state.viewport_bounds().bottom()
    );
    view.update(&mut visual, |view, cx| {
        view.state.reset_with_uniform_height(1, px(28.));
        cx.notify();
    });
    visual.refresh().unwrap();
    assert_eq!(state.scroll_offset(), px(0.));
    assert_eq!(requested.borrow().as_slice(), &[0]);
}
