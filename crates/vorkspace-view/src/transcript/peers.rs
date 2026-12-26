//! Peer provenance is derived from saved internal prompts, independently of
//! delivery cursors and the provider's conversation state.
use super::*;
use crate::avatar::BotLookConfig;
use std::collections::HashMap;
use vorkspace_core::bot::{
    Bot,
    peers::{Origin, presentation},
};

/// Resolve the avatar by stable Bot identity, even after it changes name.
pub fn peer_looks(bots: &[Bot]) -> HashMap<String, BotLookConfig> {
    bots.iter()
        .map(|bot| (bot.id.clone(), BotLookConfig::from_bot(bot)))
        .collect()
}

pub(super) fn prompt_origin(rows: &[Row]) -> Option<Origin> {
    if !rows.first().is_some_and(|row| {
        row.role == "bot-system" && row.text.starts_with("<bot_peer_message>\nFrom: ")
    }) {
        return None;
    }
    let text: String = rows.iter().map(|row| row.text.as_str()).collect();
    presentation(&text).map(|(origin, _)| origin)
}

fn replying_to(sender: &str) -> String {
    format!("replying to {sender}")
}

impl TranscriptView {
    pub(super) fn peer_at(&self, start: usize) -> Option<&Origin> {
        let message = self
            .messages
            .get(self.messages.partition_point(|m| m.start < start))?;
        message.peer.as_ref().filter(|_| message.start == start)
    }

    /// Replace the roster snapshot used to give a peer sender its avatar.
    pub fn set_peer_looks(
        &mut self,
        looks: &HashMap<String, BotLookConfig>,
        cx: &mut Context<Self>,
    ) {
        if &self.peer_looks != looks {
            self.peer_looks.clone_from(looks);
            cx.notify();
        }
    }

    /// A Bot's name and avatar, drawn alike wherever a Bot is named.
    pub(super) fn bot_pill(name: SharedString, look: Option<BotLookConfig>) -> vorkui::Div {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .max_w(px(320.))
            .rounded_full()
            .bg(content(0.07))
            .py(px(2.))
            .pl(px(if look.is_some() { 8. } else { 12. }))
            .pr_3()
            .children(look.map(|look| {
                div()
                    .debug_selector(|| "bot-pill-avatar".into())
                    .size(px(14.))
                    .flex_shrink_0()
                    .child(crate::avatar::avatar_with_look(look, "idle", 14.))
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(vorkui::FontWeight::MEDIUM)
                    .text_color(content(0.8))
                    .child(name),
            )
    }

    fn peer_chip(&self, peer: &Origin) -> vorkui::Div {
        Self::bot_pill(
            peer.name.clone().into(),
            self.peer_looks.get(&peer.id).copied(),
        )
        .debug_selector(|| "bot-peer-chip".into())
    }

    /// The Bot whose chat this is.
    fn own_chip(&self) -> vorkui::Div {
        let (look, name) = self
            .bot_look
            .clone()
            .map_or((None, "Bot".into()), |(look, name)| (Some(look), name));
        Self::bot_pill(name, look).debug_selector(|| "bot-own-chip".into())
    }

    pub(super) fn peer_message_label(&self, peer: &Origin) -> vorkui::AnyElement {
        let recipient = self
            .bot_look
            .as_ref()
            .map_or("Bot", |(_, name)| name.as_ref());
        div()
            .id("bot-peer-message-label")
            .debug_selector(|| "bot-peer-message-label".into())
            .role(Role::Label)
            .aria_label(format!("{} to {recipient}", peer.name))
            .min_w_0()
            .flex()
            .items_center()
            .gap_1p5()
            .pb_1()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(content(0.6))
            .child(self.peer_chip(peer))
            .child("→")
            .child(self.own_chip())
            .into_any_element()
    }

    pub(super) fn peer_message_body(
        &self,
        start: usize,
        peer: &Origin,
        first: bool,
        last: bool,
        body: vorkui::AnyElement,
    ) -> vorkui::AnyElement {
        div()
            .id(("bot-peer-message", start))
            .w_full()
            .max_w(px(576.))
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .pt(px(if first { 10. } else { 0. }))
            .pb(px(if last { 10. } else { 0. }))
            .when(first, |d| d.child(self.peer_message_label(peer)))
            .child(
                div()
                    .debug_selector(|| "bot-peer-bubble".into())
                    .relative()
                    .max_w_full()
                    .min_w_0()
                    .when(!(first && last), |d| d.w_full())
                    .bg(user_bubble_fill())
                    .px_3()
                    .pt(px(if first { 8. } else { 0. }))
                    .pb(px(if last { 8. } else { 0. }))
                    .when(first, |d| d.rounded_t_xl())
                    .when(last, |d| d.rounded_b_xl())
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .when(first, |d| d.children(self.reaction_badge(start)))
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn peer_response_label(&self, turn: usize) -> Option<vorkui::AnyElement> {
        let prompt = self.prompt_start(turn);
        // What follows another Bot's answer is written for the user.
        let peer = self.peer_at(prompt).filter(|peer| !peer.answer)?;
        let label = replying_to(&peer.name);
        let bot = self
            .bot_look
            .as_ref()
            .map_or("Bot", |(_, name)| name.as_ref());
        Some(
            div()
                .id("bot-peer-response-label")
                .debug_selector(|| "bot-peer-response-label".into())
                .role(Role::Label)
                .aria_label(format!("{bot}, {label}"))
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .text_color(content(0.6))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .child("replying to"),
                )
                .child(self.peer_chip(peer))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests;
