use super::*;

#[test]
fn local_inventory_hides_missing_tabs_but_preserves_current_and_successful_catalogs() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        cx.set_global(vorkspace_ui::preferences::Preferences {
            model_picker_tab: Some("omp".into()),
            hidden_providers: vec!["omp".into()],
            ..Default::default()
        });
        let list = cx.new_entity(|cx| ModelList::new_for(Kind::Codex, None, cx));
        list.update(cx, |list, cx| {
            assert!(matches!(list.tab, Kind::Codex));
            assert!(!list.provider_visible(Kind::Omp));
            list.hidden.clear();
            list.tab = Kind::Claude;
            list.apply_installation_probe(vec![Kind::Claude, Kind::Codex], cx);
            assert!(!list.provider_visible(Kind::Claude));
            assert!(list.provider_visible(Kind::Codex));
            assert!(!list.enabled(Kind::Codex));
            assert!(matches!(list.tab, Kind::Codex));
            // A newer successful discovery wins over a slow missing-CLI probe.
            list.catalogs.push((Kind::Omp, Default::default()));
            list.tab = Kind::Omp;
            list.apply_installation_probe(vec![Kind::Omp], cx);
            assert!(list.provider_visible(Kind::Omp));
            assert!(matches!(list.tab, Kind::Omp));
        });
    });
}

#[test]
fn hidden_models_leave_the_picker_but_the_current_model_stays() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        cx.set_global(vorkspace_ui::preferences::Preferences {
            hidden_models: vec![
                vorkspace_ui::preferences::model_key("codex", "a"),
                vorkspace_ui::preferences::model_key("codex", "b"),
                // Another provider's model with the same id is unaffected.
                vorkspace_ui::preferences::model_key("claude", "c"),
            ],
            ..Default::default()
        });
        let list = cx.new_entity(|cx| ModelList::new_for(Kind::Codex, Some("a".into()), cx));
        list.update(cx, |list, cx| {
            list.catalogs.push((
                Kind::Codex,
                ["a", "b", "c"]
                    .map(|id| vorkspace_core::catalog::Model {
                        id: id.into(),
                        name: id.into(),
                        alias_target: None,
                        efforts: Vec::new(),
                        default_effort: None,
                        fast: false,
                        thinking: false,
                        default: false,
                        tiers: Vec::new(),
                        long_context: false,
                    })
                    .into(),
            ));
            let ids: Vec<_> = list
                .entries(cx)
                .into_iter()
                .filter_map(|entry| entry.id)
                .collect();
            assert!(
                ids.contains(&"a".to_string()),
                "current model stays: {ids:?}"
            );
            assert!(!ids.contains(&"b".to_string()), "{ids:?}");
            assert!(ids.contains(&"c".to_string()), "{ids:?}");
        });
    });
}

#[test]
fn saved_models_have_friendly_labels_before_the_catalog_arrives() {
    for (id, label) in [
        ("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
        ("claude-opus-5-6[1M]", "Claude Opus 5.6"),
        ("claude-sonnet-5", "Claude Sonnet 5"),
        ("claude-sonnet-5-custom", "claude-sonnet-5-custom"),
        ("custom-model", "custom-model"),
    ] {
        assert_eq!(model_name(Kind::Claude, Some(id)).as_str(), label);
    }
    assert_eq!(
        model_name(Kind::Codex, Some("gpt-6-luna")).as_str(),
        "GPT-6-Luna"
    );
}

#[test]
fn account_metadata_never_becomes_a_model_label() {
    for id in [
        "account-de37caea9106642f26b59835a2e9aa4f",
        "fixture-account-de37caea-9106-642f-26b5-9835a2e9aa4f",
    ] {
        let label = format!("{id} model");
        assert_eq!(model_name(Kind::Codex, Some(id)).as_str(), "Codex");
        assert_eq!(
            model_display_name(Kind::Codex, id, &label).as_str(),
            "Codex"
        );
        assert_eq!(
            model_display_name(Kind::Codex, "gpt-6.1-sol", &label).as_str(),
            "GPT-6.1-Sol"
        );
    }
    assert_eq!(
        model_display_name(Kind::Codex, "custom-model", "My custom model").as_str(),
        "My custom model"
    );
    assert_eq!(
        model_name(Kind::Codex, Some("custom-model")).as_str(),
        "custom-model"
    );
}

#[test]
fn recent_and_selected_models_keep_provider_identity() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        let prefs = vorkspace_ui::preferences::Preferences {
            recent_models: vec![vorkspace_ui::preferences::ModelChoice {
                provider: "codex".into(),
                model: Some("gpt-recent".into()),
            }],
            ..Default::default()
        };
        cx.set_global(prefs);
        let list =
            cx.new_entity(|cx| ModelList::new_for(Kind::Codex, Some("gpt-saved".into()), cx));
        assert_eq!(list.read(cx).tab, Kind::Codex);
        assert!(list.read(cx).enabled(Kind::Claude));
        let rows = list.read(cx).entries(cx);
        assert_eq!(rows[1].id.as_deref(), Some("gpt-recent"));
        assert_eq!(rows[2].id.as_deref(), Some("gpt-saved"));
        assert_eq!(list.read(cx).current_index(cx), 2);
    });
}
