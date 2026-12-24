//! Rebuild the Bot-side view of turns that survived a desktop restart.
use super::*;
use crate::conversation::turn_driver;

impl Bots {
    pub(super) fn restore_active(&mut self, cx: &mut Context<Self>) {
        let mut habits = Vec::new();
        for run in turn_driver::active(cx) {
            let Some(bot) = run.bot.and_then(|id| self.roster.get(&id)) else {
                continue;
            };
            if let Some(key) = run.habit_run_id {
                if bot.habit_sessions.contains(&run.session)
                    && let Some((habit, launched)) =
                        habits::submission_occurrence(run.session, &key)
                {
                    habits.push((bot.id.clone(), habit.to_owned(), launched, run.session));
                }
            } else if bot.session_id == Some(run.session) {
                let id = bot.id.clone();
                self.ensure_chat(&id, cx);
            }
        }
        if habits.is_empty() {
            return;
        }

        self.scheduler.busy = true;
        let store = self.store.clone();
        let read = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            habits
                .into_iter()
                .map(|(bot, habit, launched, session)| {
                    Ok((bot, habit, launched, db.session(session)?))
                })
                .collect::<Result<Vec<_>, String>>()
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                this.scheduler.busy = false;
                match result {
                    Ok(restored) => {
                        for (bot, habit, launched, summary) in restored {
                            if let Some(summary) = summary {
                                this.restore_habit(summary, bot, habit, launched, cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.error =
                            Some(format!("Could not restore a habit conversation · {error}"));
                    }
                }
                this.changed(cx);
            });
        })
        .detach();
    }

    fn restore_habit(
        &mut self,
        summary: Session,
        bot: String,
        habit: String,
        launched: u64,
        cx: &mut Context<Self>,
    ) {
        let session = summary.id;
        let Some(owner) = self
            .habit_bot(&bot, cx)
            .filter(|bot| bot.habit_sessions.contains(&session))
        else {
            return;
        };
        let view = cx.new_entity(|cx| Conversation::new(summary, self.store.clone(), cx));
        self.attach_habit(&view, bot, habit, launched, cx);
        let attach = cx.observe(&view, move |this, view, cx| {
            if view.read(cx).bot_history_loading() {
                return;
            }
            let Some(run) = this.scheduler.running.get_mut(&session) else {
                return;
            };
            if run.reattach.take().is_none() {
                return;
            }
            // The reopened UI gets its own approval and execution deadlines.
            run.started = vorkspace_core::time::now_ms();
            if !view.update(cx, |view, cx| view.reattach_turn(cx)) {
                this.scheduler.running.remove(&session);
                this.recheck_habits(cx);
            }
            this.changed(cx);
        });
        self.scheduler
            .running
            .get_mut(&session)
            .expect("tracked habit")
            .reattach = Some(attach);
        view.update(cx, |view, cx| {
            view.configure_bot(&owner, self.root.clone(), cx);
            view.load(cx);
        });
    }
}
