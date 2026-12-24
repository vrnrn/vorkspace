use crate::settings::{
    Preferences, SettingsView,
    widgets::{note, secondary_button},
};
use vorkspace_core::provider::Kind;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, SharedString, div, prelude::*};
impl SettingsView {
    pub(super) fn providers_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let accounts = if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, cx| {
                center.mask_emails = p.mask_emails;
                for kind in vorkspace_core::accounts::PROVIDERS {
                    center.load_provider(kind, false, cx);
                }
                center.settings_rows(cx)
            })
        } else {
            vec![note("Provider accounts load with the workspace.")]
        };
        let binaries = self.discovery.binaries.clone();
        let mut clis = self.provider_cli_rows(&p, &binaries, cx);
        if self.discovery_loading {
            clis.insert(0, note("Checking installed CLIs…"));
        }
        let advanced = vec![
            self.switch_row(
                Some("auto-update-clis"),
                true,
                "Automatically update CLIs",
                Some("At launch, update installed CLIs and report verified changes. Skip hidden or busy agents and copies managed by another app.".into()),
                vec![self.toggle(
                    "auto-update-clis",
                    "Automatically update CLIs",
                    p.auto_update_clis,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.auto_update_clis = on),
                )],
            ),
            self.row(
                Some("idle-agents"),
                false,
                "Keep Codex ready",
                Some("Keep up to this many idle Codex chats in memory for three minutes. Bot processes close after each turn.".into()),
                vec![self.segmented(
                    "idle-agents",
                    "Keep Codex ready",
                    &p.idle_agents.to_string(),
                    &[("0", "None"), ("1", "1"), ("2", "2"), ("3", "3"), ("5", "5")],
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.idle_agents = value)
                        }
                    },
                )],
            ),
            self.switch_row(
                Some("claude-hooks"),
                false,
                "Claude Code hooks",
                Some("Run your configured Claude Code hooks. Changes apply on the next turn.".into()),
                vec![self.toggle(
                    "claude-hooks",
                    "Claude Code hooks",
                    p.claude_hooks,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.claude_hooks = on),
                )],
            ),
        ];
        vec![
            self.group(
                Some("provider-accounts"),
                true,
                "Accounts",
                Some(
                    "Sign in with your CLI. Each provider uses the same identity across projects."
                        .into(),
                ),
                Some(self.refresh_button("refresh-provider-accounts", "Refresh", cx)),
                accounts,
            ),
            self.group(
                None,
                false,
                "Privacy",
                None,
                None,
                vec![self.switch_row(
                    Some("mask-emails"),
                    true,
                    "Mask account emails",
                    Some("Hide email addresses until clicked.".into()),
                    vec![self.toggle(
                        "mask-emails",
                        "Mask account emails",
                        p.mask_emails,
                        false,
                        cx,
                        |this, on, cx| this.update(cx, |p| p.mask_emails = on),
                    )],
                )],
            ),
            self.group(
                Some("agent-clis"),
                false,
                "Agent CLIs",
                Some("Choose available agents and default models for new conversations.".into()),
                None,
                clis,
            ),
            self.group(None, false, "Advanced", None, None, advanced),
        ]
    }

    fn provider_cli_rows(
        &self,
        p: &Preferences,
        binaries: &[(Kind, Option<std::path::PathBuf>)],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut clis = Vec::new();
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            let installed = binaries
                .iter()
                .find(|(k, _)| *k == kind)
                .and_then(|(_, p)| p.as_ref());
            let selected = p.default_provider.as_deref() == Some(kind.id());
            let visible = !p.hidden_providers.iter().any(|id| id == kind.id());
            let models = self
                .discovered_models(kind)
                .unwrap_or_default()
                .iter()
                .map(|model| {
                    (
                        model.id.clone(),
                        crate::pickers::model_display_name(kind, &model.id, &model.name)
                            .to_string(),
                    )
                })
                .collect::<Vec<_>>();
            let selected_model = p
                .default_models
                .get(kind.id())
                .cloned()
                .or_else(|| models.first().map(|m| m.0.clone()));
            let label = self.provider_cli_label(kind, installed, cx);
            let mut controls = vec![Self::provider_default_button(
                kind,
                selected,
                &selected_model,
                installed,
                cx,
            )];
            if let Some(model) = &selected_model {
                controls.insert(
                    0,
                    self.select(
                        kind.id(),
                        kind.label(),
                        model,
                        models
                            .iter()
                            .map(|(id, name)| (id.clone(), SharedString::from(name.clone()), None))
                            .collect(),
                        None,
                        cx,
                        move |this, model, cx| {
                            this.update(cx, |p| {
                                p.default_models.insert(kind.id().into(), model);
                            });
                        },
                    ),
                );
                controls.insert(1, self.models_menu(kind, &models, cx));
            }
            if installed.is_some() {
                controls.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.toggle(
                            kind.id(),
                            format!("Show {} in the model picker", kind.label()),
                            visible,
                            false,
                            cx,
                            move |this, on, cx| {
                                this.update(cx, |p| {
                                    p.hidden_providers.retain(|id| id != kind.id());
                                    if !on {
                                        p.hidden_providers.push(kind.id().into());
                                    }
                                })
                            },
                        ))
                        .into_any_element(),
                );
            }
            let description = Self::provider_cli_description(kind, installed, &models);
            clis.push(self.row(None, index == 0, label, Some(description.into()), controls));
        }

        clis
    }

    fn provider_default_button(
        kind: Kind,
        selected: bool,
        selected_model: &Option<String>,
        installed: Option<&std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        secondary_button(
            SharedString::from(format!("default-provider-{}", kind.id())),
            if selected {
                format!("{} is the default provider", kind.label())
            } else {
                format!("Use {} by default", kind.label())
            },
            false,
            selected || selected_model.is_none() || installed.is_none(),
        )
        .child(if selected {
            "Default"
        } else {
            "Use by default"
        })
        .when(
            !selected && selected_model.is_some() && installed.is_some(),
            |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.update(cx, |p| p.default_provider = Some(kind.id().into()))
                }))
            },
        )
        .into_any_element()
    }

    fn provider_cli_description(
        kind: Kind,
        installed: Option<&std::path::PathBuf>,
        models: &[(String, String)],
    ) -> String {
        installed
            .map(|_| {
                format!(
                    "{} {} available.",
                    models.len(),
                    if models.len() == 1 { "model" } else { "models" }
                )
            })
            .unwrap_or_else(|| {
                format!(
                    "Install {} and sign in with {}.",
                    kind.label(),
                    kind.login_hint()
                )
            })
    }

    fn provider_cli_label(
        &self,
        kind: Kind,
        installed: Option<&std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(provider_icon(kind.id(), 16.))
            .child(kind.label())
            .child({
                let slot = self
                    .binary_anchors
                    .borrow_mut()
                    .entry(kind)
                    .or_default()
                    .clone();
                secondary_button(
                    SharedString::from(format!("binary-{}", kind.id())),
                    format!("Show {} CLI details", kind.label()),
                    false,
                    false,
                )
                .relative()
                .size_6()
                .p_0()
                .justify_center()
                .child(slot.probe())
                .child(icon("folder-open", 14.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_management(super::super::management::Target::Cli(kind), window, cx)
                }))
            })
            .child(if installed.is_some() {
                vorkspace_ui::fluid::badge("Installed", vorkspace_ui::theme::success())
            } else {
                vorkspace_ui::fluid::badge("Not installed", content(0.3))
            })
    }
}
