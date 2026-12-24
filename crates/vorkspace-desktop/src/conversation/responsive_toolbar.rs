//! Choose the toolbar from its actual layout in the same frame as a resize.
use vorkui::{
    AnyElement, App, AvailableSpace, Bounds, Element, LayoutId, Pixels, Style, Window, px, size,
};

pub(super) struct ResponsiveToolbar {
    wide: AnyElement,
    compact: AnyElement,
}
impl ResponsiveToolbar {
    pub(super) fn new(wide: AnyElement, compact: AnyElement) -> Self {
        Self { wide, compact }
    }
}
impl Element for ResponsiveToolbar {
    type Layout = ();
    type Geometry = bool;
    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = vorkui::relative(1.).into();
        // Both presentations occupy a single 26pt row plus 4pt top inset.
        style.size.height = px(30.).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let available = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::MaxContent,
        );
        let wide_size = self.wide.layout_as_root(available, window, cx);
        let compact = wide_size.height > px(30.5);
        if compact {
            self.compact.layout_as_root(available, window, cx);
            self.compact.prepaint_at(bounds.origin, window, cx);
        } else {
            self.wide.prepaint_at(bounds.origin, window, cx);
        }
        compact
    }
    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        _: &mut (),
        compact: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *compact {
            self.compact.paint(window, cx);
        } else {
            self.wide.paint(window, cx);
        }
    }
}
