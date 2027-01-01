//! The Settings model: the pages, their rail
//! groups and the index Settings search jumps through.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Section {
    #[default]
    General,
    Profile,
    Appearance,
    Keybindings,
    Chat,
    Providers,
    Filesystem,
    Execution,
}

pub(crate) const GROUPS: [(&str, &[Section]); 2] = [
    (
        "App",
        &[
            Section::General,
            Section::Profile,
            Section::Appearance,
            Section::Keybindings,
        ],
    ),
    (
        "Agents",
        &[
            Section::Chat,
            Section::Providers,
            Section::Filesystem,
            Section::Execution,
        ],
    ),
];

impl Section {
    pub(crate) const ALL: [Section; 8] = [
        Section::General,
        Section::Profile,
        Section::Appearance,
        Section::Keybindings,
        Section::Chat,
        Section::Providers,
        Section::Filesystem,
        Section::Execution,
    ];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Profile => "profile",
            Section::Appearance => "appearance",
            Section::Keybindings => "keybindings",
            Section::Chat => "chat",
            Section::Providers => "providers",
            Section::Filesystem => "filesystem",
            Section::Execution => "execution",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Profile => "Profile",
            Section::Appearance => "Appearance",
            Section::Keybindings => "Shortcuts",
            Section::Chat => "Chat",
            Section::Providers => "Providers",
            Section::Filesystem => "Filesystem",
            Section::Execution => "Execution",
        }
    }
    pub(crate) fn description(self) -> &'static str {
        match self {
            Section::General => "App behavior, notifications, and updates.",
            Section::Profile => "Choose what Home and your Bots call you.",
            Section::Appearance => "Translucency and interface layout.",
            Section::Keybindings => {
                "Find the built-in keyboard shortcuts for each part of Vorkspace."
            }
            Section::Chat => "Chat width and finished work.",
            Section::Filesystem => "Choose the folders shared by all Bots and sessions.",
            Section::Execution => {
                "Control how many working sessions run at once. Direct conversations always stay available."
            }
            Section::Providers => {
                "Agent CLIs Vorkspace can drive, and the model new sessions start with."
            }
        }
    }
    fn keywords(self) -> &'static str {
        match self {
            Section::General => "version update sounds notifications rail",
            Section::Profile => "personal greeting display name",
            Section::Appearance => "dark glass blur zoom scale rail sidebar",
            Section::Keybindings => "shortcut hotkey keyboard binding",
            Section::Chat => "transcript thinking prompt message layout",
            Section::Providers => "sign in login model harness claude codex omp cli default hooks",
            Section::Filesystem => "directories folders add remove access files shared permissions",
            Section::Execution => "parallel concurrent session budget limit queue count",
        }
    }
    /// The page's icon in the Settings rail.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Section::General => "sliders",
            Section::Profile => "account-user",
            Section::Appearance => "palette",
            Section::Keybindings => "keyboard",
            Section::Chat => "message-square",
            Section::Providers => "bot",
            Section::Filesystem => "folder",
            Section::Execution => "gauge",
        }
    }
}

/// SETTINGS_INDEX: (id, section, label, keywords).
pub(crate) const INDEX: &[(&str, Section, &str, &str)] = &[
    (
        "profile-name",
        Section::Profile,
        "Name",
        "user display name greeting home nickname",
    ),
    (
        "shared-folders",
        Section::Filesystem,
        "Shared folders",
        "add directory remove access filesystem permission",
    ),
    (
        "session-limit",
        Section::Execution,
        "All working sessions",
        "global maximum concurrent parallel limit queue",
    ),
    (
        "bot-session-limit",
        Section::Execution,
        "Working sessions per Bot",
        "maximum concurrent parallel limit queue",
    ),
    (
        "update",
        Section::General,
        "Version",
        "update upgrade release what's new build changelog",
    ),
    (
        "setup",
        Section::General,
        "Setup",
        "onboarding first launch welcome chief start again",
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
        "Collapsed sidebar",
        "sidebar compact icons hidden navigation layout",
    ),
    (
        "show-excluded-files",
        Section::Appearance,
        "Show excluded files",
        "explorer gitignore ignored hidden files tree",
    ),
    (
        "transcript-layout",
        Section::Chat,
        "Chat width",
        "full width centred centered column layout space wide narrow",
    ),
    (
        "expand-work",
        Section::Chat,
        "Keep finished work open",
        "auto expand thinking steps tools reasoning collapse fold",
    ),
    (
        "agent-clis",
        Section::Providers,
        "Agent CLIs",
        "claude codex omp binary path",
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
                Section::Profile,
                Section::Appearance,
                Section::Keybindings,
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
        let names = search("name");
        assert_eq!(names[0].section, Section::Profile);
        assert_eq!(names[0].setting, Some("profile-name"));
        let results = search("sidebar opacity");
        assert_eq!(results[0].setting, Some("sidebar-opacity"));
        assert!(
            search("glass")
                .iter()
                .any(|r| r.setting == Some("main-pane-glass"))
        );
        assert!(search("hue").is_empty());
        assert!(
            search("shortcuts")
                .iter()
                .any(|r| r.section == Section::Keybindings && r.setting.is_none())
        );
    }
}
