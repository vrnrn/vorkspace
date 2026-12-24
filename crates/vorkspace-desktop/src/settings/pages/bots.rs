use crate::settings::SettingsView;

use crate::settings::{management::Target, widgets::icon_action};
use vorkui::{AnyElement, Context, SharedString, div, prelude::*, px};
impl SettingsView {
    pub(super) fn bots_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let rows = vec![self.switch_row(
            Some("bots-enabled"),
            true,
            "Show in navigation",
            None,
            vec![self.toggle(
                "bots-enabled",
                "Show bots",
                p.bots,
                false,
                cx,
                |this, on, cx| this.update(cx, |p| p.bots = on),
            )],
        )];
        let roster = self.bot_roster_rows(cx);
        vec![
            self.card(None, rows).into_any_element(),
            self.group(Some("bot-list"), false, "Your bots", None, None, roster),
        ]
    }

    fn bot_roster_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut roster = Vec::new();
        for (ix, bot) in self.ctx.bots.clone().into_iter().enumerate() {
            let description = match bot.projects.split_last() {
                None => "No projects yet".to_owned(),
                Some((last, [])) => format!("Works on {last}"),
                Some((last, others)) => format!("Works on {} and {last}", others.join(", ")),
            };
            let label = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .debug_selector(|| "settings-bot-mascot".into())
                        .size(px(16.))
                        .flex_shrink_0()
                        .child(crate::avatar::avatar_with_look(bot.look, "idle", 16.)),
                )
                .child(
                    div()
                        .debug_selector(|| "settings-bot-name".into())
                        .min_w_0()
                        .truncate()
                        .child(bot.name.clone()),
                );
            let reset = bot.clone();
            let controls = vec![
                icon_action(
                    "reset-bot",
                    format!("Reset {} to defaults", bot.name),
                    "rotate-ccw",
                    28.,
                    14.,
                    0.4,
                    false,
                )
                .debug_selector(|| "settings-bot-reset".into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_management(Target::ResetBot(reset.clone()), window, cx)
                }))
                .into_any_element(),
            ];
            roster.push(
                div()
                    .id(SharedString::from(format!("settings-bot-{}", bot.id)))
                    .child(self.row(None, ix == 0, label, Some(description.into()), controls))
                    .into_any_element(),
            );
        }
        if roster.is_empty() {
            roster.push(
                super::super::widgets::empty_inline(
                    "ghost",
                    "No bots yet",
                    "Create a Bot from the sidebar.",
                )
                .into_any_element(),
            );
        }

        roster
    }
}
