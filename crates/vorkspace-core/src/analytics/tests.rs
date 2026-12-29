use super::*;
use crate::agent::TurnMetrics;
use crate::store::Store;
use serde_json::json;

#[test]
fn pricing_keeps_cache_reads_writes_and_output_disjoint_and_prices_each_request() {
    let book = Book::bundled();
    let usage = Meter::codex(
        &json!({"totalTokens":272300,"inputTokens":272000,"cachedInputTokens":204000,
        "outputTokens":300,"reasoningOutputTokens":280}),
    )
    .unwrap();
    let standard = book.quote("codex", "gpt-6.1-sol", &usage, true);
    assert_eq!(standard.count(), 272300);
    assert_eq!(standard.hit_rate(), Some(0.75));
    assert!((standard.usd() - 0.1594).abs() < 1e-10);
    let mut longer = usage.clone();
    longer.tokens[INPUT] += 1;
    let long = book.quote("codex", "gpt-6.1-sol", &longer, true);
    assert!((long.usd() - 0.317304).abs() < 1e-10);
    let ambiguous = book.quote("codex", "gpt-6.1-sol", &longer, false);
    assert!(ambiguous.uncertain_tier);
    assert!((ambiguous.usd() - 0.159402).abs() < 1e-10);
    let unknown = book.quote("codex", "test-model", &usage, true);
    assert_eq!(unknown.unpriced, unknown.count());
    let included = Meter::codex(
        &json!({"inputTokens":200,"cachedInputTokens":40,"cacheWriteInputTokens":25,
        "outputTokens":10,"totalTokens":210}),
    )
    .unwrap();
    assert_eq!(included.tokens, [135, 40, 25, 10]);
    let additional = Meter::codex(
        &json!({"inputTokens":200,"cachedInputTokens":40,"cacheWriteInputTokens":25,
        "outputTokens":10,"totalTokens":235}),
    )
    .unwrap();
    assert_eq!(additional.tokens, [160, 40, 25, 10]);
}

#[test]
fn models_without_a_write_rate_still_price_input_reads_and_output() {
    let book = Book::bundled();
    let model = "gpt-5.4";
    let mut meter = Meter {
        tokens: [600, 600, 0, 42],
        ..Default::default()
    };
    let priced = book.quote("codex", model, &meter, true);
    assert_eq!(priced.count(), 1242);
    assert_eq!(priced.unpriced, 0);
    assert!((priced.usd() - 0.00228).abs() < 1e-10);
    meter.tokens[WRITE] = 7;
    let partial = book.quote("codex", model, &meter, true);
    assert_eq!(partial.unpriced, 7);
    assert_eq!(partial.cost, priced.cost);

    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    let mut usage = Usage::default();
    usage.days.insert(
        Key {
            date,
            provider: "codex".into(),
            model: model.into(),
            ticket: None,
        },
        partial,
    );
    let mut history = History::default();
    history.sessions.insert(1, std::sync::Arc::new(usage));
    let report = Report::build(
        &history,
        &book,
        &crate::work::Board::default(),
        std::iter::empty(),
        Period::Today,
        Filter::All,
        date,
    );
    let breakdown = report.breakdown.unwrap();
    let cache = breakdown.rows(Group::Cache);
    assert_eq!(cache[&WRITE.to_string()].total.unpriced, 7);
    assert_eq!(cache[&READ.to_string()].total.unpriced, 0);
    assert_eq!(cache[&INPUT.to_string()].total.unpriced, 0);
    assert_eq!(cache[&OUTPUT.to_string()].total.unpriced, 0);
}

#[test]
fn both_context_tiers_must_agree_on_which_writes_are_priced() {
    let mut file: serde_json::Value =
        serde_json::from_str(include_str!("../../../../pricing/models.json")).unwrap();
    let key = "gpt-5.5";
    file["models"][key]["cacheWrite"] = json!({"30m":5.});
    assert!(Book::parse(&file.to_string()).is_err());
    file["models"][key]["cacheWrite"] = json!({"30m":5.,"12h":10.});
    assert!(Book::parse(&file.to_string()).is_err());
    file["models"][key]["longContext"]["cacheWrite"] = json!({"30m":10.,"12h":20.});
    assert!(Book::parse(&file.to_string()).is_ok());
    file["models"]["claude-sonnet-5-6"]["cacheWrite"] = json!({});
    assert!(Book::parse(&file.to_string()).is_err());
}

#[test]
fn claude_prices_use_the_resolved_model_and_only_known_request_tiers() {
    let book = Book::bundled();
    let mut usage = Meter {
        tokens: [0, 100_000, 0, 0],
        ..Default::default()
    };
    let cost = |model: &str, usage: &Meter| book.quote("claude", model, usage, true).usd();
    assert_eq!(cost("claude-sonnet-5", &usage), 0.02);
    assert_eq!(cost("claude-sonnet-5-6[1M]", &usage), 0.01);
    assert_eq!(cost("claude-opus-4-5-20251101", &usage), 0.05);
    let model = "claude-haiku-5-5";
    assert_eq!(cost(model, &usage), 0.001);
    usage.tokens[INPUT] = 1;
    assert!((cost(model, &usage) - 0.0050005).abs() < 1e-10);
    let turn = book.quote("claude", model, &usage, false);
    assert!(turn.uncertain_tier);
    assert!((turn.usd() - 0.0010001).abs() < 1e-10);
}

fn claude_result(
    previous: &mut Option<Vec<Meter>>,
    frame: serde_json::Value,
) -> crate::agent::TurnInfo {
    let (totals, turn) = Meter::claude(&frame);
    let mut info = crate::agent::TurnInfo::default();
    info.record_claude_usage(previous, totals, turn);
    info
}

#[test]
fn claude_uses_resolved_models_only_once_and_honors_explicit_cache_lifetimes() {
    let frame = json!({"usage":{"input_tokens":10,"cache_read_input_tokens":50,"output_tokens":15,
        "cache_creation_input_tokens":40,"cache_creation":{"ephemeral_1h_input_tokens":30}},"modelUsage":{
        "claude-sonnet-5-6":{"inputTokens":6,"cacheReadInputTokens":50,"outputTokens":10},
        "claude-opus-5-6":{"inputTokens":4,"cacheCreationInputTokens":40,"outputTokens":5}}});
    let first = claude_result(&mut Some(Vec::new()), frame.clone());
    let mut total = Total::default();
    let book = Book::bundled();
    for p in first.billing {
        total.merge(&book.quote("claude", &p.model, &p, true));
    }
    assert_eq!(total.count(), 115);
    assert_eq!(total.hit_rate(), Some(0.5));
    assert!((total.cost[WRITE] - 290. / 1e6).abs() < 1e-10);
    assert_eq!(total.unpriced, 0);
    let mut changed = frame;
    changed["usage"]["cache_creation"]["ephemeral_1h_input_tokens"] = json!(40);
    changed["modelUsage"]["claude-sonnet-5-6"]["cacheCreationInputTokens"] = json!(12);
    changed["modelUsage"]["claude-opus-5-6"]["cacheCreationInputTokens"] = json!(28);
    let split = claude_result(&mut Some(Vec::new()), changed).billing;
    assert_eq!(split.len(), 2);
    assert!(split.iter().all(|m| m.extended_writes == m.tokens[WRITE]));
    assert_eq!(split.iter().map(|m| m.extended_writes).sum::<u64>(), 40);
}

#[test]
fn claude_counts_helpers_on_the_same_model_and_only_new_work_after_switching_models() {
    let mut previous = Some(Vec::new());
    let book = Book::bundled();
    let first = claude_result(
        &mut previous,
        json!({
            "usage":{"input_tokens":1000,"output_tokens":1000},
            "modelUsage":{"claude-opus-5-6":{"inputTokens":1000,"outputTokens":10000}}
        }),
    );
    assert_eq!(first.metrics.unwrap().output_tokens, 10_000);
    assert_eq!(first.billing.len(), 1);
    let m = &first.billing[0];
    assert!((book.quote("claude", &m.model, m, false).usd() - 0.204).abs() < 1e-10);

    let mixed = json!({
        "usage":{"input_tokens":1000,"output_tokens":1000},
        "modelUsage":{
            "claude-opus-5-6":{"inputTokens":2000,"outputTokens":11000},
            "claude-haiku-5-5":{"inputTokens":300,"outputTokens":20}
        }
    });
    let mut next = claude_result(&mut previous, mixed.clone());
    let before = next.clone();
    let (snapshot, reply) = Meter::claude(&mixed);
    next.record_claude_usage(&mut previous, snapshot, reply);
    assert_eq!(next, before, "replaying a result during the same run");
    assert_eq!(next.billing.len(), 2);
    let mut total = Total::default();
    for m in next.billing {
        total.merge(&book.quote("claude", &m.model, &m, false));
    }
    assert_eq!(total.count(), 2320);
    assert_eq!(total.unpriced, 0);
    let switched = claude_result(
        &mut previous,
        json!({"modelUsage":{
            "claude-opus-5-6":{"inputTokens":2000,"outputTokens":11000},
            "claude-haiku-5-5":{"inputTokens":310,"outputTokens":23}
        }}),
    );
    assert_eq!(switched.billing.len(), 1);
    assert_eq!(switched.billing[0].model, "claude-haiku-5-5");
    assert_eq!(switched.billing[0].tokens, [10, 0, 0, 3]);
}

#[test]
fn claude_differences_cache_lifetimes_and_restarts_after_a_counter_reset() {
    let mut previous = Some(Vec::new());
    let report = |input, writes, long| {
        json!({"modelUsage":{"claude-opus-5-6":{
            "inputTokens":input,"cacheCreationInputTokens":writes,"cacheCreationEphemeral1hInputTokens":long
        }}})
    };
    claude_result(&mut previous, report(15, 20, 10));
    let next = claude_result(&mut previous, report(30, 50, 31));
    assert_eq!(next.billing[0].tokens, [15, 0, 30, 0]);
    assert_eq!(next.billing[0].extended_writes, 21);
    let reset = claude_result(&mut previous, report(20, 55, 33));
    assert_eq!(reset.billing[0].tokens, [20, 0, 55, 0]);
    assert_eq!(reset.billing[0].extended_writes, 33);
    claude_result(&mut previous, json!({"modelUsage":{}}));
    assert_eq!(
        claude_result(&mut previous, report(100, 70, 55)).billing[0].tokens,
        [100, 0, 70, 0]
    );
}

#[test]
fn claude_missing_history_stays_unknown_until_the_first_snapshot() {
    let mut previous = None;
    let main = claude_result(&mut previous, json!({"usage":{"input_tokens":10}}));
    assert_eq!(main.metrics.unwrap().input_tokens, 10);
    assert!(previous.is_none());
    let report = |input| json!({"modelUsage":{"claude-opus-5-6":{"inputTokens":input}}});
    let snapshot = claude_result(&mut previous, report(1_010));
    assert!(snapshot.billing.is_empty() && snapshot.metrics.is_none());
    let next = claude_result(&mut previous, report(1_025));
    assert_eq!(next.metrics.unwrap().input_tokens, 15);
    let repeated = claude_result(&mut previous, report(1_025));
    assert!(repeated.billing.is_empty() && repeated.metrics.is_none());
}

#[test]
fn claude_fallback_results_and_unrestored_counters_do_not_drop_or_repeat_usage() {
    let mut previous = Some(Vec::new());
    let report = |turn, snapshot| {
        json!({
            "usage":{"input_tokens":turn},
            "modelUsage":{"claude-opus-5-6":{"inputTokens":snapshot}}
        })
    };
    claude_result(&mut previous, report(10, 10));
    let restarted = claude_result(&mut previous, report(15, 15));
    assert_eq!(restarted.metrics.unwrap().input_tokens, 15);
    let fallback = claude_result(
        &mut previous,
        json!({
            "usage":{"input_tokens":20},
            "modelUsage":{"claude-opus-5-6":{"contextWindow":200000}}
        }),
    );
    assert_eq!(fallback.billing[0].model, "claude-opus-5-6");
    assert_eq!(fallback.billing[0].tokens, [20, 0, 0, 0]);
    assert_eq!(
        claude_result(&mut previous, report(30, 65)).billing[0].tokens,
        [30, 0, 0, 0]
    );
}

#[test]
fn history_reuses_unchanged_sessions_tracks_late_metrics_and_reprices_without_reading_chat_bodies()
{
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.db");
    let mut db = Store::open_vorkspace(&path).unwrap();
    let a = db.create("codex", "/repo").unwrap().id;
    let b = db.create("claude", "/repo").unwrap().id;
    db.seed_blocks(a,&[json!({"role":"user","id":"a","text":"test","turn":{"provider":"codex",
        "started_at":1769132000000_i64,"model_id":"gpt-6.1-sol","metrics":{"inputTokens":40,"cacheReadTokens":30,"outputTokens":10}}})]).unwrap();
    db.seed_blocks(
        b,
        &[
            json!({"role":"user","id":"b","text":"more","turn":{"provider":"claude",
        "started_at":1769132000000_i64,"model_id":"claude-sonnet-5-6"}}),
        ],
    )
    .unwrap();
    let reader = Store::read_vorkspace(&path).unwrap();
    let (initial, _) = reader.usage_history(&History::default()).unwrap();
    assert_eq!(initial.iter().count(), 1);
    let (_, _, total) = initial.iter().next().unwrap();
    assert_eq!(total.tokens, [10, 30, 0, 10]);
    db.seed_turn(
        b,
        1,
        crate::agent::TurnInfo {
            metrics: Some(TurnMetrics {
                input_tokens: 5,
                output_tokens: 3,
                ..Default::default()
            }),
            billing: vec![Meter {
                model: "claude-sonnet-5-6".into(),
                tokens: [5, 0, 0, 3],
                ..Default::default()
            }],
            ..Default::default()
        },
    )
    .unwrap();
    let (second, _) = reader.usage_history(&initial).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &initial.sessions[&a],
        &second.sessions[&a]
    ));
    assert!(!std::sync::Arc::ptr_eq(
        &initial.sessions[&b],
        &second.sessions[&b]
    ));
    assert_eq!(second.iter().map(|(_, _, t)| t.count()).sum::<u64>(), 58);
    let at = db.begin_price_check(false).unwrap().unwrap();
    assert_eq!(db.begin_price_check(false).unwrap(), None);
    let mut price: serde_json::Value =
        serde_json::from_str(include_str!("../../../../pricing/models.json")).unwrap();
    price["models"]["gpt-6.1-sol"]["input"] = json!(3);
    db.save_prices(at, &price.to_string()).unwrap();
    let (changed, rates) = reader.usage_history(&second).unwrap();
    assert!(rates.updated.is_some());
    assert!(!std::sync::Arc::ptr_eq(
        &changed.sessions[&a],
        &second.sessions[&a]
    ));
    assert!((changed.iter().next().unwrap().2.usd() - total.usd() - 10. / 1e6).abs() < 1e-9);
    price["models"]["gpt-6.1-sol"]["output"] = json!(-1);
    assert!(db.save_prices(at, &price.to_string()).is_err());
    assert!(db.save_prices(at, "{}").is_err());
    assert_eq!(db.price_source().unwrap().book, rates.book);
    db.delete(a).unwrap();
    let (rest, _) = reader.usage_history(&changed).unwrap();
    assert_eq!(rest.iter().next().unwrap().0, b);
    assert_eq!(rest.iter().count(), 1);
}

#[test]
fn today_compares_local_calendar_days_across_new_year_and_respects_each_filter() {
    let today = chrono::NaiveDate::from_ymd_opt(2028, 1, 1).unwrap();
    let mut usage = Usage::default();
    for (offset, provider, tokens) in [
        (-2, "codex", 1),
        (-1, "codex", 2),
        (-1, "claude", 4),
        (0, "codex", 8),
        (0, "claude", 16),
        (1, "codex", 32),
    ] {
        usage.days.insert(
            Key {
                date: today + chrono::Duration::days(offset),
                provider: provider.into(),
                model: "model".into(),
                ticket: None,
            },
            Total {
                tokens: [tokens, 0, 0, 0],
                cost: [tokens as f64, 0., 0., 0.],
                ..Default::default()
            },
        );
    }
    let mut history = History::default();
    history.sessions.insert(5, std::sync::Arc::new(usage));
    let r = Report::build(
        &history,
        &Book::bundled(),
        &crate::work::Board::default(),
        std::iter::empty(),
        Period::Today,
        Filter::Claude,
        today,
    );
    let details = r.breakdown.as_ref().unwrap();
    assert_eq!(details.rows(Group::Days).len(), 1);
    assert_eq!(details.rows(Group::Days)["2028-01-01"].total.count(), 16);
    assert_eq!(details.total.usd(), 16.);
    assert_eq!(r.prior(details.filter).usd(), 4.);
    assert_eq!(r.prior(Filter::All).usd(), 6.);
    assert_eq!(r.by_provider[0].usd(), 8.);
    assert_eq!(r.year, [24]);
    let overview = Report::overview(&history, Period::Today, today);
    assert!(overview.breakdown.is_none());
    assert_eq!(overview.year, r.year);
    assert_eq!(overview.by_provider, r.by_provider);
    assert_eq!(overview.prior_by_provider, r.prior_by_provider);
}

#[test]
fn reports_link_exact_originating_messages_and_workers_without_charging_the_whole_chat() {
    use crate::{
        bot::{RequestOrigin, Roster},
        work::{Status, WorkSession},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("direct.db");
    let db = Store::open_vorkspace(&path).unwrap();
    db.initialize_main_bot(Some("/repo")).unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let main = db.create("codex", "/repo").unwrap().id;
    let worker = db.create("claude", "/repo").unwrap().id;
    let owner = roster.bots[0].id.clone();
    roster.bots[0].session_id = Some(main);
    roster.save(&db).unwrap();
    let now = crate::time::now_ms();
    let prompt = |id: &str, provider: &str, model: &str, input: u64, at: u64| {
        json!({"id":id,"text":"Same words","role":"user","turn":{
            "provider":provider,"model_id":model,"started_at":at,"metrics":{"inputTokens":input,"outputTokens":4}
        }})
    };
    db.seed_blocks(
        main,
        &[
            prompt("billable", "codex", "gpt-6.1-sol", 100, now),
            prompt("unrelated", "codex", "gpt-6.1-sol", 30, now),
            prompt("prior", "codex", "gpt-6.1-sol", 15, now - 9 * 86400000),
        ],
    )
    .unwrap();
    db.seed_blocks(
        worker,
        &[prompt("test", "claude", "claude-sonnet-5-6", 200, now)],
    )
    .unwrap();
    let reader = Store::read_vorkspace(&path).unwrap();
    let (empty, _, r) = reader
        .usage_report(&History::default(), Period::Week, Filter::All)
        .unwrap();
    let details = r.breakdown.as_ref().unwrap();
    assert_eq!(details.rows(Group::Tasks)[""].total.count(), 342);
    assert_eq!(r.prior(details.filter).count(), 19);
    let (_, epic) = db
        .edit_work_item("epics.create", &json!({"title":"Storage"}))
        .unwrap();
    let (mut board, id) = db
        .edit_work_item(
            "tasks.create",
            &json!({"title":"Recovery","epic":epic,"owner":owner}),
        )
        .unwrap();
    let mut ticket = board.tickets.remove(0);
    ticket.status = Status::Done;
    ticket.origin = Some(RequestOrigin {
        session: main,
        message_id: "create".into(),
    });
    ticket.sessions.push(WorkSession {
        id: worker,
        bot: owner.clone(),
        title: "Test".into(),
        provider: "claude".into(),
        state: "Completed".into(),
    });
    db.save_setting(&format!("accepted-prompt/{main}/create"), "billable")
        .unwrap();
    db.save_setting(
        &format!("work/ticket/{id}"),
        &serde_json::to_string(&ticket).unwrap(),
    )
    .unwrap();
    let (updated, _, r) = reader
        .usage_report(&empty, Period::Week, Filter::All)
        .unwrap();
    let details = r.breakdown.as_ref().unwrap();
    assert_eq!(details.rows(Group::Tasks)[&id].total.count(), 308);
    assert_eq!(details.rows(Group::Tasks)[""].total.count(), 34);
    assert_eq!(details.rows(Group::Epics)[&epic].total.count(), 308);
    assert_eq!(details.rows(Group::Bots)[&owner].total.count(), 342);
    assert_eq!(details.completed, 1);
    assert_eq!(
        details.cost_per_task,
        Some(details.rows(Group::Tasks)[&id].total.usd())
    );
    for group in Group::ALL {
        let rows = details.rows(group);
        assert_eq!(rows.values().map(|row| row.total.count()).sum::<u64>(), 342);
        assert!(
            (rows.values().map(|row| row.total.usd()).sum::<f64>() - details.total.usd()).abs()
                < 1e-12
        );
    }
    let (_, _, r) = reader
        .usage_report(&updated, Period::Week, Filter::Claude)
        .unwrap();
    let details = r.breakdown.as_ref().unwrap();
    assert_eq!(details.total.count(), 204);
    assert_eq!(details.rows(Group::Tasks)[&id].total.count(), 204);
    assert_eq!(r.prior(details.filter).count(), 0);
    assert_eq!(details.rows(Group::Days).len(), 7);
    // A second ticket with the same origin makes the user's direct
    // request ambiguous. Only the actual worker remains attributable.
    ticket.id = "T-2".into();
    ticket.sessions.clear();
    db.save_setting("work/ticket/T-2", &serde_json::to_string(&ticket).unwrap())
        .unwrap();
    // Home can keep the unchanged priced totals without reading the board.
    // A later full report must recheck links even with no new session writes.
    let (home, _) = reader.usage_history(&updated).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &home.sessions[&main],
        &updated.sessions[&main]
    ));
    let (_, _, r) = reader
        .usage_report(&home, Period::Month, Filter::All)
        .unwrap();
    let details = r.breakdown.as_ref().unwrap();
    assert_eq!(details.total.count(), 361);
    assert_eq!(details.rows(Group::Tasks)[&id].total.count(), 204);
    assert_eq!(details.rows(Group::Tasks)[""].total.count(), 157);
}

#[test]
fn prices_keep_newer_bundled_rates_and_reject_invalid_out_of_order_replies() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let raw = include_str!("../../../../pricing/models.json");
    let mut values: serde_json::Value = serde_json::from_str(raw).unwrap();
    values["asOf"] = json!("2020-01-01");
    db.save_setting("analytics/model-pricing", &values.to_string())
        .unwrap();
    db.save_setting("analytics/pricing-updated", "22").unwrap();
    let source = db.price_source().unwrap();
    assert!(std::sync::Arc::ptr_eq(&source.book, &Book::bundled()));
    assert!(source.updated.is_none());
    let at = db.begin_price_check(false).unwrap().unwrap();
    assert!(db.begin_price_check(false).unwrap().is_none());
    assert!(db.save_prices(at, &values.to_string()).is_err());
    let next = db.begin_price_check(true).unwrap().unwrap();
    let latest = db.begin_price_check(true).unwrap().unwrap();
    assert!(at < next && next < latest);
    assert_eq!(db.begin_price_check(false).unwrap(), None);
    assert!(db.save_prices(at, raw).is_err());
    assert!(db.save_prices(next, raw).is_err());
    db.save_prices(latest, raw).unwrap();
    let source = db.price_source().unwrap();
    assert_eq!(source.updated, Some(latest));
    assert!(std::sync::Arc::ptr_eq(&source.book, &Book::bundled()));
    assert!(Book::parse(&" ".repeat(256 * 1024 + 1)).is_err());
}
