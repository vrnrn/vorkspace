//! Shared, side-effect-free notification delivery policy. The host owns OS
//! permission requests, dispatch, settings persistence, and opening sessions.

use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Permission {
    Prompt,
    Granted,
    Denied,
    Unsupported,
}

pub fn should_notify(
    enabled: bool,
    permission: Permission,
    window_focused: bool,
    session_visible: bool,
) -> bool {
    enabled
        && !(window_focused && session_visible)
        && matches!(permission, Permission::Prompt | Permission::Granted)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target(pub i64);

impl Target {
    /// Sequence prevents replacement of an earlier banner for this session.
    pub fn tag(self, sequence: u64) -> String {
        format!("vorkspace-session:{}:{sequence}", self.0)
    }

    pub fn from_tag(tag: &str) -> Option<Self> {
        let (id, sequence) = tag.strip_prefix("vorkspace-session:")?.split_once(':')?;
        sequence.parse::<u64>().ok()?;
        Some(Self(id.parse().ok()?))
    }
}

/// Count sessions that need input, never individual requests. The badge is
/// independent of notification preferences and visible sessions.
pub fn dock_badge_count(sessions: impl IntoIterator<Item = (i64, bool)>) -> usize {
    sessions
        .into_iter()
        .filter_map(|(id, needs_input)| needs_input.then_some(id))
        .collect::<HashSet<_>>()
        .len()
}
