//! Provider identity is shared by discovery, persistence, pickers and transports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Codex,
    Claude,
    Omp,
    /// An invalid ID must never select another provider.
    Unsupported,
}
impl Kind {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Omp];
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Omp => "omp",
            Self::Unsupported => "unsupported",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Omp => "omp",
            Self::Unsupported => "Unavailable provider",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
    pub fn require(id: &str) -> Result<Self, String> {
        Self::parse(id).ok_or_else(|| format!("Unknown provider: {id}"))
    }
    pub fn from_id(id: &str) -> Self {
        Self::parse(id).unwrap_or(Self::Unsupported)
    }
    pub fn display_label(id: &str) -> &'static str {
        Self::from_id(id).label()
    }
    pub fn is_supported(self) -> bool {
        self != Self::Unsupported
    }
    /// The provider's own page on installing its CLI.
    pub fn install_guide(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some("https://learn.chatgpt.com/docs/codex/cli"),
            Self::Claude => Some("https://code.claude.com/docs/en/quickstart"),
            Self::Omp => Some("https://omp.sh/docs"),
            Self::Unsupported => None,
        }
    }
    pub fn login_hint(self) -> &'static str {
        match self {
            Self::Codex => "codex login",
            Self::Claude => "claude auth login",
            Self::Omp => "omp",
            Self::Unsupported => "a supported provider",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_provider_ids_never_resolve_to_a_real_cli() {
        assert_eq!(Kind::ALL.map(Kind::id), ["claude", "codex", "omp"]);
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.id()), Some(kind));
            assert_eq!(Kind::display_label(kind.id()), kind.label());
        }
        assert_eq!(Kind::parse("unknown"), None);
        assert_eq!(Kind::from_id("unknown"), Kind::Unsupported);
        assert!(!Kind::Unsupported.is_supported());
        assert_eq!(Kind::display_label("unknown"), "Unavailable provider");
    }
}
