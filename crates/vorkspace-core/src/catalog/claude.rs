//! Claude's live list_models mapping and launch ids.
use super::{model, Model};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn models(rows: &Value) -> Vec<Model> {
    let mut seen = HashMap::<String, usize>::new();
    let mut models = Vec::<Model>::new();
    let default = rows
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["value"] == "default")
        .and_then(|row| row["resolvedModel"].as_str())
        .map(split_context)
        .map(|(id, _)| id);
    for row in rows.as_array().into_iter().flatten() {
        let Some(value) = row["value"].as_str().map(str::trim) else {
            continue;
        };
        if value.is_empty()
            || value == "default"
            || value.starts_with("cc-update-required")
            || row["disabled"] == true
            || row["hidden"] == true
        {
            continue;
        }
        let (value, context) = split_context(value);
        let (resolved, resolved_context) =
            split_context(row["resolvedModel"].as_str().unwrap_or(""));
        let id = if value.starts_with("claude-")
            || value.contains('.')
            || value.contains(':')
            || value.contains('/')
            || !value.chars().any(|c| c.is_ascii_digit())
        {
            value.to_owned()
        } else if resolved.starts_with("claude-") {
            resolved.to_owned()
        } else {
            format!("claude-{value}")
        };
        let is_default =
            row["isDefault"] == true || default.is_some_and(|id| !id.is_empty() && id == resolved);
        if let Some(&index) = seen.get(&id) {
            // Standard and [1m] may be separate rows for the same launch ID.
            models[index].long_context |= context || resolved_context;
            models[index].default |= is_default;
            continue;
        }
        seen.insert(id.clone(), models.len());
        let name = picker_name(row, &id, resolved);
        let mut model = model(&id, &name);
        model.default = is_default;
        model.alias_target = (!resolved.is_empty() && resolved != id).then(|| resolved.to_owned());
        let levels: Vec<_> = row["supportedEffortLevels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        if row["supportsEffort"] == true || !levels.is_empty() {
            model.efforts = levels
                .into_iter()
                .filter(|level| matches!(*level, "low" | "medium" | "high" | "xhigh" | "max"))
                .map(str::to_owned)
                .collect();
            if model.efforts.is_empty() {
                model.efforts = ["low", "medium", "high", "max"].map(str::to_owned).to_vec();
            }
            model.default_effort = model
                .efforts
                .iter()
                .find(|e| *e == "high")
                .or(model.efforts.first())
                .cloned();
            if model.efforts.iter().any(|e| e == "xhigh") {
                model.efforts.push("ultracode".into());
            }
            model.efforts.push("ultrathink".into());
        } else {
            model.thinking = row["supportsAdaptiveThinking"] == true;
        }
        model.fast = row["supportsFastMode"] == true;
        model.long_context = context || resolved_context;
        models.push(model);
    }
    models
}

pub(crate) fn split_context(value: &str) -> (&str, bool) {
    let value = value.trim();
    match value.get(value.len().saturating_sub(4)..) {
        Some(suffix) if suffix.eq_ignore_ascii_case("[1m]") => {
            (value[..value.len() - 4].trim(), true)
        }
        _ => (value, false),
    }
}

fn picker_name(row: &Value, fallback: &str, resolved: &str) -> String {
    let display = row["displayName"].as_str().unwrap_or("").trim();
    let head = row["description"]
        .as_str()
        .unwrap_or("")
        .split('·')
        .next()
        .unwrap_or("")
        .trim();
    let name = if display.is_empty() {
        if head.is_empty() {
            fallback
        } else {
            head
        }
    } else if head.len() > display.len() && head.to_lowercase().starts_with(&display.to_lowercase())
    {
        head
    } else {
        display
    };
    let Some(slug) = resolved
        .strip_prefix("claude-")
        .or_else(|| fallback.strip_prefix("claude-"))
    else {
        return name.into();
    };
    let Some((family, version)) = family_version(slug) else {
        return name.into();
    };
    // The name can include a provider prefix and extra detail. Match the
    // family literally, without compiling a separate regex for every row.
    let short = match name.split_at_checked("Claude".len()) {
        Some((prefix, rest))
            if prefix.eq_ignore_ascii_case("Claude") && rest.starts_with(char::is_whitespace) =>
        {
            rest.trim_start()
        }
        _ => name,
    };
    let Some((label, suffix)) = short.split_at_checked(family.len()) else {
        return name.into();
    };
    if !label.eq_ignore_ascii_case(&family) || suffix.starts_with(char::is_alphanumeric) {
        return name.into();
    }
    let without_space = suffix.trim_start();
    let advertised = without_space
        .strip_prefix(['v', 'V'])
        .unwrap_or(without_space);
    if advertised.starts_with(|c: char| c.is_ascii_digit()) {
        return name.into();
    }
    let head = &name[..name.len() - suffix.len()];
    format!("{head} {version}{suffix}")
}

/// Name a saved choice before the CLI has supplied a display name. Keep
/// custom launch IDs intact instead of guessing their family or edition.
pub fn fallback_name(id: &str) -> Option<String> {
    let slug = split_context(id).0.strip_prefix("claude-")?;
    let (family, version) = family_version(slug)?;
    let label = match family.as_str() {
        "opus" => "Opus",
        "sonnet" => "Sonnet",
        "haiku" => "Haiku",
        "fable" => "Fable",
        "mythos" => "Mythos",
        _ => return None,
    };
    Some(format!("Claude {label} {version}"))
}

/// Claude IDs use dashes for version separators and may end in a snapshot
/// date. Preserve custom suffixes as part of the original model ID.
fn family_version(slug: &str) -> Option<(String, String)> {
    let slug = super::dated_model_base(slug).unwrap_or(slug);
    let start = slug.find(|c: char| c.is_ascii_digit())?;
    let family = slug[..start].strip_suffix('-')?;
    let version = &slug[start..];
    if family.is_empty()
        || version.split(['-', '.']).any(|part| {
            part.is_empty() || part.len() == 8 || !part.bytes().all(|c| c.is_ascii_digit())
        })
    {
        return None;
    }
    Some((family.replace('-', " "), version.replace('-', ".")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_catalog_preserves_names_launch_ids_and_available_rows() {
        let models = models(&json!([
            {"value":"default","resolvedModel":"claude-sonnet-5","displayName":"Default (recommended)"},
            {"value":"opus","resolvedModel":"claude-opus-5-5","displayName":"Opus","supportsEffort":true,"supportedEffortLevels":["low","high","xhigh","max"],"supportsFastMode":true},
            {"value":"fable[1m]","resolvedModel":"claude-fable-5-1","displayName":"Fable","description":"Fable 5.1 · Capable"},
            {"value":"sonnet-5","resolvedModel":"claude-sonnet-5","displayName":"Sonnet"},
            {"value":"haiku","resolvedModel":"claude-haiku-4-5-20251001","displayName":"Haiku","supportsAdaptiveThinking":true},
            {"value":"opus[1m]","displayName":"Opus (1M context)"},
            {"value":"opus","displayName":"Duplicate"},
            {"value":"cc-update-required-1","displayName":"Update required"},
            {"value":"unavailable","disabled":true},
            {"value":"hidden","hidden":true}
        ]));
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["opus", "fable", "claude-sonnet-5", "haiku"]
        );
        assert_eq!(
            models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["Opus 5.5", "Fable 5.1", "Sonnet 5", "Haiku 4.5"]
        );
        assert_eq!(models[0].alias_target.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(
            models[0].efforts,
            ["low", "high", "xhigh", "max", "ultracode", "ultrathink"]
        );
        assert!(models[0].fast);
        assert!(models[0].long_context);
        assert!(!models[0].default);
        assert!(models[2].default);
        assert!(models[1].long_context);
        assert!(models[3].thinking);
    }

    #[test]
    fn only_a_matching_unversioned_family_needs_a_version() {
        for (name, expected) in [
            ("Claude   Opus", "Claude   Opus 5.6"),
            ("opus · default", "opus 5.6 · default"),
            ("Opusian", "Opusian"),
            ("Opus v5.6", "Opus v5.6"),
            ("⭐", "⭐"),
        ] {
            assert_eq!(
                picker_name(&json!({"displayName": name}), "opus", "claude-opus-5-6"),
                expected
            );
        }
    }

    #[test]
    fn preserves_advertised_versions_and_qualifies_generic_names() {
        let models = models(&json!([
            {"value":"opus[1m]","resolvedModel":"claude-opus-5-5","displayName":"Opus (1M context)"},
            {"value":"haiku","resolvedModel":"claude-haiku-4-5-20251001","displayName":"Haiku 4.5"},
            {"value":"next-family","resolvedModel":"claude-next-family-7.2-20300101","displayName":"Next Family — recommended"},
            {"value":"opus-5-5","displayName":"Claude Opus"}
        ]));
        assert_eq!(
            models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            [
                "Opus 5.5 (1M context)",
                "Haiku 4.5",
                "Next Family 7.2 — recommended",
                "Claude Opus 5.5"
            ]
        );
        assert_eq!(models[3].id, "claude-opus-5-5");
    }
}

#[cfg(test)]
mod fork_tests {
    #[test]
    fn preserves_bedrock_inference_profiles() {
        let rows = serde_json::json!([{"value":"us.anthropic.claude-sonnet-4-6"},{"value":"arn:aws:bedrock:us-east-1:123:inference-profile/test"}]);
        let mapped = super::models(&rows);
        assert_eq!(mapped.len(), 2);
        for (row, model) in rows.as_array().unwrap().iter().zip(mapped) {
            assert_eq!(row["value"].as_str().unwrap(), model.id);
        }
    }
}
