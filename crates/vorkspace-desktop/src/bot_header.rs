//! Fixed chat identity, outside the transcript's scroll and input ownership.
use crate::avatar;
use vorkspace_core::bot::Bot;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, App, FontWeight, canvas, div, prelude::*, px};

const FACE: f32 = 64.;
const BACKDROP: f32 = 256.;
/// Clear of the window's top edge: the Bot page has no title bar.
pub(crate) const TOP: f32 = 24.;
pub(crate) const HEIGHT: f32 = TOP + FACE + 2. + 22.;

pub(crate) type Activate = std::rc::Rc<dyn Fn(&mut vorkui::Window, &mut App)>;

/// The chat owner supplies only its transcript body, never composer/attention
/// controls. This is the shared clipping and pass-through contract for identity.
pub(crate) fn chat_surface(
    body: AnyElement,
    bot: &Bot,
    status: &str,
    visible: bool,
    activate: Option<Activate>,
) -> AnyElement {
    chat_surface_with_look(
        body,
        bot,
        avatar::BotLookConfig::from_bot(bot),
        status,
        visible,
        activate,
    )
}

pub(crate) fn chat_surface_with_look(
    body: AnyElement,
    bot: &Bot,
    look: avatar::BotLookConfig,
    status: &str,
    visible: bool,
    activate: Option<Activate>,
) -> AnyElement {
    div()
        .debug_selector(|| "bot-chat-transcript".into())
        .flex_1()
        .min_h_0()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .when(visible, |d| d.child(backdrop_mask(true)))
        .child(body)
        .when(visible, |d| d.child(backdrop_mask(false)))
        .when(visible, |d| {
            d.child(heading(look, bot.label(), status, activate))
        })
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
) -> AnyElement {
    // The transcript host clips this decoration before the composer. Absolute
    // layout reserves no chat space. Only an interactive face owns a hitbox.
    div()
        .debug_selector(|| "bot-chat-header".into())
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(HEIGHT))
        .flex()
        .flex_col()
        .items_center()
        .pt(px(TOP))
        .gap(px(2.))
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
                                .aria_label("Show Bot sessions and documents")
                                .map(vorkspace_ui::theme::tab_reachable)
                                .cursor_pointer()
                                .on_click(move |_, window, cx| activate(window, cx))
                        })
                        .child(avatar::avatar_with_look(look, status, FACE)),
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
