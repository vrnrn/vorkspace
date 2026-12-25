use super::*;
use serde_json::Value;
use vorkspace_core::store::CardDelivery;

impl Bots {
    pub(super) fn sync_habit_labels(
        &mut self,
        id: &str,
        ids: HashSet<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.scheduler.started_cards.get(id) == Some(&ids) {
            return false;
        }
        self.scheduler.started_cards.insert(id.to_owned(), ids);
        self.update_habit_labels(id, cx);
        true
    }

    pub(super) fn update_habit_labels(&self, id: &str, cx: &mut Context<Self>) {
        let (Some(chat), Some(ids)) = (self.chats.get(id), self.scheduler.started_cards.get(id))
        else {
            return;
        };
        let transcript = chat.read(cx).transcript.clone();
        transcript.update(cx, |view, cx| {
            if view.card_labels.habits.as_ref() != Some(ids) {
                view.card_labels.habits = Some(ids.clone());
                cx.notify();
            }
        });
    }

    pub(super) fn open_report_chats(&mut self, cx: &mut Context<Self>) {
        let pending = &self.shared_roster.read(cx).catalog.pending_cards;
        let ids = self
            .roster
            .bots
            .iter()
            .filter(|bot| bot.session_id.is_some_and(|id| pending.contains(&id)))
            .map(|bot| bot.id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.ensure_chat(&id, cx);
            self.publish_reports(&id, cx);
        }
    }

    /// Card delivery uses the durable tail. A paged conversation need not
    /// hydrate its entire history to append a result.
    pub(super) fn publish_reports(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(view) = self.chats.get(id) else {
            return;
        };
        let session = view.read(cx).summary.id;
        let shared = self.shared_roster.read(cx);
        if !shared.catalog.pending_cards.contains(&session)
            || self.failed_reports.contains(id)
            || shared
                .committed()
                .and_then(|roster| roster.get(id))
                .and_then(|bot| bot.session_id)
                != Some(session)
            || !view.read(cx).can_receive_cards(cx)
        {
            return;
        }
        let owner = id.to_owned();
        let posted = self.shared_roster.update(cx, |shared, cx| {
            shared.post_cards(owner.clone(), session, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = posted
                .recv()
                .await
                .unwrap_or_else(|_| Err("Card delivery was interrupted".into()));
            let _ = this.update(cx, |this, cx| {
                if this.roster.get(&owner).and_then(|bot| bot.session_id) != Some(session) {
                    return;
                }
                match result {
                    Ok(CardDelivery::Posted(cards)) => {
                        let applied = this.chats.get(&owner).is_some_and(|view| {
                            view.update(cx, |chat, cx| {
                                chat.summary.id == session && chat.apply_cards(cards, cx)
                            })
                        });
                        if !applied {
                            this.refresh_report_chat(&owner, cx);
                        }
                    }
                    Ok(CardDelivery::Current) => this.refresh_report_chat(&owner, cx),
                    Ok(CardDelivery::WaitingForTurn) | Err(_) => {
                        this.shared_roster.update(cx, |shared, _| {
                            shared.catalog.pending_cards.insert(session);
                        });
                        if let Err(error) = result {
                            this.failed_reports.insert(owner);
                            this.error = Some(error);
                            cx.notify();
                        } else {
                            this.scheduler.retry_cards(cx);
                        }
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn refresh_report_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ensure_chat(id, cx);
        let Some(view) = self.chats.get(id) else {
            return;
        };
        if !view.read(cx).bot_settled() {
            self.report_reloads.insert(id.into());
            return;
        }
        view.update(cx, |view, cx| {
            if view.needs_history_restore() {
                view.load_complete(cx);
            } else {
                view.refresh_if_stale(cx);
            }
        });
    }

    pub(super) fn card_action(&mut self, bot: &str, value: &Value, cx: &mut Context<Self>) {
        if value["type"] == "task" {
            return self.show_task(value, cx);
        }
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
