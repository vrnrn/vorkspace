//! Composer settings and approval decisions shared by the native view and transports.
pub mod usage;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccessMode {
    ReadOnly,
    #[default]
    Supervised,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}
impl AccessMode {
    pub fn for_provider(self, provider: crate::kind::Kind) -> Self {
        match (provider, self) {
            // omp does not have an AI reviewer. Its automatic write tier
            // grants more than file edits, so ask for each write instead.
            (crate::kind::Kind::Omp, Self::Auto | Self::AutoAcceptEdits) => Self::Supervised,
            _ => self,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Supervised => "supervised",
            Self::AutoAcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Supervised => "Supervised",
            Self::AutoAcceptEdits => "Auto-accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }
    pub fn from_id(id: &str) -> Self {
        match id {
            "read-only" => Self::ReadOnly,
            "auto-accept-edits" => Self::AutoAcceptEdits,
            "auto" => Self::Auto,
            "full-access" => Self::FullAccess,
            _ => Self::Supervised,
        }
    }
    /// Auto and Auto-accept edits delegate approval to different parties.
    pub fn permits(self, requested: Self) -> bool {
        self == requested
            || requested == Self::ReadOnly
            || self == Self::FullAccess
            || (requested == Self::Supervised && self != Self::ReadOnly)
    }

    /// Codex's approval and sandbox settings for this access mode.
    pub(crate) fn codex(self) -> (Value, &'static str, Value, &'static str) {
        match self {
            Self::ReadOnly => (
                json!("never"),
                "read-only",
                json!({"type":"readOnly"}),
                "user",
            ),
            Self::Supervised => (
                json!("untrusted"),
                "read-only",
                json!({"type":"readOnly"}),
                "user",
            ),
            Self::AutoAcceptEdits => (
                json!("on-request"),
                "workspace-write",
                json!({"type":"workspaceWrite"}),
                "user",
            ),
            Self::Auto => (
                json!("on-request"),
                "workspace-write",
                json!({"type":"workspaceWrite"}),
                "auto_review",
            ),
            Self::FullAccess => (
                json!("on-request"),
                "danger-full-access",
                json!({"type":"dangerFullAccess"}),
                "user",
            ),
        }
    }
    pub(crate) fn claude(self) -> &'static str {
        match self {
            Self::ReadOnly => "plan",
            Self::Supervised => "default",
            Self::AutoAcceptEdits => "acceptEdits",
            Self::Auto => "auto",
            Self::FullAccess => "bypassPermissions",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub usage_limit: Option<crate::limit::Limit>,
    /// Immutable identity captured for this newly submitted turn.
    #[serde(skip)]
    pub turn_model: Option<TurnInfo>,
    /// Stable native UUID supplied before a Claude Bot prompt is dispatched.
    #[serde(skip)]
    pub native_prompt_id: Option<String>,
    #[serde(skip)]
    pub disable_claude_hooks: bool,
    /// Trusted, per-turn instructions kept separate from a leading slash command.
    #[serde(skip)]
    pub claude_command_context: Option<String>,
    #[serde(skip)]
    pub environment: std::collections::HashMap<String, String>,
    #[serde(skip)]
    pub bot: Option<BotContext>,
    /// Re-derived at launch from saved workspace settings. A session, UI
    /// snapshot, or provider cannot persist its own grants.
    #[serde(skip)]
    pub filesystem_roots: Option<Vec<String>>,
    /// A scheduled occurrence has one durable provider admission.
    #[serde(skip)]
    pub habit_run_id: Option<String>,
    #[serde(skip)]
    pub internal_message: bool,
    #[serde(skip)]
    pub peer_hop: u8,
    #[serde(skip)]
    pub attachments: Vec<std::path::PathBuf>,
    /// Skills explicitly selected for this prompt, with paths from Codex.
    #[serde(skip)]
    pub codex_skills: Vec<(String, String)>,
    /// Number of app-prepended bytes in this one prepared provider request.
    /// The runner measures this from its actual input. Never infer it from text.
    #[serde(skip)]
    pub codex_context_bytes: usize,
    /// Only an explicit project-composer command opens Codex's review mode.
    #[serde(skip)]
    pub codex_review: bool,
    pub revision: u64,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: AccessMode,
    pub fast: bool,
    pub service_tier: Option<String>,
    pub thinking: Option<bool>,
    /// Claude's extended context window.
    pub long_context: Option<bool>,
    pub plan: bool,
    pub handoff: Option<Handoff>,
    pub pending_provider_switch: Option<ProviderSwitch>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSwitch {
    pub from: String,
    pub cwd: String,
    pub model: Option<String>,
    pub long_context: Option<bool>,
    pub effort: Option<String>,
    pub fast: bool,
    pub service_tier: Option<String>,
    pub thinking: Option<bool>,
    pub provider_id: Option<String>,
}

/// Configuration learned from the running provider, separate from the user's next choice.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConfigurationPatch {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: Option<bool>,
}

impl ConfigurationPatch {
    pub fn merge(&mut self, next: Self) {
        if next.model.is_some() {
            self.model = next.model;
        }
        if next.effort.is_some() {
            self.effort = next.effort;
        }
        if next.fast.is_some() {
            self.fast = next.fast;
        }
    }

    pub fn apply(&self, settings: &mut Settings) {
        self.apply_fields(
            &mut settings.model,
            &mut settings.effort,
            &mut settings.fast,
        );
    }

    pub fn apply_to_switch(&self, pending: &mut ProviderSwitch) {
        self.apply_fields(&mut pending.model, &mut pending.effort, &mut pending.fast);
    }

    fn apply_fields(
        &self,
        model: &mut Option<String>,
        effort: &mut Option<String>,
        fast: &mut bool,
    ) {
        if let Some(next) = &self.model {
            *model = Some(next.clone());
        }
        if let Some(next) = &self.effort {
            *effort = Some(next.clone());
        }
        if let Some(next) = self.fast {
            *fast = next;
        }
    }
}
/// The Bot identity and file locations needed to launch a provider turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotContext {
    pub id: String,
    pub name: String,
    /// App-selected coordination guidance, never an access grant.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub main_bot: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub specialty: String,
    /// The name in Settings → Profile, or empty. Taken afresh for every turn.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_name: String,
    /// Shared folders, ordered by default working directory.
    pub projects: Vec<String>,
    /// Used only if SOUL.md has not been created yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_soul: Option<String>,
    pub root: std::path::PathBuf,
    pub executable: std::path::PathBuf,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnInfo {
    pub provider_turn_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub model_id: Option<String>,
    pub duration_ms: Option<u64>,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_breakdown: Option<Box<crate::context::Breakdown>>,
    pub metrics: Option<TurnMetrics>,
    /// Separate requests for tiered rates, or separate models for a multi-model result.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub billing: Vec<usage::Meter>,
    /// Contents produced by this occurrence, captured before its receipt settles.
    /// Only the digest, length and observation time leave the runner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub habit_output: Option<Box<crate::files::FileSnapshot>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub from: String,
    pub brief: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TurnMetrics {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_percent: Option<f64>,
}
impl TurnMetrics {
    pub fn reported(self) -> bool {
        self.input_tokens > 0
            || self.output_tokens > 0
            || self.cache_read_tokens > 0
            || self.cache_write_tokens > 0
            || self.cache_hit_percent.is_some()
    }
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub can_remember: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LiveInput {
    pub id: String,
    pub text: String,
    pub attachments: Vec<std::path::PathBuf>,
    pub internal: bool,
    pub peer_hop: u8,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Decision {
    Send(LiveInput),
    Allow,
    Session,
    Deny,
    Answer(Vec<Vec<String>>),
    KeepOpen,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QuestionItem {
    pub id: String,
    pub prompt: String,
    pub multiple: bool,
    pub allow_custom: bool,
    pub options: Vec<QuestionOption>,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Question {
    pub id: String,
    pub title: String,
    pub items: Vec<QuestionItem>,
    pub auto_resolve_at: Option<u64>,
}
impl Question {
    pub const DEFAULT_TITLE: &'static str = "The agent has a question";
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Control {
    pub id: String,
    pub decision: Decision,
}
