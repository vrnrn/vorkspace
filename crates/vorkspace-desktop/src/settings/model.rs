//! The Settings model: the pages, their rail
//! groups and the index Settings search jumps through.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Section {
    #[default]
    General,
    Appearance,
    Keybindings,
    Chat,
    Providers,
    Skills,
    Bots,
    Archive,
}

pub(crate) const GROUPS: [(&str, &[Section]); 2] = [
    (
        "App",
        &[
            Section::General,
            Section::Appearance,
            Section::Keybindings,
            Section::Archive,
        ],
    ),
    (
        "Agents",
        &[
            Section::Chat,
            Section::Providers,
            Section::Skills,
            Section::Bots,
        ],
    ),
];

impl Section {
    pub(crate) const ALL: [Section; 8] = [
        Section::General,
        Section::Appearance,
        Section::Keybindings,
        Section::Chat,
        Section::Providers,
        Section::Skills,
        Section::Bots,
        Section::Archive,
    ];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Section::General => "general",

            Section::Appearance => "appearance",
            Section::Keybindings => "keybindings",
            Section::Chat => "chat",
            Section::Providers => "providers",
            Section::Skills => "skills",
            Section::Bots => "bots",

            Section::Archive => "archive",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::General => "General",

            Section::Appearance => "Appearance",
            Section::Keybindings => "Keybindings",
            Section::Chat => "Chat",
            Section::Providers => "Providers",
            Section::Skills => "Skills",
            Section::Bots => "Bots",

            Section::Archive => "Archive",
        }
    }
    pub(crate) fn description(self) -> &'static str {
        match self {
            Section::General => "App behavior, notifications, and updates.",
            Section::Appearance => "Translucency, chat background, and interface layout.",
            Section::Keybindings => "Customize keyboard shortcuts.",
            Section::Chat => "Conversation layout and composer behavior.",
            Section::Providers => {
                "Provider accounts, agent CLIs vorkspace can drive, and the model new sessions start with."
            }
            Section::Skills => "Instructions available to your agents.",
            Section::Bots => "Persistent agents for your projects.",

            Section::Archive => "Projects and conversations you have archived.",
        }
    }
    fn keywords(self) -> &'static str {
        match self {
            Section::General => "version update sounds notifications rail",

            Section::Appearance => "dark glass blur zoom scale wallpaper rail sidebar",
            Section::Keybindings => "shortcut hotkey keyboard binding",
            Section::Chat => "transcript composer prompt message layout",
            Section::Providers => {
                "account sign in login model harness claude codex omp cli default hooks"
            }
            Section::Skills => "skill instructions prompt",
            Section::Bots => "bot resident agent mascot claim project title bar",

            Section::Archive => "archived restore delete hidden",
        }
    }
    /// The page's icon in the Settings rail.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Section::General => "sliders",

            Section::Appearance => "palette",
            Section::Keybindings => "keyboard",
            Section::Chat => "message-square",
            Section::Providers => "bot",
            Section::Skills => "sparkles",
            Section::Bots => "ghost",

            Section::Archive => "archive",
        }
    }
}

/// SETTINGS_INDEX: (id, section, label, keywords).
pub(crate) const INDEX: &[(&str, Section, &str, &str)] = &[
    (
        "bots-enabled",
        Section::Bots,
        "Show bots",
        "bot agent rail hide",
    ),
    (
        "bot-list",
        Section::Bots,
        "Your bots",
        "bot reset soul name projects sessions sidebar visibility hidden show",
    ),
    (
        "update",
        Section::General,
        "Version",
        "update upgrade release what's new build changelog",
    ),
    (
        "sounds",
        Section::General,
        "Sounds",
        "audio cue chime mute volume",
    ),
    (
        "notifications",
        Section::General,
        "Notifications",
        "notify alert toast permission background",
    ),
    (
        "file-word-wrap",
        Section::General,
        "Word wrap",
        "files editor long lines horizontal scroll wrapping",
    ),
    (
        "sidebar-opacity",
        Section::Appearance,
        "Sidebar opacity",
        "window opacity glass translucent transparency vibrancy",
    ),
    (
        "blur",
        Section::Appearance,
        "Blur radius",
        "window sidebar glass translucent transparency background radius",
    ),
    (
        "main-pane-glass",
        Section::Appearance,
        "Main pane glass",
        "translucent transparency body window",
    ),
    (
        "interface-scale",
        Section::Appearance,
        "Interface scale",
        "zoom font size bigger smaller ui",
    ),
    (
        "collapsed-project-rail",
        Section::Appearance,
        "Collapsed project rail",
        "sidebar compact icons hidden navigation layout",
    ),
    (
        "show-excluded-files",
        Section::Appearance,
        "Show excluded files",
        "explorer gitignore ignored hidden files tree",
    ),
    (
        "chat-background",
        Section::Appearance,
        "Chat background",
        "wallpaper image picture opacity backdrop",
    ),
    (
        "transcript-layout",
        Section::Chat,
        "Transcript layout",
        "full width chat bubble message",
    ),
    (
        "anchor-prompts",
        Section::Chat,
        "Anchor prompts to top",
        "scroll position sticky message",
    ),
    (
        "model-controls",
        Section::Chat,
        "Model controls",
        "effort thinking reasoning fast service tier model picker composer",
    ),
    (
        "agent-clis",
        Section::Providers,
        "Agent CLIs",
        "claude codex omp binary path",
    ),
    (
        "provider-accounts",
        Section::Providers,
        "Provider accounts",
        "account sign in login authenticate",
    ),
    (
        "mask-emails",
        Section::Providers,
        "Mask account emails",
        "email privacy blur hide screenshot account",
    ),
    (
        "claude-hooks",
        Section::Providers,
        "Claude Code hooks",
        "pretooluse settings.json block command notification",
    ),
    (
        "auto-update-clis",
        Section::Providers,
        "Automatically update CLIs",
        "upgrade install latest version launch",
    ),
    (
        "idle-agents",
        Section::Providers,
        "Keep Codex ready",
        "idle agents memory ram cpu performance process warm park background",
    ),
    (
        "project-notifications",
        Section::General,
        "Project notifications",
        "mute resume sounds banners categories",
    ),
    (
        "show-archived",
        Section::Archive,
        "Show archived in the sidebar",
        "hidden conversations list",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SearchResult {
    pub section: Section,
    pub setting: Option<&'static str>,
    pub label: &'static str,
}

fn score(needle: &str, label: &str, keywords: &str) -> Option<f32> {
    let lower = label.to_lowercase();
    if lower.starts_with(needle) {
        Some(0.)
    } else if lower.contains(needle) {
        Some(1.)
    } else if keywords.to_lowercase().contains(needle) {
        Some(2.)
    } else {
        None
    }
}

/// Rank label prefixes, label substrings, and keywords. Rows precede pages within each tier.
pub(crate) fn search(query: &str) -> Vec<SearchResult> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(f32, SearchResult)> = Vec::new();
    for &(id, section, label, keywords) in INDEX {
        if let Some(s) = score(&needle, label, keywords) {
            scored.push((
                s,
                SearchResult {
                    section,
                    setting: Some(id),
                    label,
                },
            ));
        }
    }
    for section in Section::ALL {
        let keywords = format!("{} {}", section.description(), section.keywords());
        if let Some(s) = score(&needle, section.label(), &keywords) {
            scored.push((
                s + 0.5,
                SearchResult {
                    section,
                    setting: None,
                    label: section.label(),
                },
            ));
        }
    }
    scored.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.label.to_lowercase().cmp(&b.1.label.to_lowercase()))
    });
    scored.into_iter().take(8).map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_groups_place_workspace_pages_in_app_without_changing_identity() {
        assert_eq!(
            GROUPS.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["App", "Agents"]
        );
        assert_eq!(
            GROUPS[0].1,
            &[
                Section::General,
                Section::Appearance,
                Section::Keybindings,
                Section::Archive,
            ]
        );
        let pages: Vec<_> = GROUPS
            .iter()
            .flat_map(|(_, pages)| pages.iter().copied())
            .collect();
        assert_eq!(pages.len(), Section::ALL.len());
        for section in Section::ALL {
            assert_eq!(pages.iter().filter(|page| **page == section).count(), 1);
        }
    }
    #[test]
    fn every_settings_navigation_icon_renders_visible_pixels_at_its_display_size() {
        use vorkui::{AssetSource, DevicePixels, SvgRenderer, SvgSize, size};
        let assets = std::sync::Arc::new(crate::assets::Assets);
        let renderer = SvgRenderer;
        for section in Section::ALL {
            let key = section.icon();
            let bytes = assets.load(key).unwrap().unwrap_or_else(|| {
                panic!("{} navigation icon {key} is not bundled", section.label())
            });
            let parsed = renderer.parse_untrusted_svg(&bytes).unwrap();
            let image = renderer
                .render_parsed(
                    &parsed,
                    SvgSize::ExactSize(size(DevicePixels(16), DevicePixels(16))),
                )
                .unwrap();
            assert!(
                image
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] != 0),
                "{} navigation icon {key} renders no visible pixels",
                section.label()
            );
        }
    }
    #[test]
    fn rows_win_their_own_name_and_translucency_is_searchable() {
        let results = search("sidebar opacity");
        assert_eq!(results[0].setting, Some("sidebar-opacity"));
        assert!(
            search("glass")
                .iter()
                .any(|r| r.setting == Some("main-pane-glass"))
        );
        assert!(search("hue").is_empty());
        let pages = search("archive");
        assert!(
            pages
                .iter()
                .any(|r| r.section == Section::Archive && r.setting.is_none())
        );
    }
}
