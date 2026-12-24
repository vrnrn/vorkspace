//! Scrollbar geometry for the file viewer.
pub const WIDTH: f32 = 18.;
pub(crate) const MIN_THUMB: f32 = 32.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub scrollable: bool,
    pub max_scroll: f32,
    pub max_thumb_top: f32,
    pub thumb_height: f32,
    pub thumb_top: f32,
}
impl Metrics {
    pub fn new(scroll: f32, content: f32, viewport: f32, track: f32) -> Self {
        let viewport = viewport.max(0.);
        let content = content.max(viewport);
        let track = track.max(0.);
        let max_scroll = (content - viewport).max(0.);
        if track == 0. || max_scroll == 0. {
            return Self {
                scrollable: false,
                max_scroll,
                max_thumb_top: 0.,
                thumb_height: track,
                thumb_top: 0.,
            };
        }
        let thumb_height = (track * viewport / content).max(MIN_THUMB).min(track);
        let max_thumb_top = (track - thumb_height).max(0.);
        Self {
            scrollable: true,
            max_scroll,
            max_thumb_top,
            thumb_height,
            thumb_top: (scroll / max_scroll).clamp(0., 1.) * max_thumb_top,
        }
    }
    pub fn scroll_from_pointer(self, y: f32, drag_offset: f32) -> f32 {
        if self.max_thumb_top == 0. {
            return 0.;
        }
        ((y - drag_offset) / self.max_thumb_top).clamp(0., 1.) * self.max_scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metrics_match_frontend_fixtures_and_drag_endpoints() {
        let m = Metrics::new(450., 1000., 100., 200.);
        assert_eq!(
            m,
            Metrics {
                scrollable: true,
                max_scroll: 900.,
                max_thumb_top: 168.,
                thumb_height: 32.,
                thumb_top: 84.
            }
        );
        assert_eq!(Metrics::new(0., 100., 100., 200.).thumb_height, 200.);
        assert!(!Metrics::new(0., 100., 100., 200.).scrollable);
        assert_eq!(Metrics::new(2000., 1000., 200., 100.).thumb_top, 68.);
        assert_eq!(m.scroll_from_pointer(200., 16.), 900.);
        assert_eq!(m.scroll_from_pointer(0., 16.), 0.);
    }
}
