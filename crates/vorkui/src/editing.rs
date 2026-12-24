//! AppKit ranges are UTF-16 offsets; each editor owns conversion into its
//! document and the geometry of its caret. The host retains no text copy.
use crate::*;
use std::{ops::Range, rc::Rc};

#[derive(Clone, Debug)]
pub struct Selection {
    pub range: Range<usize>,
    pub reversed: bool,
}

pub trait EntityInputHandler: Sized + 'static {
    fn selected_text_range(
        &self,
        ignore_disabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Selection>;
    fn marked_text_range(&self) -> Option<Range<usize>>;
    fn unmark_text(&mut self, cx: &mut Context<Self>);
    fn text_for_range(&self, range: Range<usize>) -> Option<(String, Range<usize>)>;
    fn bounds_for_range(&self, range: Range<usize>, field: Bounds<Pixels>) -> Bounds<Pixels>;
    fn character_index_for_point(&self, p: Point<Pixels>) -> usize;
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    );
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    );
}

pub struct ElementInputHandler<T> {
    bounds: Bounds<Pixels>,
    owner: Entity<T>,
}
impl<T: EntityInputHandler> ElementInputHandler<T> {
    pub fn new(bounds: Bounds<Pixels>, owner: Entity<T>) -> Self {
        Self { bounds, owner }
    }
}
#[derive(Clone)]
pub(crate) struct Binding {
    focus: FocusHandle,
    handler: Rc<EditHandler>,
}
type EditHandler = dyn Fn(Edit, &mut Window, &mut App) -> Reply;
pub(crate) enum Edit {
    Selection,
    Marked,
    ClearMark,
    Text(Range<usize>),
    Bounds(Range<usize>),
    Hit(Point<Pixels>),
    Insert(Option<Range<usize>>, String),
    Mark(Option<Range<usize>>, String, Option<Range<usize>>),
}
pub(crate) enum Reply {
    Range(Range<usize>),
    Text(String, Range<usize>),
    Bounds(Bounds<Pixels>),
    Index(usize),
    Done,
    Missing,
}
impl Window {
    pub fn handle_input<T: EntityInputHandler>(
        &mut self,
        focus: &FocusHandle,
        target: ElementInputHandler<T>,
        _: &App,
    ) {
        let handler = move |request, w: &mut Window, cx: &mut App| {
            target.owner.update(cx, |editor, cx| match request {
                Edit::Selection => editor
                    .selected_text_range(false, w, cx)
                    .map_or(Reply::Missing, |s| Reply::Range(s.range)),
                Edit::Marked => editor
                    .marked_text_range()
                    .map_or(Reply::Missing, Reply::Range),
                Edit::ClearMark => {
                    editor.unmark_text(cx);
                    Reply::Done
                }
                Edit::Text(range) => editor
                    .text_for_range(range)
                    .map_or(Reply::Missing, |(s, r)| Reply::Text(s, r)),
                Edit::Bounds(range) => Reply::Bounds(editor.bounds_for_range(range, target.bounds)),
                Edit::Hit(p) => Reply::Index(editor.character_index_for_point(p)),
                Edit::Insert(range, s) => {
                    editor.replace_text_in_range(range, &s, w, cx);
                    Reply::Done
                }
                Edit::Mark(range, s, selection) => {
                    editor.replace_and_mark_text_in_range(range, &s, selection, w, cx);
                    Reply::Done
                }
            })
        };
        self.frame.editors.push(Binding {
            focus: focus.clone(),
            handler: Rc::new(handler),
        });
    }
    pub(crate) fn edit_text(&mut self, request: Edit, cx: &mut App) -> Reply {
        let Some(binding) = self
            .frame
            .editors
            .iter()
            .rev()
            .find(|b| b.focus.is_focused(self))
        else {
            return Reply::Missing;
        };
        let edit = binding.handler.clone();
        edit(request, self, cx)
    }
}
