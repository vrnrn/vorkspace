use super::*;
use crate::conversation::{StartInFolder, folder_starter};

struct AttachedChat {
    view: Entity<Conversation>,
    _subscriptions: Vec<Subscription>,
}

/// A chat's observer lifetime follows its attachment, including when another
/// pane still holds the old view after reset, replacement, or retirement.
#[derive(Default)]
pub(super) struct Chats(HashMap<String, AttachedChat>);

impl Chats {
    pub(super) fn get(&self, id: &str) -> Option<&Entity<Conversation>> {
        self.0.get(id).map(|chat| &chat.view)
    }

    pub(super) fn contains_key(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Entity<Conversation>> {
        self.0.values().map(|chat| &chat.view)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&String, &Entity<Conversation>)> {
        self.0.iter().map(|(id, chat)| (id, &chat.view))
    }

    pub(super) fn remove(&mut self, id: &str) -> Option<Entity<Conversation>> {
        self.0.remove(id).map(|chat| chat.view)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

impl std::ops::Index<&str> for Chats {
    type Output = Entity<Conversation>;

    fn index(&self, id: &str) -> &Self::Output {
        &self.0[id].view
    }
}

impl Bots {
    pub(super) fn attach_chat(
        &mut self,
        id: String,
        view: Entity<Conversation>,
        cx: &mut Context<Self>,
    ) {
        self.apply_chat_visibility(&id, &view, cx);
        let decisions = decisions::Requests::attach(&id, &view, self.shared_roster.clone(), cx);
        view.update(cx, |chat, cx| chat.set_bot_requests(decisions.into(), cx));
        let roster = self.shared_roster.clone();
        let owner = id.clone();
        let tasks = roster.clone();
        let transcript = view.read(cx).transcript.clone();
        transcript.update(cx, |view, _| {
            view.card_labels.task = Some(Box::new(move |session, cx| {
                tasks.read(cx).task_look(session)
            }));
            view.card_labels.document = Some(Box::new(move |document, cx| {
                roster
                    .read(cx)
                    .catalog
                    .documents
                    .get(&owner)?
                    .iter()
                    .find(|doc| doc.id == document)
            }));
        });
        let subscriptions = Self::observe_chat(&id, &view, cx);
        self.chats.0.insert(
            id.clone(),
            AttachedChat {
                view,
                _subscriptions: subscriptions,
            },
        );
        self.update_habit_labels(&id, cx);
    }

    fn pick_starter_folder(&self, chat: WeakEntity<Conversation>, cx: &mut Context<Self>) {
        let picker = crate::settings::prompt_for_folders(cx);
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(paths) => this.start_in_folder(chat, paths, cx),
                Err(_) => this.finish_folder_starter(chat, None, cx),
            });
        })
        .detach();
    }

    /// Share the folders, then offer the first one to Chief in the message box.
    pub(crate) fn start_in_folder(
        &self,
        chat: WeakEntity<Conversation>,
        folders: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = folders.first() else {
            return;
        };
        let team = chat
            .upgrade()
            .and_then(|chat| {
                chat.read(cx)
                    .settings
                    .bot
                    .as_ref()
                    .map(|bot| bot.id.clone())
            })
            .and_then(|bot| self.roster.team_id(&bot).map(str::to_owned));
        let text = folder_starter(&crate::workspace::project_name(&first.to_string_lossy()));
        let saved = self.shared_roster.update(cx, |roster, cx| {
            roster.update_filesystem(team, folders, None, cx)
        });
        cx.spawn(async move |this, cx| {
            let prompt = matches!(saved.recv().await, Ok(Ok(()))).then_some(text);
            let _ = this.update(cx, |this, cx| this.finish_folder_starter(chat, prompt, cx));
        })
        .detach();
    }

    fn finish_folder_starter(
        &self,
        chat: WeakEntity<Conversation>,
        prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        // A split pane can retain a chat that has since been reset.
        if let Some(view) = self.chats.values().find(|view| view.downgrade() == chat) {
            view.update(cx, |chat, cx| chat.finish_folder_starter(prompt, cx));
        }
    }

    fn observe_chat(
        id: &str,
        view: &Entity<Conversation>,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(view, |this, view, _: &StartInFolder, cx| {
            this.pick_starter_folder(view.downgrade(), cx)
        }));
        let source = id.to_owned();
        subscriptions.push(
            cx.subscribe(view, move |this, _, event: &SessionChanged, cx| {
                this.chat_changed(&source, event, cx);
            }),
        );
        let source = id.to_owned();
        let mut status = view.read(cx).bot_status_label();
        let session = view.read(cx).summary.id;
        let mut restore = crate::conversation::turn_driver::active(cx)
            .into_iter()
            .any(|run| {
                run.session == session
                    && run.bot.as_deref() == Some(id)
                    && run.habit_run_id.is_none()
            });
        subscriptions.push(cx.observe(view, move |this, view, cx| {
            if restore && !view.read(cx).bot_history_loading() {
                restore = false;
                view.update(cx, |view, cx| {
                    view.reattach_turn(cx);
                });
            }
            let next = view.read(cx).bot_status_label();
            if status != next || (this.settings.is_some() && this.active.as_ref() == Some(&source))
            {
                cx.notify();
            }
            status = next;
            if this
                .shared_roster
                .read(cx)
                .catalog
                .pending_cards
                .contains(&session)
            {
                this.publish_reports(&source, cx);
            }
        }));
        let transcript = view.read(cx).transcript.clone();
        let target = view.entity_id();
        let source = id.to_owned();
        subscriptions.push(cx.subscribe(
            &transcript,
            move |_, _, event: &crate::transcript::QuoteBotResponse, cx| {
                let owner = cx.weak_entity();
                let source = source.clone();
                let text = event.text.clone();
                let handle = event.window;
                cx.defer(move |cx| {
                    let Some(view) = owner
                        .upgrade()
                        .and_then(|owner| owner.read(cx).chats.get(&source).cloned())
                        .filter(|view| view.entity_id() == target)
                    else {
                        return;
                    };
                    let _ = handle.update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| v.bot_quote(&text, window, cx))
                    });
                });
            },
        ));
        let source = id.to_owned();
        subscriptions.push(cx.subscribe(
            &transcript,
            move |this, _, event: &crate::transcript::bot_cards::CardAction, cx| {
                this.card_action(&source, &event.0, cx)
            },
        ));
        subscriptions
    }
}
