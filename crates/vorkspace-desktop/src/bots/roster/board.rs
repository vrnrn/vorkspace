//! Compare the parts of a roster publication that can affect the stored
//! board. Reading a chat, editing a profile or saving a document needs no
//! new database snapshot. Names and avatars come from the live roster.
use super::{Change, Roster};
use vorkspace_core::bot::{AskState, BotTask, PeerAsk, TaskOutcome};

fn session(task: &BotTask) -> Option<(i64, &str, bool, Option<TaskOutcome>)> {
    Some((
        task.session,
        task.ticket.as_deref()?,
        task.queued_prompt.is_some(),
        task.result.as_ref().map(|result| result.outcome),
    ))
}

fn request(ask: &PeerAsk) -> Option<(&str, &str, AskState, Option<&str>)> {
    Some((
        &ask.id,
        ask.ticket.as_deref()?,
        ask.state,
        ask.answer.as_deref(),
    ))
}

pub(super) fn changed(previous: Option<&Roster>, current: &Roster, change: &Change) -> bool {
    match change {
        // Question open, reply and dismissal already emit WorkChanged.
        Change::Question { .. } => return false,
        // Another process can update a ticket without changing its roster.
        Change::Reload(_) => return true,
        _ => {}
    }
    let Some(previous) = previous else {
        return true;
    };
    previous.bots.len() != current.bots.len()
        || current.bots.iter().any(|bot| {
            let Some(old) = previous.get(&bot.id) else {
                return true;
            };
            old.session_id != bot.session_id
                || old
                    .tasks
                    .iter()
                    .filter_map(session)
                    .ne(bot.tasks.iter().filter_map(session))
                || old
                    .asks
                    .iter()
                    .filter_map(request)
                    .ne(bot.asks.iter().filter_map(request))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vorkspace_core::bot::Bot;

    #[test]
    fn only_changes_to_the_stored_work_projection_request_another_read() {
        let mut roster = Roster::default();
        let task: BotTask = serde_json::from_value(json!({
            "session":2, "ticket":"T-2", "title":"Test offline saves", "startedAt":1,
            "queuedPrompt":"Run the tests"
        }))
        .unwrap();
        let request: PeerAsk = serde_json::from_value(json!({
            "id":"r1","from":"Chief","hop":1,"state":"new","ticket":"T-2"
        }))
        .unwrap();
        roster.bots.push(Bot {
            session_id: Some(1),
            tasks: vec![task],
            asks: vec![request],
            ..Bot::default()
        });
        let mut next = roster.clone();
        next.bots[0].seen_rows += 1;
        next.bots[0].name = "River".into();
        next.bots[0].projects.push("/work".into());
        assert!(!changed(Some(&roster), &next, &Change::Roster));
        assert!(!changed(
            Some(&roster),
            &next,
            &Change::Execution(Default::default())
        ));
        assert!(changed(
            Some(&roster),
            &next,
            &Change::Reload(Box::default())
        ));
        for update in [
            |bot: &mut Bot| bot.tasks[0].queued_prompt = None,
            |bot: &mut Bot| bot.tasks.clear(),
            |bot: &mut Bot| bot.session_id = None,
            |bot: &mut Bot| bot.asks[0].state = AskState::Delegated,
            |bot: &mut Bot| bot.asks[0].answer = Some("Passed".into()),
        ] {
            let mut latest = next.clone();
            update(&mut latest.bots[0]);
            assert!(changed(Some(&next), &latest, &Change::Roster));
        }
        next.bots.clear();
        assert!(changed(Some(&roster), &next, &Change::Roster));
    }
}
