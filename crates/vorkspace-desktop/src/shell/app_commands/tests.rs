use super::*;
use vorkspace_core::bot::Bot;
impl Shell {
    pub(in crate::shell) fn bind_test_bot(&mut self, caller: i64, cx: &mut Context<Self>) {
        self.bind_bot_project(
            caller,
            self.session_metadata(caller, cx).summary.cwd.clone(),
            cx,
        );
        let view = self.ensure_session(caller, cx).unwrap();
        self.bot_manager()
            .update(cx, |manager, cx| manager.bind_test_chat(caller, view, cx));
    }
    pub(in crate::shell) fn bind_bot_project(&self, caller: i64, project: String, cx: &mut App) {
        self.bot_manager().update(cx, |bots, _| {
            bots.roster.bots.push(Bot {
                id: format!("operator-{caller}"),
                name: "Operator fixture".into(),
                session_id: Some(caller),
                projects: vec![project],
                ..Default::default()
            });
        });
    }
}
