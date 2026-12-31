use super::*;

/// Forward request-level changes even when the attention boolean is unchanged.
pub(crate) struct NotificationChanged(pub i64);
impl EventEmitter<NotificationChanged> for Bots {}

/// Only a Bot reply eligible for a completion notice reaches the shell.
pub(crate) struct NotificationFinished {
    pub summary: Session,
    pub body: String,
    /// Why the turn failed, when it did.
    pub failure: Option<String>,
}
impl EventEmitter<NotificationFinished> for Bots {}

impl Bots {
    pub(crate) fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        for id in std::mem::take(&mut self.failed_reports) {
            self.publish_reports(&id, cx);
        }
        cx.notify();
    }

    pub(crate) fn all_notification_chats(&self, cx: &App) -> Vec<Entity<Conversation>> {
        let mut seen = HashSet::new();
        self.chats
            .values()
            .chain(self.scheduler.running.values().map(|run| &run.view))
            .filter(|view| seen.insert(view.read(cx).summary.id))
            .cloned()
            .collect()
    }
    pub(crate) fn notification_entity(&self, id: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.chats
            .values()
            .chain(self.scheduler.running.values().map(|run| &run.view))
            .find(|view| view.read(cx).summary.id == id)
            .cloned()
    }
    /// Main Bot chats stay in their workspace. A habit run has no dedicated
    /// Bot-chat surface: return false so the host opens that exact session.
    pub(crate) fn open_notification_session(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bot) = self.roster.of_session(id).map(|bot| bot.id.clone()) else {
            return false;
        };
        self.settings = None;
        self.route = None;
        self.open(&bot, window, cx);
        true
    }
}
