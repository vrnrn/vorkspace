//! Short previews for the session events written by Store::sync_session.
//! The ticket's stored text and the conversation itself stay intact.
use crate::markdown::report_preview;
use vorkspace_core::work::Entry;

pub(super) struct Note {
    pub formatted: Option<crate::markdown::Note>,
    pub preview: Option<String>,
    pub expanded: bool,
}

impl Note {
    pub fn prepare(entry: &Entry) -> Option<Self> {
        if session_event(entry, None).is_some() {
            return None;
        }
        let formatted = crate::markdown::Note::prepare(&entry.text);
        let preview = entry.long_report().then(|| {
            report_preview(&entry.text, 240)
                .unwrap_or_else(|| vorkspace_core::response::clip_body(&entry.text))
        });
        (formatted.is_some() || preview.is_some()).then_some(Self {
            formatted,
            preview,
            expanded: false,
        })
    }
}

pub(super) struct Event<'a> {
    pub state: &'a str,
    pub title: &'a str,
    pub preview: Option<String>,
}

/// Human notes, Bot updates and questions remain full-length, including
/// entries with a link back to a primary conversation.
pub(super) fn session_event<'a>(entry: &'a Entry, newer: Option<&Entry>) -> Option<Event<'a>> {
    entry.session?;
    let (header, result) = entry.text.split_once('\n').unwrap_or((&entry.text, ""));
    let (state, title) = header.split_once(" · ")?;
    let preview = match state {
        "Queued" | "Running" | "Removed" if result.is_empty() => None,
        "Completed" | "Stopped" | "Failed" => report_preview(result, 150).filter(|text| {
            !text.eq_ignore_ascii_case(title)
                && !newer.is_some_and(|note| note.session.is_none() && note.text.contains(text))
        }),
        _ => return None,
    };
    Some(Event {
        state,
        title,
        preview,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_notes_and_questions_survive_and_repeated_summaries_appear_once() {
        let row = |session, text: &str| Entry {
            session,
            report_from: None,
            text: text.into(),
            at: 5,
            actor: "chief".into(),
        };
        let note = row(
            None,
            "In review → Done · All 32 tests passed.\nOne browser check remains.",
        );
        let report = row(
            Some(4),
            "Completed · Review the queue\nAll 32 tests passed.\nDetails follow.",
        );
        let event = session_event(&report, Some(&note)).unwrap();
        assert_eq!(event.title, "Review the queue");
        assert_eq!(event.preview, None);
        assert_eq!(
            session_event(&report, None).unwrap().preview.as_deref(),
            Some("All 32 tests passed.")
        );
        assert!(session_event(&note, None).is_none());
        assert!(session_event(&row(None, &report.text), None).is_none());
        assert!(session_event(&row(Some(5), "Needs input · Keep the old index?"), None).is_none());
        let retry = row(Some(4), "Failed · Start server\nThe port is busy.");
        assert_eq!(
            session_event(&retry, None).unwrap().preview.as_deref(),
            Some("The port is busy.")
        );
    }
}
