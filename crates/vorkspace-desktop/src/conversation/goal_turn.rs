//! Manual, single-turn reviews. Reuse the chat's normal dispatch and Stop
//! ownership, never its composer or live-input path.
use super::*;
use vorkspace_core::store::{BotGoalDispatch, is_bot_goal_message};

impl Conversation {
    pub(super) fn is_goal_turn(&self) -> bool {
        let Some(bot) = &self.settings.bot else {
            return false;
        };
        self.turn_message_id()
            .is_some_and(|id| is_bot_goal_message(id, &bot.id))
    }

    pub(crate) fn running_goal(&self, message: &str) -> Option<TurnToken> {
        let current = self.turn_message_id()?;
        (current == message && self.is_goal_turn())
            .then(|| self.decision_turn())
            .flatten()
    }

    /// End is durable. The previous window may have exited before its Stop
    /// reached the runner. Only stop the reattached turn we actually checked.
    pub(in crate::conversation) fn check_rejoined_goal(
        &self,
        bot: String,
        message: String,
        token: TurnToken,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let session = self.summary.id;
        let read = cx.background_executor().spawn(async move {
            locked(&store)?.cancelled_bot_goal_member(session, &bot, &message)
        });
        cx.spawn(async move |view, cx| match read.await {
            Ok(true) => {
                let _ = view.update(cx, |view, cx| view.stop_running_turn(&token, cx));
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("Could not check whether to stop the reconnected team review: {error}")
            }
        })
        .detach();
    }

    pub(crate) fn goal_ready(
        &self,
        bot_id: &str,
        project: &str,
        dispatch: &BotGoalDispatch,
        cx: &vorkui::App,
    ) -> Result<(), String> {
        self.execution_provider()?;
        let Some(bot) = self.settings.bot.as_ref() else {
            return Err("This conversation no longer belongs to a Bot.".into());
        };
        if self.summary.id != dispatch.session
            || bot.id != bot_id
            || !is_bot_goal_message(&dispatch.message_id, bot_id)
            || !bot.projects.iter().any(|p| {
                vorkspace_core::files::path_key(p) == vorkspace_core::files::path_key(project)
            })
        {
            return Err(
                "The Bot or shared folder changed. Check the review before sending.".into(),
            );
        }
        if self.turn_in_flight() || !turn_driver::available(&self.store, self.summary.id, cx) {
            return Err("Wait for this Bot’s current turn to finish.".into());
        }
        if !self.loaded || self.history_unloaded || self.history_loading() {
            return Err("The Bot’s chat is still opening.".into());
        }
        if self.unconfirmed_submission.is_some() || self.reviewing_submission {
            return Err("Check the previous message in this Bot’s chat first.".into());
        }
        if self.settings.usage_limit.is_some() {
            return Err("This Bot has reached its usage limit.".into());
        }
        if self.settings.pending_provider_switch.is_some()
            || self.settings.handoff.is_some()
            || self.settings.plan
        {
            return Err(
                "Finish the pending provider change or plan in this Bot’s chat first.".into(),
            );
        }
        if !self.composer_draft.ready_for_replacement()
            || self.attaching
            || !self.pending_attachments.is_empty()
            || !self.attachments.is_empty()
            || self.input.read(cx).is_composing()
            || !self.input.read(cx).content.is_empty()
            || self.completion.read(cx).has_selected_skills()
        {
            return Err("Finish the draft in this Bot’s chat before starting the review.".into());
        }
        Ok(())
    }

    pub(crate) fn start_goal_prompt(
        &mut self,
        bot: &str,
        assignment: &str,
        project: &str,
        dispatch: BotGoalDispatch,
        excerpts: Vec<(String, usize)>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.goal_ready(bot, assignment, &dispatch, cx)?;
        let source = PromptSource::Goal {
            message: dispatch.message_id,
            project: project.to_owned(),
            excerpts,
        };
        if self.launch_turn(dispatch.prompt, source, cx) {
            Ok(())
        } else {
            Err(self.status.clone())
        }
    }
}
