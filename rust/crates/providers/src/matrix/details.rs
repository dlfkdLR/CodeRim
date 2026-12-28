//! The same scripted transport as the catalog matrix, plus explicitly selected
//! local reports in throwaway directories. No system account or tool is read.
use super::*;
use coderim_contracts::{State, Window};
use serde_json::json;
use std::{fs, time::UNIX_EPOCH};

const MARKER: &str = "private-fixture-authorization";
const NOW: u64 = 1_768_478_400;

async fn measure(row: &Value) -> Provider {
    let req = request(row, Profile::Mac, MARKER);
    run(row, &req, MARKER, None).await.unwrap()
}

fn field<'a>(p: &'a Provider, id: &str) -> &'a Window {
    p.limits
        .windows
        .iter()
        .find(|w| w.id == id)
        .unwrap_or_else(|| panic!("Missing {id} from {} {:?}", p.id, p.limits.windows))
}

fn save(req: &mut Request, key: &str, val: Value) -> PathBuf {
    let path = req.data_root.join(format!("{key}.json"));
    fs::write(&path, serde_json::to_vec(&val).unwrap()).unwrap();
    select(req, key, &path, NOW);
    path
}

fn select(req: &mut Request, key: &str, path: &Path, at: u64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(at))
        .unwrap();
    let raw = path.to_str().unwrap();
    assert!(connection::accepts(&req.id, key, raw));
    req.config.insert(key.to_owned(), raw.to_owned());
}

async fn local(req: &Request) -> Result<Provider, Failure> {
    run(&json!({"calls":[]}), req, MARKER, None).await
}

fn no_limits(p: &Provider) {
    assert!(
        p.limits
            .windows
            .iter()
            .all(|w| w.used_percent.is_none() && w.resets_at.is_none())
    );
}

#[tokio::test]
async fn windsurf_reads_only_the_selected_cached_plan_and_preserves_reset_dates() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("windsurf", Profile::Mac, tmp.path());
    let path = tmp.path().join("Windsurf/User/globalStorage/state.vscdb");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value BLOB);")
        .unwrap();
    db.execute("INSERT INTO ItemTable VALUES('unrelated',?1)", [MARKER])
        .unwrap();
    let body = json!({"planName":"Pilot","quotaUsage":{"dailyRemainingPercent":62.5,"dailyResetAtUnix":NOW+100,"weeklyRemainingPercent":0,"weeklyResetAtUnix":NOW+604800}});
    let binary: Vec<u8> = body
        .to_string()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    db.execute(
        "INSERT INTO ItemTable VALUES('windsurf.settings.cachedPlanInfo',?1)",
        [binary],
    )
    .unwrap();
    drop(db);
    select(&mut req, "quota_file", &path, NOW);
    let before = fs::read(&path).unwrap();
    let p = local(&req).await.unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(p.plan.as_deref(), Some("Pilot"));
    assert_eq!(field(&p, "daily").used_percent, Some(37.5));
    assert_eq!(field(&p, "weekly").used_percent, Some(100.));
    assert_eq!(
        field(&p, "weekly").resets_at.unwrap().as_second(),
        (NOW + 604800) as i64
    );
    assert!(!format!("{p:?}").contains(MARKER));
    assert!(!connection::accepts(
        "windsurf",
        "quota_file",
        tmp.path().join("state.vscdb").to_str().unwrap()
    ));
    save(
        &mut req,
        "quota_file",
        json!({"usage":{"messages":500,"remainingMessages":50,"usedFlowActions":55,"flowActions":50,"remainingFlexCredits":2},"endTimestamp":NOW-1}),
    );
    let p = local(&req).await.unwrap();
    assert_eq!(field(&p, "messages").used_count, Some(450));
    assert!((field(&p, "actions").used_percent.unwrap() - 110.).abs() < 1e-6);
    assert_eq!(field(&p, "credits").remaining_count, Some(2));
    assert_eq!(p.limits.state, State::Stale);
}

#[tokio::test]
async fn local_mimo_preserves_freshness_zero_and_missing_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("mimo", Profile::Mac, tmp.path());
    assert!(!connection::accepts("mimo", "quota_file", "relative.json"));
    let mut report = json!({"windows":{"today":{"input":"2","output":3,"cache_read":5,"cache_create":7},"week":{"input":0}},"sessions_scanned":3});
    let path = save(&mut req, "quota_file", report.clone());
    let p = local(&req).await.unwrap();
    no_limits(&p);
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "today").used_count, Some(17));
    assert_eq!(field(&p, "week").used_count, Some(0));
    assert_eq!(field(&p, "sessions").used_count, Some(3));
    assert!(!p.limits.windows.iter().any(|w| w.id == "all_time"));
    report["windows"]["all_time"] = json!({"input":40});
    report["updated_at"] = json!("2026-01-13T00:00:00Z");
    save(&mut req, "quota_file", report);
    let p = local(&req).await.unwrap();
    assert_eq!(p.limits.state, State::Stale);
    assert_eq!(
        p.limits.updated_at.unwrap().to_string(),
        "2026-01-13T00:00:00Z"
    );
    select(&mut req, "quota_file", &path, NOW + 3600);
    assert_eq!(local(&req).await.err(), Some(Failure::Invalid));
    fs::remove_file(path).unwrap();
    assert_eq!(local(&req).await.err(), Some(Failure::Unavailable));
    req.cancelled.store(true, Ordering::Release);
    assert_eq!(local(&req).await.err(), Some(Failure::Cancelled));
}

#[tokio::test]
async fn groq_daily_activity_includes_cache_once_and_uses_latest_reported_day() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("groq", Profile::Mac, tmp.path());
    let mut data = vec![
        json!({"organization_name":MARKER,"model":"large-1","timestamp":NOW-86400,"num_requests":4,"n_context_tokens_total":100,"n_non_cached_context_tokens_total":75,"n_generated_tokens_total":11,"cost":0.65}),
        json!({"model":"large-1","timestamp":NOW-86400,"num_requests":1,"n_generated_tokens_total":8}),
        json!({"timestamp":NOW-32*86400,"num_requests":100000,"cost":10}),
    ];
    for i in 0..21 {
        data.push(json!({"model":format!("model-{i}"),"timestamp":NOW-2*86400,"num_requests":1,"n_generated_tokens_total":1}));
    }
    save(&mut req, "quota_file", json!({"data":data}));
    let p = local(&req).await.unwrap();
    no_limits(&p);
    assert_eq!(p.limits.state, State::Stale);
    assert_eq!(field(&p, "report-tokens").used_count, Some(140));
    assert_eq!(field(&p, "report-requests").used_count, Some(26));
    assert_eq!(field(&p, "report-cached").used_count, Some(25));
    assert_eq!(field(&p, "report-day-tokens").used_count, Some(119));
    assert_eq!(
        field(&p, "report-model-1-tokens").group.as_deref(),
        Some("large-1")
    );
    assert_eq!(
        p.limits
            .windows
            .iter()
            .filter(|w| w.id.starts_with("report-model-") && w.id.ends_with("-tokens"))
            .count(),
        20
    );
    assert!(!format!("{p:?}").contains(MARKER));
    let chart = p.limits.cost_usage.unwrap();
    assert_eq!(chart.window_end.unwrap().to_string(), "2026-01-14");
    assert_eq!(chart.entries.len(), 22);
    assert_eq!(
        chart.entries.iter().filter_map(|e| e.cost).sum::<f64>(),
        0.65
    );
    assert_eq!(
        chart.entries.iter().filter(|e| e.cost.is_none()).count(),
        21
    );
}

#[tokio::test]
async fn deepseek_monthly_reports_never_count_total_twice_or_mix_currencies() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("deepseek", Profile::Mac, tmp.path());
    let block = |a: &str, b: &str| json!([{"date":"2026-01-15","data":[{"model":"DeepSeek","usage":[{"type":"PROMPT_CACHE_HIT_TOKEN","amount":a},{"type":"RESPONSE_TOKEN","amount":b},{"type":"REQUEST","amount":"9"}]}]}]);
    save(
        &mut req,
        "quota_file",
        json!({"code":0,"data":{"biz_code":0,"biz_data":{"days":block("21","5"),"total":block("21","5")[0]["data"]}}}),
    );
    let costs = save(
        &mut req,
        "cost_file",
        json!({"data":{"biz_data":[{"currency":"USD","days":block("1.00","0.02")},{"currency":"CNY","days":block("2","3.5")}]}}),
    );
    let p = local(&req).await.unwrap();
    no_limits(&p);
    assert_eq!(field(&p, "report-tokens").used_count, Some(26));
    assert_eq!(field(&p, "report-requests").used_count, Some(9));
    assert_eq!(
        field(&p, "report-cost-USD").display_value.as_deref(),
        Some("1.02 USD")
    );
    assert_eq!(
        field(&p, "report-cost-CNY").display_value.as_deref(),
        Some("5.50 CNY")
    );
    assert!(p.limits.cost_usage.is_none());
    fs::remove_file(costs).unwrap();
    let p = local(&req).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "report-tokens").used_count, Some(26));
}

#[tokio::test]
async fn deepseek_activity_can_supplement_a_balance_without_exposing_tracking_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("deepseek", Profile::Mac, tmp.path());
    let usage = save(
        &mut req,
        "quota_file",
        json!({"data":{"biz_data":{"series":[{"api_key":{"tracking_id":"private-id-1"},"model":"model-a","buckets":[{"time":NOW,"usage":{"PROMPT_CACHE_HIT_TOKEN":"2","PROMPT_CACHE_MISS_TOKEN":8,"RESPONSE_TOKEN":10,"REQUEST":3}}]},{"api_key":{"tracking_id":"private-id-2"},"model":"model-b","buckets":[{"time":NOW-86400,"usage":{"REQUEST":3}}]}]}}}),
    );
    save(
        &mut req,
        "cost_file",
        json!({"data":{"biz_data":{"data":[{"currency":"CNY","series":[{"api_key":{"tracking_id":"private-id-1"},"model":"model-a","buckets":[{"time":NOW,"cost":"0.25"}]}]}]}}}),
    );
    let row = fixture_by_id("deepseek");
    req.config.insert("api_key".to_owned(), MARKER.into());
    let p = run(&row, &req, MARKER, None).await.unwrap();
    no_limits(&p);
    assert_eq!(p.limits.headline_id.as_deref(), Some("USD"));
    assert_eq!(field(&p, "report-keys").used_count, Some(2));
    assert_eq!(field(&p, "report-requests").used_count, Some(6));
    assert_eq!(field(&p, "report-tokens").used_count, Some(20));
    assert!(!format!("{p:?}").contains("private-id"));
    let chart = p.limits.cost_usage.unwrap();
    assert_eq!(chart.currency, "CNY");
    let day = &chart.entries[1];
    assert_eq!(
        (day.input_tokens, day.output_tokens, day.requests, day.cost),
        (Some(10), Some(10), Some(3), Some(0.25))
    );
    fs::remove_file(usage).unwrap();
    req.config.remove("cost_file");
    let p = run(&row, &req, MARKER, None).await.unwrap();
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(p.limits.windows.len(), 2);
}

#[tokio::test]
async fn elevenlabs_and_warp_keep_usage_when_unlimited_or_uncapped() {
    let mut row = fixture_by_id("elevenlabs");
    row["calls"][0]["body"] = json!({"status":"past_due","tier":"pro","character_count":40,"next_character_count_reset_unix":NOW+120});
    let p = measure(&row).await;
    assert_eq!(p.plan.as_deref(), Some("pro · past_due"));
    let character = field(&p, "characters");
    assert_eq!(
        (
            character.used_count,
            character.used_percent,
            character.remaining_count
        ),
        (Some(40), None, None)
    );
    assert_eq!(character.resets_at.unwrap().as_second(), NOW as i64 + 120);
    let mut row = fixture_by_id("warp");
    let user = &mut row["calls"][0]["body"]["data"]["user"]["user"];
    user["requestLimitInfo"]["isUnlimited"] = json!(true);
    user["bonusGrants"][0]["expiration"] = json!(NOW - 20);
    user["workspaces"] = json!([{"bonusGrantsInfo":{"grants":[{"requestCreditsGranted":20,"requestCreditsRemaining":15,"expiration":NOW+100}]}}]);
    let p = measure(&row).await;
    assert_eq!(field(&p, "requests").used_percent, None);
    assert_eq!(field(&p, "requests").used_count, Some(13));
    assert_eq!(field(&p, "bonus").used_percent, Some(25.));
    assert_eq!(field(&p, "bonus").remaining_count, Some(15));
}

#[tokio::test]
async fn zed_elapsed_is_not_a_quota_and_perplexity_grants_do_not_invent_bonus() {
    let mut row = fixture_by_id("zed");
    row["calls"][0]["body"]["plan"]["usage"]["edit_predictions"]["limit"] = json!("unlimited");
    row["calls"][0]["body"]["plan"]["has_overdue_invoices"] = json!(true);
    let p = measure(&row).await;
    assert!(p.limits.windows.iter().all(|w| w.used_percent.is_none()));
    assert_eq!(field(&p, "edit-predictions").used_count, Some(25));
    assert_eq!(
        field(&p, "billing-elapsed").display_value.as_deref(),
        Some("46.8% elapsed")
    );
    assert_eq!(
        field(&p, "billing-elapsed").resets_at,
        field(&p, "edit-predictions").resets_at
    );
    assert_eq!(
        field(&p, "billing-status").display_value.as_deref(),
        Some("Overdue invoices")
    );
    let mut row = fixture_by_id("perplexity");
    let p = measure(&row).await;
    assert_eq!(
        field(&p, "bonus").display_value.as_deref(),
        Some("0 / 35 credits")
    );
    row["calls"][0]["body"] = json!({"credit_grants":[{"type":"purchased","amount_cents":100},{"type":"promotional","amount_cents":50,"expires_at_ts":NOW-1}],"total_usage_cents":20});
    let p = measure(&row).await;
    assert_eq!(p.limits.windows.len(), 1);
    assert_eq!(field(&p, "purchased").used_percent, Some(20.));
}

#[tokio::test]
async fn mimo_separates_granted_balance_and_abacus_keeps_zero_denominator_unknown() {
    let p = measure(&fixture_by_id("mimo")).await;
    for (id, v) in [
        ("cash", "20.00 CNY"),
        ("gift", "15.00 CNY"),
        ("balance", "35.00 CNY"),
    ] {
        assert_eq!(field(&p, id).display_value.as_deref(), Some(v));
        assert_eq!(field(&p, id).used_percent, None);
    }
    assert!(field(&p, "credits.0").used_percent.is_some());
    let mut row = fixture_by_id("abacus");
    row["calls"][0]["body"]["result"] = json!({"totalComputePoints":0,"computePointsLeft":0});
    row["calls"][1]["status"] = json!(503);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    no_limits(&p);
}

#[tokio::test]
async fn sakana_keeps_the_primary_limit_if_the_payg_tab_is_unavailable() {
    let mut row = fixture_by_id("sakana");
    row["calls"][0]["raw"] = json!(
        r#"<div data-slot="card-title"><span>Plus</span><span>$20 / mo</span></div><p>5-hour</p><p>25% used</p>"#
    );
    row["calls"][1]["raw"] = json!(
        r#"<h2>Usage</h2><span>Total: $1,230.50</span><button aria-label="Usage date range">Jan 1–15</button>"#
    );
    let p = measure(&row).await;
    assert_eq!(p.plan.as_deref(), Some("Plus · $20 / mo"));
    assert_eq!(
        field(&p, "period-spend").display_value.as_deref(),
        Some("1230.50 USD")
    );
    assert!(field(&p, "period-spend").name.contains("Jan 1–15"));
    row["calls"][1]["status"] = json!(503);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "fivehour").used_percent, Some(25.));
    assert_eq!(p.limits.windows.len(), 1);
}

#[tokio::test]
async fn deepinfra_separates_cycle_owed_available_and_monthly_statement() {
    let mut row = fixture_by_id("deepinfra");
    row["calls"][0]["body"] = json!({"recent":4.5,"limit":6,"suspended":true,"suspend_reason":"Billing overdue","stripe_balance":-1.});
    let p = measure(&row).await;
    assert_eq!(p.limits.headline_id.as_deref(), Some("billing-cycle"));
    assert_eq!(field(&p, "billing-cycle").used_percent, Some(75.));
    assert_eq!(
        field(&p, "balance").display_value.as_deref(),
        Some("0.00 USD")
    );
    assert_eq!(field(&p, "owed").display_value.as_deref(), Some("3.50 USD"));
    assert_eq!(
        field(&p, "suspended").display_value.as_deref(),
        Some("Billing overdue")
    );
    assert_eq!(
        field(&p, "month").display_value.as_deref(),
        Some("3.50 USD")
    );
    row["calls"][1]["status"] = json!(503);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "billing-cycle").used_percent, Some(75.));
    assert!(!p.limits.windows.iter().any(|w| w.id == "month"));
}

#[tokio::test]
async fn codebuff_crof_and_venice_distinguish_balances_access_and_caps() {
    let mut row = fixture_by_id("codebuff");
    row["calls"][0]["body"] = json!({"usage":2.5,"remainingBalance":15,"autoTopupEnabled":false});
    row["calls"][1]["body"]["rateLimit"]["weeklyResetsAt"] = json!(NOW + 60);
    let p = measure(&row).await;
    assert_eq!(field(&p, "credits").used_percent, None);
    assert_eq!(
        field(&p, "auto-topup").display_value.as_deref(),
        Some("Off")
    );
    assert_eq!(
        field(&p, "weekly").resets_at.unwrap().as_second(),
        NOW as i64 + 60
    );
    let mut row = fixture_by_id("crof");
    row["calls"][0]["body"]["requests_plan"] = json!(0);
    let p = measure(&row).await;
    assert_eq!(field(&p, "requests").used_percent, None);
    assert_eq!(
        field(&p, "requests").resets_at.unwrap().to_string(),
        "2026-01-16T06:00:00Z"
    );
    let mut row = fixture_by_id("venice");
    row["calls"][0]["body"] =
        json!({"canConsume":false,"consumptionCurrency":"usd","balances":{"diem":4.5,"usd":1.25}});
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(p.limits.headline_id.as_deref(), Some("usd"));
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "diem").display_value.as_deref(),
        Some("4.50 DIEM")
    );
    assert_eq!(
        field(&p, "consumption").display_value.as_deref(),
        Some("Consumption unavailable")
    );
}

#[tokio::test]
async fn llmproxy_top_three_sums_usage_once_and_ignores_past_resets() {
    let mut row = fixture_by_id("llmproxy");
    let mut providers = json!({});
    for i in 1..=4 {
        providers[format!("S{i}")] = json!({"total_requests":i,"tokens":{"input_cached":1,"input_uncached":2,"output":3},"approx_cost":1.25,"quota_groups":[{"remaining_percent":i*10,"reset_time":NOW+i-2}]});
    }
    row["calls"][0]["body"] = json!({"providers":providers});
    let p = measure(&row).await;
    assert_eq!(
        field(&p, "quota").resets_at.unwrap().as_second(),
        NOW as i64 + 1
    );
    assert_eq!(field(&p, "quota").used_percent, Some(90.));
    assert_eq!(field(&p, "requests").used_count, Some(10));
    assert_eq!(field(&p, "tokens").used_count, Some(24));
    assert_eq!(field(&p, "cost").display_value.as_deref(), Some("5.00 USD"));
    assert_eq!(
        field(&p, "provider-1-requests").group.as_deref(),
        Some("S4")
    );
    assert_eq!(field(&p, "provider-3-requests").used_count, Some(2));
    assert!(
        !p.limits
            .windows
            .iter()
            .any(|w| w.id.starts_with("provider-4"))
    );
}

#[tokio::test]
async fn qoder_preserves_explicit_rates_and_stepfun_does_not_invent_resets() {
    let mut row = fixture_by_id("qoder");
    row["calls"][0]["body"] = json!({"totalQuota":{"quotaSummary":{"usedValue":0,"limitValue":0}}});
    let p = measure(&row).await;
    no_limits(&p);
    row["calls"][0]["body"]["totalQuota"]["quotaSummary"]["usagePercentage"] = json!(14.5);
    assert_eq!(
        field(&measure(&row).await, "credits").used_percent,
        Some(14.5)
    );
    let mut row = fixture_by_id("stepfun");
    row["calls"][0]["body"]["weekly_usage_reset_time"] = Value::Null;
    let p = measure(&row).await;
    let week = field(&p, "weekly_usage_left_rate");
    assert_eq!(week.resets_at, None);
    assert!((week.used_percent.unwrap() - 20.).abs() < 1e-6);
}

fn project_calls(n: usize) -> Value {
    let projects: Vec<_> = (0..n)
        .map(|i| json!({"project_id":format!("org-{i}"),"name":format!("Audio {i}")}))
        .collect();
    let mut calls =
        vec![json!({"url":"https://api.deepgram.com/v1/projects","body":{"projects":projects}})];
    for i in 0..n.min(32) {
        calls.push(json!({"url":format!("https://api.deepgram.com/v1/projects/org-{i}/usage/breakdown"),"body":{"start":"2026-01-08","end":"2026-01-15T03:45:00Z","results":[{"requests":5,"tokens_in":1,"tokens_out":2,"tts_characters":3,"hours":0.25,"total_hours":0.5,"agent_hours":0.75}]}}));
    }
    json!({"id":"deepgram","calls":calls})
}

#[tokio::test]
async fn deepgram_separates_hours_tokens_tts_and_reports_project_scope() {
    let p = measure(&project_calls(1)).await;
    no_limits(&p);
    assert_eq!(p.plan.as_deref(), Some("Audio 0"));
    assert_eq!(
        field(&p, "period").display_value.as_deref(),
        Some("2026-01-08T00:00:00Z – 2026-01-15T03:45:00Z")
    );
    let p = measure(&project_calls(33)).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(p.plan.as_deref(), Some("32 projects · aggregation limit"));
    for (k, n) in [
        ("requests", 160),
        ("input", 32),
        ("output", 64),
        ("tts", 96),
    ] {
        assert_eq!(field(&p, k).used_count, Some(n));
    }
    for (k, s) in [
        ("audio", "8.00 hours"),
        ("billable", "16.00 hours"),
        ("agent", "24.00 hours"),
    ] {
        assert_eq!(field(&p, k).display_value.as_deref(), Some(s));
    }
    let mut row = project_calls(2);
    row["calls"][1]["status"] = json!(403);
    let p = measure(&row).await;
    assert_eq!(p.plan.as_deref(), Some("1 of 2 projects"));
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "requests").used_count, Some(5));
}

#[tokio::test]
async fn poe_reports_partial_at_five_pages_and_deduplicates_overlapping_utc_entries() {
    let mut row = fixture_by_id("poe");
    let base = "https://api.poe.com/usage/points_history?limit=100";
    row["calls"].as_array_mut().unwrap().truncate(1);
    for page in 0..5 {
        let url = if page == 0 {
            base.to_owned()
        } else {
            format!("{base}&starting_after=c{page}")
        };
        let points:Vec<_>=(0..100).map(|i|json!({"query_id":format!("q-{}",page*99+i),"creation_time":NOW-86400*page,"cost_points":2,"cost_usd":0.01,"bot_name":"Bot A","usage_type":"Message"})).collect();
        row["calls"].as_array_mut().unwrap().push(json!({"url":url,"body":{"data":points,"has_more":true,"next_cursor":format!("c{}",page+1)}}));
    }
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "today-requests").used_count, Some(100));
    assert_eq!(field(&p, "history-requests").used_count, Some(496));
    assert_eq!(
        field(&p, "week-cost").display_value.as_deref(),
        Some("4.96 USD")
    );
    assert_eq!(
        field(&p, "model-1").display_value.as_deref(),
        Some("992.00 points")
    );
    assert!(field(&p, "kind-1").name.contains("Message"));
    assert_eq!(
        p.limits
            .windows
            .iter()
            .filter(|w| w.id.starts_with("recent-"))
            .count(),
        3
    );
    assert_eq!(p.limits.cost_usage.unwrap().entries.len(), 496);
    let mut row = fixture_by_id("poe");
    row["calls"][1]["body"] = json!({"data":[{"creation_time":"2026-01-15T00:00:00Z","cost_points":3},{"creation_time":NOW-8*86400,"cost_points":7},{"creation_time":NOW-31*86400,"cost_points":10}]});
    let p = measure(&row).await;
    assert_eq!(field(&p, "today-requests").used_count, Some(1));
    assert_eq!(field(&p, "week-requests").used_count, Some(1));
    assert_eq!(field(&p, "history-requests").used_count, Some(2));
    assert!(p.limits.cost_usage.is_none());
}

#[tokio::test]
async fn inactive_chutes_and_blocked_neuralwatt_do_not_imply_full_quota_usage() {
    let mut row = fixture_by_id("chutes");
    row["calls"][0]["body"] = json!({"data":{"subscription":{"is_active":false}}});
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(
        field(&p, "subscription-status").display_value.as_deref(),
        Some("Inactive")
    );
    let p = measure(&fixture_by_id("neuralwatt")).await;
    assert_eq!(field(&p, "key").used_percent, None);
    assert_eq!(field(&p, "key").display_value.as_deref(), Some("Blocked"));
    assert_eq!(field(&p, "subscription").used_percent, Some(20.));
}

#[tokio::test]
async fn clawrouter_budget_and_actual_cost_remain_independent_in_cost_order() {
    let mut row = fixture_by_id("clawrouter");
    let routes:Vec<_>=(1..=22).map(|i|json!({"provider":format!("P{i}"),"actualCostMicros":i*1000,"requestCount":i,"totalTokens":i*8})).collect();
    row["calls"][0]["body"]["usage"]["providers"] = json!(routes);
    let p = measure(&row).await;
    assert_eq!(field(&p, "budget").used_percent, Some(25.));
    assert_eq!(
        field(&p, "actual").display_value.as_deref(),
        Some("2.30 USD")
    );
    assert_eq!(field(&p, "inputTokens").used_count, Some(90));
    assert_eq!(field(&p, "errorCount").used_count, Some(0));
    assert_eq!(field(&p, "route-1-cost").group.as_deref(), Some("P22"));
    assert_eq!(field(&p, "route-20-tokens").used_count, Some(24));
    assert!(
        !p.limits
            .windows
            .iter()
            .any(|v| v.id.starts_with("route-21"))
    );
    row["calls"][0]["body"]["budget"]["spentMicros"] = Value::Null;
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(p.limits.headline_id.as_deref(), Some("actual"));
}

#[tokio::test]
async fn longcat_uses_the_earliest_fuel_expiry_and_keeps_unknown_usage_unknown() {
    let mut row = fixture_by_id("longcat");
    row["calls"][1]["body"]["data"]["currentLot"]["consumedToken"] = Value::Null;
    row["calls"][2]["body"]["data"]["list"]
        .as_array_mut()
        .unwrap()
        .push(json!({"availableToken":50,"expireTime":NOW+100}));
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "tokens").used_count, None);
    assert_eq!(field(&p, "tokens").used_percent, None);
    assert_eq!(field(&p, "fuel").remaining_count, Some(150));
    assert_eq!(
        field(&p, "fuel").resets_at.unwrap().as_second(),
        NOW as i64 + 100
    );
}

#[tokio::test]
async fn sub2api_retains_independent_cost_totals_and_extra_reset() {
    let mut row = fixture_by_id("sub2api");
    let body = &mut row["calls"][0]["body"];
    body["usage"] = json!({"today":{"actual_cost":1.25,"requests":3,"total_tokens":190},"total":{"actual_cost":15.5,"requests":95,"total_tokens":12000}});
    body["rate_limits"][0]["reset_at"] = json!(NOW + 1800);
    let p = measure(&row).await;
    assert_eq!(
        field(&p, "5h").resets_at.unwrap().as_second(),
        NOW as i64 + 1800
    );
    assert_eq!(
        field(&p, "today-actual").display_value.as_deref(),
        Some("1.25 USD")
    );
    assert_eq!(
        field(&p, "total-actual").display_value.as_deref(),
        Some("15.50 USD")
    );
    assert_eq!(field(&p, "today-requests").used_count, Some(3));
    assert_eq!(field(&p, "total-total_tokens").used_count, Some(12000));
}

#[tokio::test]
async fn wayfinder_shows_five_routes_and_weighted_cumulative_latency() {
    let mut row = fixture_by_id("wayfinder");
    let routes = &mut row["calls"][2]["body"]["by_route"];
    for n in 1..=6 {
        routes[format!("R{n}")] = json!({"requests":n});
    }
    row["calls"][3]["raw"] = json!(
        "wayfinder_router_decision_latency_seconds_sum{route=\"a\"} 0.02\nwayfinder_router_decision_latency_seconds_count{route=\"a\"} 2\nwayfinder_router_decision_latency_seconds_sum{route=\"b\"} 0.10\nwayfinder_router_decision_latency_seconds_count{route=\"b\"} 8\n"
    );
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(
        field(&p, "decision").display_value.as_deref(),
        Some("12.00 ms")
    );
    assert_eq!(field(&p, "route-1").name, "R6");
    assert_eq!(field(&p, "route-5").used_count, Some(2));
    assert!(!p.limits.windows.iter().any(|w| w.id == "route-6"));
    assert_eq!(
        field(&p, "saved-percent").display_value.as_deref(),
        Some("25.00%")
    );
    assert_eq!(
        field(&p, "saved").display_value.as_deref(),
        Some("1.25 USD")
    );
    assert_eq!(field(&p, "tokens").used_count, Some(32000));
}

#[tokio::test]
async fn zenmux_unknown_balance_currency_does_not_erase_weekly_quotas() {
    let mut row = fixture_by_id("zenmux");
    row["calls"][0]["body"]["data"]["account_status"] = json!("suspended");
    row["calls"][1]["body"]["data"]["currency"] = json!("EUR");
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "account-status").display_value.as_deref(),
        Some("suspended")
    );
    assert_eq!(field(&p, "quota_7_day").used_percent, Some(25.));
    assert!(!p.limits.windows.iter().any(|w| w.id == "payg-balance"));
    row["calls"][1]["status"] = json!(403);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "quota_5_hour").remaining_count, Some(3));
}

#[tokio::test]
async fn aiand_stops_on_a_repeated_page_and_bounds_currency_subtotals() {
    let mut row = fixture_by_id("aiand");
    row["calls"][1]["body"] = row["calls"][0]["body"].clone();
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "spend").display_value.as_deref(),
        Some("1.32 USD")
    );
    row["calls"][1]["body"] = json!({"data":[{"currency":"KRW","cost":"2500"}]});
    let p = measure(&row).await;
    assert_eq!(p.limits.windows.len(), 2);
    assert_eq!(
        field(&p, "spend.USD").display_value.as_deref(),
        Some("1.32 USD")
    );
    let mut calls = Vec::new();
    for i in 0..10 {
        calls.push(json!({"url":"https://api.aiand.com/logs?range=30days&limit=100","body":{"data":vec![json!({"currency":"USD","cost":0.01});100],"has_more":true,"next_after":format!("p{i}"),"next_after_id":format!("item{i}")}}));
    }
    row["calls"] = json!(calls);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "spend").display_value.as_deref(),
        Some("10.00 USD")
    );
}

#[tokio::test]
async fn zoommate_preserves_unknowns_overages_and_non_deleted_history() {
    let mut row = fixture_by_id("zoommate");
    row["calls"][0]["body"]["data"]["credit_status"]["used_credit"] = json!(11.2);
    row["calls"][1]["body"]["data"] = json!({"records":[{"session_id":"one","time":NOW,"cost":1.25},{"session_id":"one","time":NOW,"cost":1.25},{"time":NOW-86400*3,"cost":2},{"time":NOW-86400*2,"cost":40,"is_deleted":true},{"time":NOW-86400*31,"cost":90}],"total":5});
    let p = measure(&row).await;
    assert_eq!(field(&p, "credits").used_percent, Some(100.));
    assert_eq!(
        field(&p, "credits").display_value.as_deref(),
        Some("11.20 / 10.00 credits")
    );
    assert_eq!(
        field(&p, "overage").display_value.as_deref(),
        Some("1.20 credits")
    );
    assert_eq!(
        field(&p, "today").display_value.as_deref(),
        Some("1.25 credits")
    );
    assert_eq!(
        field(&p, "history").display_value.as_deref(),
        Some("3.25 credits")
    );
    row["calls"][0]["body"]["data"]["credit_status"] = json!({"is_unlimited":false});
    row["calls"][1]["status"] = json!(500);
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "credit-status").display_value.as_deref(),
        Some("Quota not reported")
    );
    row["calls"][0]["body"]["data"]["credit_status"] = json!({"used_credit":0,"budget_cap":10});
    let p = measure(&row).await;
    assert_eq!(field(&p, "credits").used_percent, Some(0.));
}

#[tokio::test]
async fn xai_partial_daily_chart_and_notion_overages_preserve_actual_values() {
    let mut row = fixture_by_id("xai");
    row["calls"][1]["body"]["timeSeries"][0]["dataPoints"]
        .as_array_mut()
        .unwrap()
        .push(json!({"timestamp":"invalid","values":[1000]}));
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(
        field(&p, "spend").display_value.as_deref(),
        Some("1.01 USD")
    );
    assert_eq!(
        p.limits.cost_usage.unwrap().window_end.unwrap().to_string(),
        "2026-01-15"
    );
    let mut row = fixture_by_id("notion");
    row["calls"][1]["body"]["window"]["used"] = json!(70);
    let p = measure(&row).await;
    assert_eq!(field(&p, "rolling").used_percent, Some(140.));
    assert_eq!(
        field(&p, "rolling").display_value.as_deref(),
        Some("70.00 / 50.00 credits")
    );
    assert_eq!(field(&p, "billing").used_percent, Some(6.5));
    assert!(!format!("{p:?}").contains("private org"));
    row["calls"][1]["body"] = json!({"status":"not_applicable"});
    let p = measure(&row).await;
    no_limits(&p);
    assert_eq!(
        field(&p, "allowance").display_value.as_deref(),
        Some("Not applicable")
    );
}

#[tokio::test]
async fn ibm_bob_only_aggregates_percent_and_reset_across_known_budgets() {
    let mut row = fixture_by_id("ibmbob");
    let instances = &mut row["calls"][0]["body"]["instances"];
    instances[0]["refresh_at"] = json!(NOW + 3600);
    instances[0]["plan_name"] = json!("Plus");
    instances.as_array_mut().unwrap().push(json!({"user_id":"user2","instance_id":"instance2","plan_name":"Team","refresh_at":NOW+60,"teams":[{"id":"team2","budget_limit":80}]}));
    row["calls"].as_array_mut().unwrap().push(json!({"url":"https://api.us-east.bob.ibm.com/admin/v1/teams/team2/users/user2","body":{"usage":20}}));
    let p = measure(&row).await;
    assert_eq!(p.limits.headline_id.as_deref(), Some("teams-total"));
    assert_eq!(field(&p, "teams-total").used_percent, Some(40.));
    assert_eq!(
        field(&p, "teams-total").resets_at.unwrap().as_second(),
        NOW as i64 + 60
    );
    assert_eq!(
        field(&p, "team-2").group.as_deref(),
        Some("Instance 2 · Team")
    );
    assert!(!format!("{p:?}").contains("user2"));
    row["calls"][0]["body"]["instances"][1]["teams"][0]["budget_limit"] = Value::Null;
    let p = measure(&row).await;
    let total = field(&p, "teams-total");
    assert_eq!(total.used_percent, None);
    assert_eq!(total.resets_at, None);
    assert_eq!(total.display_value.as_deref(), Some("80.00 Bobcoins used"));
    row["calls"][2]["status"] = json!(503);
    let p = measure(&row).await;
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(p.limits.headline_id.as_deref(), Some("team-1"));
    assert!(!p.limits.windows.iter().any(|w| w.id == "teams-total"));
}

#[tokio::test]
async fn deepseek_older_cost_file_does_not_hide_newer_usage_or_reintroduce_expired_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("deepseek", Profile::Mac, tmp.path());
    save(
        &mut req,
        "quota_file",
        json!({"data":{"biz_data":{"series":[{"api_key":{"tracking_id":"current"},"buckets":[{"time":NOW,"usage":{"REQUEST":7}}]},{"api_key":{"tracking_id":"old"},"buckets":[{"time":NOW-31*86400,"usage":{"REQUEST":100}}]}]}}}),
    );
    let path = save(
        &mut req,
        "cost_file",
        json!({"data":{"biz_data":{"data":[{"currency":"USD","series":[{"buckets":[{"time":NOW-86400,"cost":"0.25"}]}]}]}}}),
    );
    select(&mut req, "cost_file", &path, NOW - 86400);
    let p = local(&req).await.unwrap();
    no_limits(&p);
    assert_eq!(p.limits.state, State::Partial);
    assert_eq!(field(&p, "report-keys").used_count, Some(1));
    assert_eq!(field(&p, "report-requests").used_count, Some(7));
    assert_eq!(
        field(&p, "report-cost-date").display_value.as_deref(),
        Some("2026-01-14T12:00:00Z")
    );
    assert_eq!(
        p.limits.cost_usage.unwrap().window_end.unwrap().to_string(),
        "2026-01-15"
    );
}
