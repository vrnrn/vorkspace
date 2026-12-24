//! App-wide preferences the Settings pages edit, with their defaults.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    // General
    pub sounds: bool,
    pub notifications: bool,
    pub project_notifications: serde_json::Value,
    pub file_word_wrap: bool,
    pub file_view_mode: String,
    pub working_agents: bool,
    // Appearance
    pub sidebar_opacity: u32,
    pub sidebar_blur: u32,
    pub body_glass: bool,
    pub chat_background: Option<String>,
    pub chat_background_effect: String,
    pub chat_background_scope: String,
    pub chat_background_empty: u32,
    pub chat_background_session: u32,
    pub collapsed_project_rail: String,
    #[serde(deserialize_with = "deserialize_ui_scale")]
    pub ui_scale: u32,
    pub show_excluded_files: bool,
    // Chat
    pub transcript_layout: String,
    pub anchor_prompts: bool,
    pub model_controls: String,
    // Providers
    pub mask_emails: bool,
    pub auto_update_clis: bool,
    pub idle_agents: u32,
    pub claude_hooks: bool,
    pub binary_paths: HashMap<String, String>,
    pub disabled_skill_paths: Vec<String>,
    pub skill_source_paths: Vec<String>,
    pub default_provider: Option<String>,
    pub default_models: HashMap<String, String>,
    pub hidden_providers: Vec<String>,
    /// Models left out of the picker, as `provider:model` (see `model_key`).
    pub hidden_models: Vec<String>,
    pub recent_models: Vec<ModelChoice>,
    pub model_picker_tab: Option<String>,
    /// The last access mode picked in a composer; new chats start with it.
    pub default_access: Option<String>,
    /// Last explicit effort choice for each provider, shared across projects.
    pub provider_efforts: HashMap<String, String>,
    // Bots
    pub bots: bool,
    // Archive
    pub show_archived: bool,
    // Keybindings: a changed shortcut, or `None` for a disabled one.
    pub keybindings: HashMap<String, Option<String>>,
}

pub const UI_SCALE_PERCENTS: [u32; 11] = [
    Preferences::MIN_UI_SCALE_PERCENT,
    70,
    80,
    90,
    100,
    110,
    120,
    130,
    140,
    150,
    Preferences::MAX_UI_SCALE_PERCENT,
];

fn deserialize_ui_scale<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    Ok(u32::deserialize(deserializer)?.clamp(
        Preferences::MIN_UI_SCALE_PERCENT,
        Preferences::MAX_UI_SCALE_PERCENT,
    ))
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            sounds: true,
            notifications: false,
            project_notifications: serde_json::json!({}),
            file_word_wrap: true,
            file_view_mode: "preview".into(),
            working_agents: true,
            sidebar_opacity: 85,
            sidebar_blur: 24,
            body_glass: true,
            chat_background: None,
            chat_background_effect: "none".into(),
            chat_background_scope: "all".into(),
            chat_background_empty: 24,
            chat_background_session: 24,
            collapsed_project_rail: "compact".into(),
            ui_scale: 100,
            show_excluded_files: false,
            transcript_layout: "chat".into(),
            anchor_prompts: true,
            model_controls: "menu".into(),
            mask_emails: true,
            auto_update_clis: true,
            idle_agents: 0,
            claude_hooks: true,
            binary_paths: HashMap::new(),
            disabled_skill_paths: Vec::new(),
            skill_source_paths: Vec::new(),
            default_provider: None,
            default_models: HashMap::new(),
            hidden_providers: Vec::new(),
            hidden_models: Vec::new(),
            recent_models: Vec::new(),
            model_picker_tab: None,
            default_access: None,
            provider_efforts: HashMap::new(),
            bots: true,
            show_archived: false,
            keybindings: HashMap::new(),
        }
    }
}

impl Preferences {
    /// Apply the fields edited against a snapshot to the current preferences.
    pub fn apply_edits(&mut self, before: &Self, next: &Self) {
        if before == next {
            return;
        }
        if self == before {
            self.clone_from(next);
            return;
        }
        let encode = |value: &Self| {
            let serde_json::Value::Object(fields) =
                serde_json::to_value(value).expect("serialize preferences")
            else {
                unreachable!("preferences serialize as an object");
            };
            fields
        };
        let before = encode(before);
        let mut current = encode(self);
        for (key, value) in encode(next) {
            if before.get(&key) != Some(&value) {
                current.insert(key, value);
            }
        }
        *self = serde_json::from_value(serde_json::Value::Object(current))
            .expect("deserialize preferences");
    }

    pub const MIN_UI_SCALE_PERCENT: u32 = 60;
    pub const MAX_UI_SCALE_PERCENT: u32 = 160;

    pub fn interface_scale(&self) -> f32 {
        self.ui_scale
            .clamp(Self::MIN_UI_SCALE_PERCENT, Self::MAX_UI_SCALE_PERCENT) as f32
            / 100.
    }

    pub fn chat_background_settings(
        &self,
    ) -> Option<vorkspace_core::project_appearance::Background> {
        use vorkspace_core::project_appearance::{Background, Effect, Scope};

        Some(Background {
            path: self.chat_background.clone()?,
            effect: Effect::ALL
                .into_iter()
                .find(|effect| effect.id() == self.chat_background_effect)
                .unwrap_or_default(),
            scope: if self.chat_background_scope == "empty" {
                Scope::Empty
            } else {
                Scope::All
            },
            empty_opacity: self.chat_background_empty.clamp(5, 65) as f32 / 100.,
            session_opacity: self.chat_background_session.clamp(5, 65) as f32 / 100.,
        })
    }
}

impl Preferences {
    /// SettingsView's Restore defaults: the Appearance page only.
    pub fn restore_appearance(&mut self) {
        let d = Self::default();
        self.sidebar_opacity = d.sidebar_opacity;
        self.sidebar_blur = d.sidebar_blur;
        self.body_glass = d.body_glass;
        self.show_excluded_files = d.show_excluded_files;
        self.chat_background_empty = d.chat_background_empty;
        self.chat_background_session = d.chat_background_session;
        self.chat_background_scope = d.chat_background_scope;
        self.chat_background_effect = d.chat_background_effect;
        self.chat_background = d.chat_background;
        self.ui_scale = d.ui_scale;
        self.collapsed_project_rail = d.collapsed_project_rail;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub provider: String,
    pub model: Option<String>,
}

/// Picker-visibility key; model ids alone can repeat across providers.
pub fn model_key(provider: &str, model: &str) -> String {
    format!("{provider}:{model}")
}

impl vorkui::Global for Preferences {}
impl Preferences {
    pub fn model_hidden(&self, provider: &str, model: &str) -> bool {
        self.hidden_models.iter().any(|key| {
            key.strip_prefix(provider)
                .and_then(|suffix| suffix.strip_prefix(':'))
                == Some(model)
        })
    }
}
