use super::*;

impl Shell {
    /// SQLite work is off the UI thread. Only a visible, unchanged Home
    /// selection may start a provider after a delayed review check.
    pub(super) fn goal_action<R: Send + 'static>(
        &mut self,
        work: impl FnOnce(&Store) -> Result<R, String> + Send + 'static,
        apply: impl FnOnce(&mut Shell, R, bool, &mut Window, &mut Context<Shell>) -> Result<(), String>
        + 'static,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.pages.home.goals;
        if state.busy || !self.pages.home.work.visible {
            return;
        }
        state.busy = true;
        state.error = None;
        if let Some(editor) = &state.editor {
            editor.set_busy(true, cx)
        }
        let selected = state.selected.clone();
        let revision = self.navigation_revision;
        let store = self.store.clone();
        let db = store.clone();
        let job = cx
            .background_executor()
            .spawn(async move { work(&*locked(&db)?) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                if !Arc::ptr_eq(&store, &shell.store) {
                    return;
                }
                let state = &mut shell.pages.home.goals;
                state.busy = false;
                if let Some(editor) = &state.editor {
                    editor.set_busy(false, cx)
                }
                let current = shell.pages.home.work.visible
                    && shell.navigation_revision == revision
                    && shell.workspace.active.is_none()
                    && shell.pages.settings.is_none()
                    && selected == state.selected;
                if let Err(message) =
                    result.and_then(|value| apply(shell, value, current, window, cx))
                {
                    shell.pages.home.goals.error = Some(message);
                }
                shell.refresh_home_goals(false, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn preview_all_reports(
        &mut self,
        id: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.pages.home.goals;
        let Some(view) = state.selected() else { return };
        if view.goal.id != id
            || state.busy
            || !state.can_preview_all(view)
            || members(&view.goal).any(|m| turn_driver::goal_run(&self.store, m, cx).is_some())
        {
            return;
        }
        let lead = view.goal.lead.bot_id.clone();
        self.pages.home.goals.share = view.goal.workers.iter().map(|m| m.bot_id.clone()).collect();
        self.preview_goal(&lead, window, cx);
    }

    pub(super) fn preview_goal(&mut self, bot: &str, window: &Window, cx: &mut Context<Self>) {
        self.preview_recipients(&[bot.to_owned()], window, cx);
    }

    pub(super) fn preview_recipients(
        &mut self,
        recipients: &[String],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.pages.home.goals;
        let Some(view) = state.selected() else { return };
        if state.busy
            || !view.available
            || view.goal.state != BotGoalState::Open
            || !(1..=3).contains(&recipients.len())
        {
            return;
        }
        let lead = recipients.contains(&view.goal.lead.bot_id);
        let mut excerpts = Vec::new();
        if lead {
            if recipients.len() != 1 || state.share.is_empty() {
                return;
            }
            for id in &state.share {
                if state.result(id).is_none() {
                    return;
                }
                excerpts.push((id.clone(), EXCERPT));
            }
        }
        let mut targets = Vec::new();
        for (index, bot) in recipients.iter().enumerate() {
            if recipients[..index].contains(bot) || !members(&view.goal).any(|m| &m.bot_id == bot) {
                return;
            }
            let Some(current) = self.home_bot(bot, cx) else {
                return;
            };
            targets.push((bot.clone(), current.projects.clone()));
        }
        let project = view.goal.project.clone();
        let id = view.goal.id.clone();
        let focused = window.focused(cx);
        let offset = self.pages.home.scroll.offset();
        self.pages.home.goals.preview = None;
        self.pages.home.goals.confirm_end = false;
        self.goal_action(
            move |store| {
                let mut reviews = Vec::new();
                for (bot, projects) in targets {
                    let dispatch = if lead {
                        store.bot_goal_lead_prompt(&id, &excerpts)?
                    } else {
                        store.bot_goal_worker_prompt(&id, &bot)?
                    };
                    // A single preview may represent more than one recipient
                    // only when the entire outgoing message is identical.
                    if reviews
                        .first()
                        .is_some_and(|first: &Review| first.dispatch.prompt != dispatch.prompt)
                    {
                        return Err(
                            "These Bots have different assignments. Preview each one separately."
                                .into(),
                        );
                    }
                    // Compare canonical paths away from the UI thread, retaining
                    // the original spelling for the live conversation check.
                    let assigned = projects
                        .into_iter()
                        .find(|path| {
                            std::fs::canonicalize(path)
                                .is_ok_and(|p| p == std::path::Path::new(&project))
                        })
                        .ok_or("Check folder access before sending.")?;
                    reviews.push(Review {
                        id: id.clone(),
                        project: project.clone(),
                        assigned,
                        bot,
                        excerpts: excerpts.clone(),
                        dispatch,
                    });
                }
                Ok(reviews)
            },
            move |shell, reviews, current, window, cx| {
                if current && reviews.iter().all(|review| shell.review_current(review)) {
                    if let Some(manager) = shell.bots.clone() {
                        manager.update(cx, |bots, cx| {
                            for review in &reviews {
                                bots.prepare_goal_chat(&review.bot, cx);
                            }
                        });
                    }
                    // Reveal the text without putting Enter on Send. Respect
                    // focus and scrolling that changed during the store read.
                    let focus = cx.focus_handle();
                    if window.focused(cx) == focused && shell.pages.home.scroll.offset() == offset {
                        window.focus(&focus, cx);
                    }
                    shell.pages.home.goals.preview_focus = Some(focus);
                    shell.pages.home.goals.preview = Some(reviews);
                }
                Ok(())
            },
            cx,
        );
    }

    fn review_current(&self, review: &Review) -> bool {
        let state = &self.pages.home.goals;
        state.selected().is_some_and(|v| {
            v.available
                && v.goal.state == BotGoalState::Open
                && v.goal.id == review.id
                && v.goal.project == review.project
                && members(&v.goal).any(|m| {
                    m.bot_id == review.bot
                        && m.session == review.dispatch.session
                        && m.message_id == review.dispatch.message_id
                })
                && (v.goal.lead.bot_id != review.bot
                    || review
                        .excerpts
                        .iter()
                        .map(|(id, _)| id)
                        .eq(state.share.iter()))
        })
    }

    pub(super) fn review_chat(
        &self,
        review: &Review,
        cx: &App,
    ) -> Result<Entity<Conversation>, String> {
        if !self.review_current(review) {
            return Err("The goal changed. Preview the assignment again.".into());
        }
        let chat = self
            .notification_chat(review.dispatch.session, cx)
            .ok_or("Opening the Bot’s chat…")?;
        chat.read(cx)
            .goal_ready(&review.bot, &review.assigned, &review.dispatch, cx)?;
        Ok(chat)
    }

    pub(super) fn send_goal(&mut self, reviews: &[Review], cx: &mut Context<Self>) {
        let state = &self.pages.home.goals;
        if state.busy || reviews.is_empty() || state.preview.as_deref() != Some(reviews) {
            return;
        }
        let mut original = Vec::with_capacity(reviews.len());
        for review in reviews {
            let chat = match self.review_chat(review, cx) {
                Ok(chat) => chat,
                Err(error) => {
                    self.pages.home.goals.error = Some(error);
                    cx.notify();
                    return;
                }
            };
            let view = chat.read(cx);
            original.push((
                chat.clone(),
                view.settings.revision,
                view.summary.provider.clone(),
                view.bot_model(),
                view.submission_generation,
            ));
        }
        let reviews = reviews.to_vec();
        self.goal_action(
            move |store| {
                for review in &reviews {
                    let current = if !review.excerpts.is_empty() {
                        store.bot_goal_lead_prompt(&review.id, &review.excerpts)?
                    } else {
                        store.bot_goal_worker_prompt(&review.id, &review.bot)?
                    };
                    if current != review.dispatch {
                        return Err("The assignment changed. Preview it again.".into());
                    }
                }
                Ok(reviews)
            },
            move |shell, reviews, current, _, cx| {
                if !current || shell.pages.home.goals.preview.as_ref() != Some(&reviews) {
                    return Err(
                        "You left this review before the check finished. Nothing was sent.".into(),
                    );
                }
                // Validate every recipient before starting the first turn.
                // The provider processes still have independent lifecycles.
                for (review,(chat,revision,provider,model,turn)) in reviews.iter().zip(&original) {
                    let now = shell.review_chat(review, cx)?;
                    let actual = now.read(cx);
                    if &now != chat
                        || actual.settings.revision != *revision
                        || actual.summary.provider != *provider
                        || actual.bot_model() != *model
                        || actual.submission_generation != *turn
                    {
                        shell.pages.home.goals.preview = None;
                        return Err("A Bot’s chat changed. Preview the assignment again.".into());
                    }
                }
                shell.pages.home.goals.preview = None;
                let count = reviews.len();
                for (index, (review, (chat, ..))) in reviews.into_iter().zip(original).enumerate() {
                    let result = chat.update(cx, |view, cx| {
                        view.start_goal_prompt(
                            &review.bot,
                            &review.assigned,
                            &review.project,
                            review.dispatch,
                            review.excerpts,
                            cx,
                        )
                    });
                    if let Err(error) = result {
                        if index == 0 {
                            return Err(error);
                        }
                        return Err(format!("Started {index} of {count} turns. Check each Bot before continuing. {error}"));
                    }
                }
                Ok(())
            },
            cx,
        );
    }

    pub(super) fn toggle_excerpt(&mut self, id: &str, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.goals;
        let Some(goal) = state.selected() else { return };
        if state.busy
            || !goal.available
            || goal.goal.state != BotGoalState::Open
            || state.result(id).is_none()
            || !goal.goal.workers.iter().any(|m| m.bot_id == id)
        {
            return;
        }
        state.preview = None;
        state.error = None;
        if let Some(index) = state.share.iter().position(|bot| bot == id) {
            state.share.remove(index);
        } else {
            state.share.push(id.to_owned());
        }
        cx.notify();
    }

    pub(super) fn stop_goal_member(
        &self,
        member: &BotGoalMember,
        run: &str,
        cx: &mut Context<Self>,
    ) {
        turn_driver::stop_goal_run(&self.store, member, run, cx);
    }

    pub(super) fn finish_goal(&mut self, id: &str, cancel: bool, cx: &mut Context<Self>) {
        let state = &self.pages.home.goals;
        let Some(view) = state.selected() else { return };
        if view.goal.id != id || view.goal.state != BotGoalState::Open || state.busy {
            return;
        }
        if cancel && !state.confirm_end {
            self.pages.home.goals.preview = None;
            self.pages.home.goals.confirm_end = true;
            cx.notify();
            return;
        }
        if !cancel && state.result(&view.goal.lead.bot_id).is_none() {
            return;
        }
        let mut stop = Vec::new();
        for member in members(&view.goal) {
            if let Some(run) = turn_driver::goal_run(&self.store, member, cx) {
                if !cancel {
                    return;
                }
                stop.push((member.clone(), run));
            }
        }
        let id = id.to_owned();
        self.goal_action(
            move |store| {
                if cancel {
                    store.cancel_bot_goal(&id)
                } else {
                    store.close_bot_goal(&id)
                }
            },
            move |shell, (), _, _, cx| {
                for (member, run) in stop {
                    shell.stop_goal_member(&member, &run, cx)
                }
                shell.pages.home.goals.confirm_end = false;
                shell.pages.home.goals.preview = None;
                Ok(())
            },
            cx,
        );
    }
}
