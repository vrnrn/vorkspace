use super::*;
use serde_json::{Value, json};

impl Bots {
    pub(super) fn refresh_chat_cards(&self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self
            .chats
            .get(id)
            .filter(|chat| self.chat_visible(id, chat))
        else {
            return;
        };
        let Some(bot) = self.roster.get(id) else {
            return;
        };
        if chat.read(cx).needs_history_restore() {
            // Card writes require the complete history and their durable CAS.
            // Restore only when this window actually contains cards to refresh;
            // the next history update refreshes their state.
            if chat
                .read(cx)
                .bot_rows(cx)
                .iter()
                .any(|row| row.role == "bot-card")
            {
                chat.update(cx, |view, cx| view.load_complete(cx));
            }
            return;
        }
        // Only mutable cards need a snapshot; never clone the conversation's
        // prose or tool output while refreshing a few card states.
        let cards = chat
            .read(cx)
            .bot_rows(cx)
            .iter()
            .enumerate()
            .filter(|(_, r)| r.role == "bot-card")
            .map(|(index, row)| (index, row.text.clone()))
            .collect::<Vec<_>>();
        let generation = chat.read(cx).submission_generation;
        for (index, text) in cards {
            let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if !matches!(value["type"].as_str(), Some("habit" | "document")) {
                continue;
            }
            let original = value.clone();
            let Some(id) = value["id"].as_str().map(str::to_owned) else {
                continue;
            };
            if value["type"] == "habit" {
                // The settings panel owns only its loaded Bot's habit data.
                if self.active.as_ref() != Some(&bot.id) || self.files.is_none() {
                    continue;
                }
                value["started"] = json!(
                    self.habits
                        .iter()
                        .any(|h| h.id.strip_prefix("card-") == Some(id.as_str()))
                );
            } else if value["type"] == "document"
                && let Some(document) = bot
                    .documents
                    .iter()
                    .find(|d| Some(d.id.as_str()) == value["documentId"].as_str())
            {
                value["title"] = json!(document.title);
                value["kind"] = json!(document.kind);
                value["summary"] = json!(document.summary);
            }
            let _ = chat.update(cx, |v, cx| {
                v.bot_patch_card(index, &id, generation, original, value, cx)
            });
        }
    }

    pub(super) fn hold_card(&mut self, session: i64, bot: &str, value: Value) -> Option<Value> {
        if self.running.contains_key(&session) {
            return Some(value);
        }
        if let Some(bot) = self.roster.get_mut(bot) {
            bot.pending_reports.push(format!("bot-card:{value}"));
        }
        None
    }

    pub(super) fn card_action(&mut self, bot: &str, value: &Value, cx: &mut Context<Self>) {
        if value["type"] != "choice" {
            self.set_workspace_context(Some(bot), cx);
            if let Some(handle) = self.parent_window {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                });
            }
        }
        match value["type"].as_str().unwrap_or_default() {
            "choice" => {
                if let Some(text) = value["text"].as_str()
                    && let Some(view) = self.chats.get(bot)
                {
                    view.update(cx, |v, cx| v.send_card_choice(text, cx));
                }
            }
            "document" => {
                if let Some(id) = value["documentId"].as_str() {
                    self.open_document_workspace_pane(id, cx);
                }
            }
            "habit" => {
                cx.emit(TabOpened(bot.into()));
                if value["started"] == true {
                    self.settings = Some(SettingsSection::Habits);
                    self.route = Some(Route::Habit(format!(
                        "card-{}",
                        value["id"].as_str().unwrap_or_default()
                    )));
                    cx.notify();
                    return;
                }
                let result = serde_json::from_value::<habits::Schedule>(value["schedule"].clone())
                    .map_err(|e| e.to_string())
                    .and_then(|schedule| {
                        Habit::new(
                            value["name"].as_str().unwrap_or_default().into(),
                            value["instructions"].as_str().unwrap_or_default().into(),
                            schedule,
                            vorkspace_core::time::now_ms(),
                        )
                    });
                match result {
                    Ok(mut habit) => {
                        habit.id = format!("card-{}", value["id"].as_str().unwrap_or_default());
                        let root = self.root.clone();
                        let id = bot.to_string();
                        self.file_work(
                            id.clone(),
                            move || {
                                habits::update(&root, &id, |all| {
                                    if !all.iter().any(|h| h.id == habit.id) {
                                        all.push(habit.clone());
                                    }
                                    Ok(())
                                })
                            },
                            cx,
                        );
                        self.settings = Some(SettingsSection::Habits);
                        self.route = None;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            _ => (),
        }
        cx.notify();
    }
}
