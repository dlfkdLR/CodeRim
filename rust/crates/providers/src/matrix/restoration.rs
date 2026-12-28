//! Restore the semantics of the first 35 dashboard services. Synthetic HTTP
//! replies and temporary usage summaries are processed through production
//! dispatch, privacy checks and the snapshot validator. No service is called.
use super::*;
use coderim_contracts::{State, Window};
use serde_json::json;
use std::{fs, time::UNIX_EPOCH};

const PRIVATE: &str = "fixture-private-api-value";
const NOW: u64 = 1_768_478_400;

fn sample(id: &str, index: usize) -> Value {
    HTTP_FIXTURES
        .iter()
        .flat_map(|s| serde_json::from_str::<Vec<Value>>(s).unwrap())
        .filter(|row| row["id"] == id)
        .nth(index)
        .unwrap()
}
fn field<'a>(p: &'a Provider, id: &str) -> &'a Window {
    p.limits
        .windows
        .iter()
        .find(|w| w.id == id)
        .unwrap_or_else(|| panic!("Missing {id} in {} {:?}", p.id, p.limits.windows))
}
fn names(p: &Provider) -> Vec<&str> {
    p.limits
        .windows
        .iter()
        .map(|w| w.id.as_str())
        .filter(|s| *s != "report-source")
        .collect()
}
fn close(p: &Provider, id: &str, expected: f64) {
    let actual = field(p, id).used_percent.unwrap();
    assert!(
        (actual - expected).abs() < 1e-8,
        "{id} expected {expected}, got {actual}"
    );
}
async fn script(row: &Value) -> Result<Provider, Failure> {
    let req = request(row, Profile::Mac, PRIVATE);
    run(row, &req, PRIVATE, None).await
}
async fn report(id: &str, value: Value) -> Result<Provider, Failure> {
    let dir = tempfile::tempdir().unwrap();
    let mut req = Request::new(id, Profile::Mac, dir.path());
    let path = dir.path().join("usage.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(NOW))
        .unwrap();
    assert!(
        coderim_contracts::provider(id)
            .unwrap()
            .fields
            .iter()
            .any(|s| s == "quota_file")
    );
    assert!(connection::accepts(
        id,
        "quota_file",
        path.to_str().unwrap()
    ));
    assert!(!connection::accepts(id, "quota_file", "summary.json"));
    req.config
        .insert("quota_file".into(), path.to_str().unwrap().into());
    // Saved credentials must never trigger a fallback request while a report
    // is explicitly selected, even if the file is malformed.
    req.config.insert("token".into(), PRIVATE.into());
    let result = run(&json!({"calls":[]}), &req, PRIVATE, None).await;
    if let Ok(p) = &result {
        assert_eq!(p.limits.updated_at.unwrap().as_second(), NOW as i64);
        assert!(!format!("{p:?}").contains(&path.to_string_lossy().to_string()));
    }
    result
}

#[tokio::test]
async fn copilot_uses_real_month_lengths_only_at_known_boundaries() {
    let mut row = fixture_by_id("copilot");
    for (reset, days) in [
        ("2024-03-01", 29),
        ("2026-03-01T00:00:00Z", 28),
        ("2026-04-01", 31),
        ("2026-03-02", 0),
        ("2026-04-01T12:00:00Z", 0),
    ] {
        row["calls"][0]["body"]["quota_reset_date_utc"] = json!(reset);
        let p = script(&row).await.unwrap();
        assert_eq!(
            p.limits.headline_id.as_deref(),
            Some("premium_interactions")
        );
        let m = field(&p, "premium_interactions");
        assert_eq!(m.duration_minutes, days * 1440);
        assert_eq!(m.remaining_count, Some(3));
        assert_eq!(m.used_percent, Some(85.));
        assert_eq!(field(&p, "suggestions").used_percent, None);
        assert_eq!(field(&p, "suggestions").duration_minutes, 0);
    }
}

#[tokio::test]
async fn cursor_distinguishes_explicit_unlimited_zero_and_absent_usage() {
    let p = report("cursor", json!({"isUnlimited":true})).await.unwrap();
    assert_eq!(names(&p), ["unlimited"]);
    assert_eq!(field(&p, "unlimited").used_percent, None);
    assert_eq!(
        field(&p, "unlimited").display_value.as_deref(),
        Some("Unlimited")
    );
    let p = report(
        "cursor",
        json!({"isUnlimited":true,"individualUsage":{
        "plan":{"autoPercentUsed":0},
        "onDemand":{"enabled":true,"used":500,"limit":2000}
    },"teamUsage":{"onDemand":{"enabled":true,"used":800,"limit":10000}}}),
    )
    .await
    .unwrap();
    assert_eq!(names(&p), ["auto", "on_demand", "team_on_demand"]);
    close(&p, "auto", 0.);
    close(&p, "on_demand", 25.);
    close(&p, "team_on_demand", 8.);
    assert!(
        report("cursor", json!({"individualUsage":{}}))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn grok_favors_overall_credits_and_keeps_first_product_alias() {
    let p = report(
        "grok",
        json!({"config":{"creditUsagePercent":15,
        "productUsage":[{"product":"GrokBuild","usagePercent":40}]}}),
    )
    .await
    .unwrap();
    assert_eq!(names(&p), ["credits"]);
    close(&p, "credits", 15.);
    let p = report(
        "grok",
        json!({"config":{"productUsage":[
        {"product":"GrokBuild","usagePercent":40},{"product":"GrokCode","usagePercent":0}]}}),
    )
    .await
    .unwrap();
    assert_eq!(names(&p), ["credits", "GrokCode"]);
    close(&p, "credits", 40.);
    close(&p, "GrokCode", 0.);
}

#[tokio::test]
async fn weekly_go_remaining_commandcode_and_zero_ollama_have_different_units() {
    let mut row = fixture_by_id("opencode");
    row["calls"][0]["body"] = json!({"usage":{"weekly":{"percent":42}}});
    let p = script(&row).await.unwrap();
    assert_eq!(p.plan.as_deref(), Some("Go"));
    assert_eq!(p.limits.headline_id.as_deref(), Some("weekly"));
    assert_eq!(field(&p, "weekly").duration_minutes, 10080);
    let mut row = fixture_by_id("commandcode");
    row["calls"][3]["body"] = json!({});
    let p = script(&row).await.unwrap();
    assert_eq!(field(&p, "credits").used_percent, None);
    assert_eq!(
        field(&p, "credits").display_value.as_deref(),
        Some("15.00 credits")
    );
    let mut row = fixture_by_id("ollama");
    row["calls"][0]["body"] = json!({"limits":{"weekly":{"usage":0},"session":{"usage":0.6}}});
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.headline_id.as_deref(), Some("weekly"));
    close(&p, "weekly", 0.);
    let mut row = fixture_by_id("ollama-local");
    row["calls"][0]["body"] = json!({"models":[{"model":"q","size":1048576},{"model":"q","size_vram":2097152},{"model":"p","size":3145728}]});
    let p = script(&row).await.unwrap();
    assert_eq!(field(&p, "loaded").used_count, Some(3));
    assert_eq!(names(&p), ["loaded", "model.p", "model.q"]);
    assert_eq!(field(&p, "model.q").display_value.as_deref(), Some("2 MB"));
    assert!(p.limits.windows.iter().all(|w| w.used_percent.is_none()));
}

#[tokio::test]
async fn glm_order_is_independent_of_wire_order() {
    let p = report(
        "glm",
        json!({"data":{"level":"Pro","limits":[
            {"type":"TIME_LIMIT","percentage":85},
            {"type":"TOKENS_LIMIT","unit":6,"number":1,"percentage":65},
            {"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":0,"currentValue":0}
        ]}}),
    )
    .await
    .unwrap();
    assert_eq!(names(&p), ["5 hours", "1 weeks", "MCP (1 month)"]);
    assert_eq!(p.plan.as_deref(), Some("Pro"));
    close(&p, "5 hours", 0.);
    assert_eq!(field(&p, "1 weeks").duration_minutes, 10080);
    assert_eq!(field(&p, "5 hours").used_count, Some(0));
}

#[tokio::test]
async fn antigravity_and_gemini_have_separate_domains_and_resets() {
    let mut payload = json!({"response":{"groups":[{"displayName":"Plan A","buckets":[
        {"bucketId":"shared","displayName":"Shared Remaining","window":"weekly","remainingFraction":0.05,"resetTime":"2026-01-21T00:00:00Z"},
        {"bucketId":"none","displayName":"Missing"}]}]},
        "buckets":[{"modelId":"gemini-flash-lite","remainingFraction":0.1},
        {"modelId":"gemini-flash","remainingFraction":0.3},
        {"modelId":"gemini-pro-fast","remainingFraction":0.4,"resetTime":"2026-01-16T01:00:00Z"},
        {"modelId":"gemini-pro","remainingFraction":0.8,"resetTime":"2026-01-16T02:00:00Z"}]});
    let ide = report("gemini", payload.clone()).await.unwrap();
    assert_eq!(ide.limits.headline_id.as_deref(), Some("group.shared"));
    let group = field(&ide, "group.shared");
    assert_eq!(group.name, "Shared");
    assert_eq!(group.group.as_deref(), Some("Plan A"));
    assert_eq!(group.duration_minutes, 10080);
    assert_eq!(group.resets_at.unwrap().to_string(), "2026-01-21T00:00:00Z");
    assert_eq!(names(&ide).len(), 5);
    assert_eq!(field(&ide, "gemini-pro").duration_minutes, 0);
    payload["buckets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"modelId":"gemini-flash-small","remainingFraction":0.7}));
    let cli = report("gemini-cli", payload).await.unwrap();
    assert_eq!(
        names(&cli),
        [
            "family.0",
            "gemini-pro-fast",
            "gemini-pro",
            "family.1",
            "gemini-flash",
            "gemini-flash-small",
            "gemini-flash-lite"
        ]
    );
    close(&cli, "family.0", 60.);
    close(&cli, "family.1", 70.);
    assert_eq!(
        field(&cli, "family.0").resets_at,
        field(&cli, "gemini-pro-fast").resets_at
    );
    assert_eq!(
        field(&cli, "gemini-flash-lite").group.as_deref(),
        Some("Flash Lite")
    );
    assert_eq!(field(&cli, "family.1").duration_minutes, 1440);
}

#[tokio::test]
async fn organization_costs_never_change_project_scope_on_failure() {
    let mut row = fixture_by_id("openai");
    row["config"]["api_key"] = json!(PRIVATE);
    row["config"]["history_days"] = json!("7");
    row["config"]["project_id"] = json!("project-fixture");
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.cost_usage.as_ref().unwrap().history_days, 7);
    let req = request(&row, Profile::Mac, PRIVATE);
    assert_eq!(
        run(&row, &req, PRIVATE, Some(Fault::Status(403))).await,
        Err(Failure::AccessDenied)
    );
    let mut balance = sample("openai", 1);
    balance["calls"][0]["body"]["grants"] = json!({"data":[
        {"expires_at":1_768_000_000},{"expires_at":1_768_900_000},{"expires_at":1_768_500_000}
    ]});
    let p = script(&balance).await.unwrap();
    assert_eq!(
        field(&p, "balance").resets_at.unwrap().as_second(),
        1_768_500_000
    );
}

#[tokio::test]
async fn azure_requires_explicit_consent_and_reports_only_verified_fields() {
    let mut row = fixture_by_id("azureopenai");
    let mut req = request(&row, Profile::Mac, PRIVATE);
    req.allow_paid = false;
    assert_eq!(
        run(&row, &req, PRIVATE, None).await,
        Err(Failure::PaidConsent)
    );
    row["calls"][0]["body"] = json!({"choices":[]});
    let p = script(&row).await.unwrap();
    assert!(field(&p, "deployment").name.ends_with("model"));
    assert_eq!(
        field(&p, "deployment").display_value.as_deref(),
        Some("Verified")
    );
    assert_eq!(field(&p, "deployment").used_percent, None);
}

#[tokio::test]
async fn clinepass_validates_every_known_duplicate_before_taking_last() {
    let mut row = fixture_by_id("clinepass");
    let a = json!({"type":"weekly","percentUsed":10});
    let b = json!({"type":"weekly","percentUsed":90});
    let bad = json!({"type":"weekly","percentUsed":40,"resetsAt":"invalid"});
    for (first, second) in [(&a, &bad), (&bad, &b)] {
        row["calls"][0]["body"]["data"]["limits"] = json!([first, second]);
        assert_eq!(script(&row).await, Err(Failure::Invalid));
    }
    row["calls"][0]["body"]["data"]["limits"] = json!([a,b,{"type":"unknown"}]);
    let p = script(&row).await.unwrap();
    assert_eq!(names(&p), ["weekly"]);
    close(&p, "weekly", 90.);
}

#[tokio::test]
async fn personal_and_team_token_plans_keep_distinct_periods() {
    let team = fixture_by_id("alibabatokenplan");
    let p = report("alibabatokenplan", team["calls"][0]["body"].clone())
        .await
        .unwrap();
    assert_eq!(names(&p), ["quota"]);
    assert_eq!(field(&p, "quota").duration_minutes, 43200);
    close(&p, "quota", 25.);
    let p = report(
        "alibabatokenplan",
        json!({
            "usage":{"per5HourPercentage":0.25,"per1WeekPercentage":0.7},
            "subscription":{"specCode":"pro"},
            "quotaConfig":{"pro":{"five_hour":100,"weekly":500}}
        }),
    )
    .await
    .unwrap();
    assert_eq!(names(&p), ["five-hour", "weekly"]);
    assert_eq!(field(&p, "five-hour").duration_minutes, 300);
    assert_eq!(field(&p, "weekly").duration_minutes, 10080);
    assert!(
        field(&p, "weekly")
            .display_value
            .as_deref()
            .unwrap()
            .contains("500")
    );
}

#[tokio::test]
async fn legacy_droid_does_not_assign_zero_or_a_sentinel_percentage() {
    let mut row = sample("factory", 1);
    row["calls"][2]["body"]["usage"] = json!({
        "standard":{"userTokens":123,"totalAllowance":i64::MAX,"usedRatio":0},
        "premium":{"userTokens":350,"totalAllowance":1000,"usedRatio":0}
    });
    let p = script(&row).await.unwrap();
    assert_eq!(field(&p, "standard").used_count, Some(123));
    assert_eq!(field(&p, "standard").used_percent, None);
    close(&p, "premium", 35.);
}

#[tokio::test]
async fn fireworks_keeps_first_currency_and_never_reassigns_a_missing_account() {
    let mut row = fixture_by_id("fireworks");
    let req = request(&row, Profile::Mac, PRIVATE);
    assert_eq!(
        run(&row, &req, PRIVATE, Some(Fault::Status(404))).await,
        Err(Failure::NeedsAuth)
    );
    row["calls"][0]["body"]["lineItems"] = json!([
        {"totalCost":{"units":"2","nanos":750000000,"currencyCode":"USD"}},
        {"totalCost":{"units":"9","nanos":100000000,"currencyCode":"EUR"}},
        {"totalCost":{"units":"1","nanos":250000000,"currencyCode":"USD"}},
        {"totalCost":{"units":"3"}}
    ]);
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "spend").display_value.as_deref(),
        Some("4.00 USD")
    );
    assert_eq!(
        field(&p, "spend.EUR").display_value.as_deref(),
        Some("9.10 EUR")
    );
    assert!(p.limits.windows.iter().all(|w| w.used_percent.is_none()));
}

#[tokio::test]
async fn devin_balance_without_a_window_is_not_a_verified_quota() {
    let mut row = fixture_by_id("devin");
    row["calls"][0]["body"] =
        json!({"hide_daily_quota":true,"daily_percentage":50,"overage_balance_cents":123});
    let p = script(&row).await.unwrap();
    assert_eq!(names(&p), ["balance"]);
    assert_eq!(field(&p, "balance").used_percent, None);
    assert_eq!(
        field(&p, "balance").display_value.as_deref(),
        Some("1.23 USD")
    );
}

#[tokio::test]
async fn minimax_combines_service_windows_with_bounded_local_billing_history() {
    let row = fixture_by_id("minimax");
    let mut data = row["calls"][0]["body"].clone();
    data["data"]["billing"] = json!({"total_cnt":9,"charge_records":[
        {"created_at":NOW*1000,"model":"M3","method":"messages","result":"SUCCESS","consume_token":300,"consume_cash_after_voucher":"0.25","consume_cash":"0.30","currency":"USD"},
        {"created_at":NOW-86400,"model":"M2","method":"chat","consume_input_token":45,"consume_output_token":55,"consume_cash":"0.1","currency":"CNY"},
        {"created_at":NOW-2*86400,"model":"M3","method":"messages","consume_token":50,"consume_cash":"0.20","currency":"USD"},
        {"created_at":NOW,"model":"M9","result":"FAILED","consume_token":20000},
        {"created_at":NOW+1,"model":"future","consume_token":999}
    ]});
    let p = report("minimax", data).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(p.limits.headline_id.as_deref(), Some("MiniMax-M3.interval"));
    close(&p, "MiniMax-M3.interval", 40.);
    assert_eq!(field(&p, "billing-today-tokens").used_count, Some(300));
    assert_eq!(field(&p, "billing-30d-tokens").used_count, Some(450));
    assert_eq!(field(&p, "billing-top-model").used_count, Some(350));
    assert_eq!(field(&p, "billing-model-count").used_count, Some(2));
    assert_eq!(
        field(&p, "billing-30d-cash-USD").display_value.as_deref(),
        Some("0.45 USD")
    );
    assert_eq!(
        field(&p, "billing-30d-cash-CNY").display_value.as_deref(),
        Some("0.10 CNY")
    );
    assert_eq!(
        field(&p, "billing-today-cash-USD").display_value.as_deref(),
        Some("0.25 USD")
    );
}

#[tokio::test]
async fn kimi_variable_session_and_monthly_total_are_not_duplicate_quota_rows() {
    let mut data = json!({"usages":[
        {"scope":"FEATURE_OTHER","detail":{"limit":50,"used":45}},
        {"scope":"FEATURE_CODING","detail":{"limit":100,"used":30,"resetTime":NOW+86400},
            "limits":[{"window":{"duration":3,"timeUnit":"TIME_UNIT_HOUR"},"detail":{"limit":15,"remaining":6}}]}
        ],
        "subscriptionBalance":{"feature":"FEATURE_OMNI","type":"SUBSCRIPTION","amountUsedRatio":0.2},
        "ratelimitCode7d":{"enabled":true,"ratio":0.3,"resetTime":NOW+86460}
    });
    let p = report("kimi", data.clone()).await.unwrap();
    assert_eq!(names(&p), ["limit_7d", "window.180", "limit_month_total"]);
    close(&p, "limit_7d", 30.);
    close(&p, "window.180", 60.);
    close(&p, "limit_month_total", 20.);
    data["ratelimitCode7d"]["ratio"] = json!(0.7);
    let p = report("kimi", data.clone()).await.unwrap();
    close(&p, "code-weekly", 70.);
    data["subscriptionBalance"]["feature"] = json!("FEATURE_CODING");
    let p = report("kimi", data).await.unwrap();
    assert!(!names(&p).contains(&"limit_month_total"));
}

#[tokio::test]
async fn kilo_base_credits_take_precedence_without_double_counting_pass_bonus() {
    let mut row = fixture_by_id("kilo");
    let payload = &mut row["calls"][0]["body"];
    payload[1]["result"]["data"]["json"]["subscription"]["nextBillingAt"] = json!(NOW + 86400);
    payload
        .as_array_mut()
        .unwrap()
        .push(json!({"result":{"data":{"json":{"enabled":true}}}}));
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.headline_id.as_deref(), Some("credits"));
    assert_eq!(names(&p), ["credits", "pass", "bonus", "auto-top-up"]);
    close(&p, "credits", 60.);
    close(&p, "pass", 20.);
    assert_eq!(
        field(&p, "pass").resets_at.unwrap().as_second(),
        NOW as i64 + 86400
    );
    assert_eq!(
        field(&p, "auto-top-up").display_value.as_deref(),
        Some("Enabled")
    );
    assert_eq!(
        field(&p, "bonus").display_value.as_deref(),
        Some("5.00 USD")
    );
}

#[tokio::test]
async fn kiro_cli_separates_plan_bonus_overage_and_context() {
    let p=report("kiro",json!({
        "usage":"Estimated Usage | resets on 2026-02-01 | KIRO PRO\nBonus credits: 45.53/2000 credits used, expires in 19 days\n\u{1b}[1mCredits\u{1b}[0m (1000.00 of 1000 covered in plan)\nOverages: Enabled billed at $0.04 per request\nCredits used: 40.29\nEst. cost: $1.61 USD\nTo manage your plan navigate to https://app.kiro.dev/account/usage",
        "context":"Context window: 1.3% used (estimated)\n█ Context files 0.5% (estimated)\n█ Tools 0.8% (estimated)\n█ Kiro responses 0.0% (estimated)\n█ Your prompts 0.0% (estimated)"
    })).await.unwrap();
    assert_eq!(p.plan.as_deref(), Some("KIRO PRO"));
    close(&p, "credits", 100.);
    close(&p, "bonus", 45.53 / 2000. * 100.);
    assert_eq!(
        field(&p, "bonus").resets_at.unwrap().as_second(),
        NOW as i64 + 19 * 86400
    );
    assert_eq!(
        field(&p, "charges").display_value.as_deref(),
        Some("1.61 USD")
    );
    assert_eq!(
        field(&p, "overage").display_value.as_deref(),
        Some("40.29 credits")
    );
    assert_eq!(
        field(&p, "context.promptsPercent").display_value.as_deref(),
        Some("0%")
    );
    assert_eq!(
        field(&p, "context.totalPercentUsed")
            .display_value
            .as_deref(),
        Some("1.3%")
    );
    assert!(
        p.limits
            .windows
            .iter()
            .filter(|w| w.id.starts_with("context."))
            .all(|w| w.used_percent.is_none())
    );
}

#[tokio::test]
async fn kiro_combined_usage_is_never_charged_to_both_pools() {
    let mut row = fixture_by_id("kiro");
    let data = &mut row["calls"][0]["body"];
    data["subscriptionInfo"] = json!({"subscriptionTitle":"Kiro Plus"});
    data["usageBreakdownList"][0]["bonuses"] = json!([
        {"currentUsageWithPrecision":4,"usageLimitWithPrecision":20,"expiresAt":NOW+86400}
    ]);
    let p = script(&row).await.unwrap();
    assert_eq!(p.plan.as_deref(), Some("Kiro Plus"));
    assert_eq!(field(&p, "credits").used_percent, None);
    assert_eq!(
        field(&p, "credits").display_value.as_deref(),
        Some("15.00 used · 50.00 plan allowance")
    );
    close(&p, "bonus", 20.);
}

#[tokio::test]
async fn augment_reports_preserve_missing_limits_and_distinguish_monthly_base() {
    let mut row = fixture_by_id("augment");
    row["calls"][0]["body"] = json!({"usageUnitsRemaining":75});
    row["calls"][1]["status"] = json!(503);
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "credits").used_percent, None);
    assert_eq!(
        field(&p, "credits").display_value.as_deref(),
        Some("75 credits remaining")
    );
    let p=report("augment",json!({"usage":"Max Plan 450,000 credits / month\n11,657 remaining · 953,170 / 964,827 credits used\n2 days remaining in this billing cycle (ends 2/8/2026)"})).await.unwrap();
    close(&p, "credits", 953170. / 964827. * 100.);
    assert!(field(&p, "credits").resets_at.is_some());
    let p = report(
        "augment",
        json!({"usage":"319,054 credits remaining    Max Plan\n450,000 credits / month"}),
    )
    .await
    .unwrap();
    close(&p, "credits", 130946. / 450000. * 100.);
}

#[tokio::test]
async fn independent_amounts_resets_and_regions_do_not_invent_utilization() {
    let p = script(&fixture_by_id("manus")).await.unwrap();
    assert!(p.limits.windows.iter().all(|w| w.resets_at.is_none()));
    let p = script(&sample("moonshot", 1)).await.unwrap();
    assert_eq!(field(&p, "cash-deficit").unit.as_deref(), Some("CNY"));
    assert!(p.limits.windows.iter().all(|w| w.used_percent.is_none()));
    let p = script(&sample("opencode-zen", 1)).await.unwrap();
    assert_ne!(field(&p, "monthly-spend").duration_minutes, 300);
    let mut row = fixture_by_id("vertexai");
    row["calls"][1]["body"]["timeSeries"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    assert!(script(&row).await.is_err());
    let mut row = fixture_by_id("t3chat");
    row["calls"][0]["body"][0]["result"]["data"]["json"] = json!({"usageMonthPercentage":6});
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.windows.len(), 1);
    assert_ne!(p.limits.windows[0].duration_minutes, 240);
}

#[tokio::test]
async fn amp_subscription_beats_free_and_keeps_exact_renewal_and_workspaces() {
    let p=report("amp",json!({"displayText":
        "Amp Free: $5 / $10 remaining (replenishes +$0.50/hour)\nAmp Max Tier: agent usage $32 of $100 remaining - period 2026-01-01 to 2026-02-01 - orb usage 8h of 32h a1.small orb hours remaining - resets upon renewal in 10 days\nWorkspace Aurora: $20 remaining\nWorkspace Atlas: $3 remaining"
    })).await.unwrap();
    assert_eq!(
        names(&p),
        ["agent", "orb", "free", "workspace", "workspace.2"]
    );
    assert_eq!(p.plan.as_deref(), Some("Max"));
    close(&p, "agent", 68.);
    close(&p, "orb", 75.);
    close(&p, "free", 50.);
    assert_eq!(field(&p, "agent").duration_minutes, 31 * 1440);
    assert_eq!(
        field(&p, "orb").resets_at.unwrap().to_string(),
        "2026-02-01T00:00:00Z"
    );
    assert_eq!(field(&p, "free").duration_minutes, 20 * 60);
    assert_eq!(field(&p, "workspace").name, "Workspace Aurora");
    assert_eq!(field(&p, "workspace.2").name, "Workspace Atlas");
    let p=report("amp",json!({"displayText":
        "Amp Free: 75% remaining today (resets daily)\nSubscription Standard: 80% other usage and 20% orb usage remaining - resets upon renewal in 3 days"
    })).await.unwrap();
    assert_eq!(names(&p), ["other", "orb", "free"]);
    assert_eq!(
        field(&p, "other").resets_at.unwrap().as_second(),
        NOW as i64 + 3 * 86400
    );
    close(&p, "other", 20.);
    close(&p, "orb", 80.);
    let echoed = json!({"displayText":format!("Workspace {PRIVATE}: $12 remaining")});
    assert_eq!(report("amp", echoed).await, Err(Failure::Invalid));
}

#[tokio::test]
async fn synthetic_respects_wire_priority_and_evidence_for_spend() {
    let mut row = fixture_by_id("synthetic");
    row["calls"][0]["body"] = json!({
        "weeklyTokenLimit":{"percentRemaining":0.85,"maxCredits":"$100.00","remainingCredits":78,"renewsAt":NOW+86400},
        "rollingFiveHourLimit":{"usedPercent":0.25},
        "search":{"hourly":{"usedPercent":70,"requests":7}}
    });
    let p = script(&row).await.unwrap();
    assert_eq!(
        names(&p),
        [
            "rollingFiveHourLimit",
            "weeklyTokenLimit",
            "search",
            "weekly-cost"
        ]
    );
    close(&p, "rollingFiveHourLimit", 25.);
    close(&p, "weeklyTokenLimit", 15.);
    close(&p, "search", 70.);
    assert_eq!(field(&p, "search").used_count, Some(7));
    assert_eq!(field(&p, "search").duration_minutes, 60);
    assert_eq!(field(&p, "weekly-cost").used_percent, None);
    assert_eq!(
        field(&p, "weekly-cost").display_value.as_deref(),
        Some("22.00 / 100.00 USD")
    );
    row["calls"][0]["body"]["weeklyTokenLimit"] = json!({"usedPercent":1});
    let p = script(&row).await.unwrap();
    assert!(!names(&p).contains(&"weekly-cost"));
    close(&p, "weeklyTokenLimit", 100.);
}

#[tokio::test]
async fn openrouter_costs_match_deduplicated_activity_and_key_period() {
    let mut row = sample("openrouter", 1);
    row["calls"][1]["body"]["data"] = json!({"usage":125,"limit":40,"limit_reset":"monthly","rate_limit":{"requests":30,"interval":"60s"}});
    let p = script(&row).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "activity-tokens").used_count, Some(44));
    assert_eq!(field(&p, "activity-requests").used_count, Some(3));
    assert_eq!(
        field(&p, "account-credits").display_value.as_deref(),
        Some("20.00 USD")
    );
    assert_eq!(
        field(&p, "account-usage").display_value.as_deref(),
        Some("5.00 USD")
    );
    assert_eq!(
        field(&p, "key-limit").display_value.as_deref(),
        Some("40.00 USD")
    );
    assert_eq!(
        field(&p, "lifetime").display_value.as_deref(),
        Some("125.00 USD")
    );
    assert_eq!(
        field(&p, "rate").display_value.as_deref(),
        Some("30 requests / 60s")
    );
    assert!(p.limits.windows.iter().all(|w| w.used_percent.is_none()));
    assert!(!names(&p).contains(&"spend"));
}

#[tokio::test]
async fn every_documented_local_usage_format_runs_without_a_network_call() {
    let commands: Vec<_> = coderim_contracts::catalog()
        .iter()
        .take(35)
        .filter(|p| p.id != "jetbrains" && p.fields.iter().any(|k| k == "quota_file"))
        .collect();
    let examples = include_str!("../../usage-reports.md")
        .lines()
        .filter(|s| s.starts_with("| ") && s.contains("| `{"));
    let mut checked = BTreeSet::new();
    for line in examples {
        let title = line.split('|').nth(1).unwrap().trim();
        let id = if title == "Gemini CLI" {
            "gemini-cli"
        } else {
            commands
                .iter()
                .find(|p| p.name == title)
                .unwrap_or_else(|| panic!("unregistered example {title}"))
                .id
                .as_str()
        };
        let usage: Value = serde_json::from_str(line.split('`').nth(1).unwrap()).unwrap();
        let p = report(id, usage)
            .await
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_eq!(p.limits.state, State::Ready, "{id}");
        assert!(checked.insert(id));
        assert!(report(id, json!({})).await.is_err());
    }
    assert_eq!(commands.len(), 11);
    assert_eq!(checked.len(), commands.len());
}

#[tokio::test]
async fn kilo_zero_is_explicit_exhaustion_while_missing_total_is_balance_only() {
    let mut row = fixture_by_id("kilo");
    row["calls"][0]["body"][0]["result"]["data"]["json"]["creditBlocks"] =
        json!([{"amount_mUsd":0,"balance_mUsd":0}]);
    let p = script(&row).await.unwrap();
    close(&p, "credits", 100.);
    let p = script(&sample("kilo", 1)).await.unwrap();
    assert_eq!(field(&p, "credits").used_percent, None);
}
