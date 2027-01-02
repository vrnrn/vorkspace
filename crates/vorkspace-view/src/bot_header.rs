//! Fixed chat identity, outside the transcript's scroll and input ownership.
use crate::avatar;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, App, FontWeight, canvas, div, prelude::*, px};

/// The pinned avatar's side.
pub const FACE: f32 = 64.;
const BACKDROP: f32 = 256.;
pub const CHAT_HEIGHT: f32 = 48.;
pub const CHAT_FACE: f32 = 28.;
/// Clear of the window's top edge: the Bot page has no title bar.
pub const TOP: f32 = 24.;
pub const HEIGHT: f32 = TOP + FACE + 2. + 22.;

pub type Activate = std::rc::Rc<dyn Fn(&mut vorkui::Window, &mut App)>;

pub enum Identity {
    Hidden,
    Welcome,
    Chat,
}

/// A decorative welcome face can float above the empty state. Once there
/// are messages, keep the identity outside the text and its scroll range.
pub fn chat_surface(
    body: AnyElement,
    name: &str,
    look: avatar::BotLookConfig,
    status: &str,
    identity: Identity,
    activate: Option<Activate>,
) -> AnyElement {
    let area = div()
        .debug_selector(|| "bot-chat-transcript".into())
        .flex_1()
        .min_h_0()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden();
    match identity {
        Identity::Hidden => area.child(body),
        Identity::Welcome => area
            .child(backdrop_mask(true))
            .child(body)
            .child(backdrop_mask(false))
            .child(heading(look, name.to_owned(), status, activate, true)),
        Identity::Chat => area
            .child(heading(look, name.to_owned(), status, activate, false))
            .child(body),
    }
    .into_any_element()
}

fn backdrop_mask(begin: bool) -> AnyElement {
    div()
        .debug_selector(move || {
            if begin {
                "bot-chat-mask-begin"
            } else {
                "bot-chat-mask-end"
            }
            .into()
        })
        .absolute()
        .top(px(TOP + (FACE - BACKDROP) / 2.))
        .left(vorkui::relative(0.5))
        .ml(px(-BACKDROP / 2.))
        .size(px(BACKDROP))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    window.paint_quad(
                        vorkui::fill(bounds, vorkui::black())
                            .effect(vorkui::render::radial_cutout(begin, 0.2)),
                    );
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn heading(
    look: avatar::BotLookConfig,
    name: String,
    status: &str,
    activate: Option<Activate>,
    welcome: bool,
) -> AnyElement {
    div()
        .debug_selector(|| "bot-chat-header".into())
        .w_full()
        .flex()
        .items_center()
        .map(|d| {
            if welcome {
                d.absolute()
                    .top_0()
                    .left_0()
                    .h(px(HEIGHT))
                    .flex_col()
                    .pt(px(TOP))
                    .gap(px(2.))
            } else {
                d.flex_shrink_0()
                    .h(px(CHAT_HEIGHT))
                    .max_h(vorkui::relative(0.4))
                    .overflow_hidden()
                    .justify_center()
                    .gap_2()
            }
        })
        .text_color(content(1.))
        .child(
            div()
                .debug_selector({
                    let status = status.to_owned();
                    move || format!("bot-chat-header-{status}")
                })
                .flex_shrink_0()
                .child(
                    div()
                        .id("bot-face-open-island")
                        .when_some(activate, |d, activate| {
                            d.debug_selector(|| "bot-face-open-island".into())
                                .role(vorkui::Role::Button)
                                .aria_label("Show or hide sessions and documents")
                                .map(vorkspace_ui::theme::tab_reachable)
                                .cursor_pointer()
                                .on_click(move |_, window, cx| activate(window, cx))
                        })
                        .child(avatar::avatar_with_look(
                            look,
                            status,
                            if welcome { FACE } else { CHAT_FACE },
                        )),
                ),
        )
        .child(
            div()
                .debug_selector(|| "bot-chat-header-name".into())
                .max_w(vorkui::relative(0.7))
                .h(px(22.))
                .text_size(px(13.))
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(name),
        )
        .into_any_element()
}
