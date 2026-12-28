//! Synthetic transport for unit tests. It validates the exact HTTP request
//! built by a production adapter, before any connection or DNS lookup.
use crate::{http::Reply, *};
mod details;
mod restoration;
use reqwest::header::HeaderMap;
use serde_json::Value;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    Status(u16),
    EmptyObject,
}

pub(super) struct Script {
    calls: Mutex<VecDeque<Value>>,
    error: Option<Fault>,
    marker: String,
}

impl Script {
    pub fn response(&self, req: reqwest::Request) -> Result<Reply, Failure> {
        assert!(
            !req.url().as_str().contains(&self.marker),
            "credential in a URL"
        );
        // An empty account response may trigger a provider's alternate routes.
        // Return no data from those either, with a fixed budget for retries.
        let status = match self.error {
            Some(Fault::EmptyObject) => {
                self.calls
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unbounded fallback");
                return Ok(Reply {
                    bytes: b"{}".to_vec(),
                    headers: HeaderMap::new(),
                    status: 200,
                });
            }
            Some(Fault::Status(code)) => Some(code),
            None => None,
        };
        let call = self.calls.lock().unwrap().pop_front().unwrap_or_else(|| {
            panic!(
                "unexpected additional service call {} {} {:?}",
                req.method(),
                req.url().path(),
                self.error
            )
        });
        let requested = req.url().as_str();
        let expected = call["url"].as_str().unwrap();
        assert_eq!(requested.split('?').next(), expected.split('?').next());
        assert!(requested.starts_with(expected), "endpoint {expected}");
        assert_eq!(
            req.method().as_str(),
            call["method"].as_str().unwrap_or("GET"),
            "{expected}"
        );
        if req.url().scheme() == "http" {
            if req.url().path() == "/api/ps" {
                for header in ["cookie", "authorization", "api-key", "x-api-key"] {
                    assert!(
                        req.headers().get(header).is_none(),
                        "unexpected local credential"
                    );
                }
            }
            assert!(
                req.url().host_str() == Some("127.0.0.1")
                    || req.url().host_str() == Some("localhost")
            );
        }
        if let Some(expected) = call.get("request") {
            let body: Value =
                serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
            for (key, v) in expected.as_object().unwrap() {
                assert_eq!(&body[key], v);
            }
        }
        if let Some(parts) = call["form"].as_array() {
            let body = std::str::from_utf8(req.body().unwrap().as_bytes().unwrap()).unwrap();
            for part in parts {
                assert!(
                    body.contains(part.as_str().unwrap()),
                    "missing form value for {expected}"
                );
            }
        }
        if let Some(headers) = call["sent"].as_object() {
            for (header, expected) in headers {
                let actual = req
                    .headers()
                    .get(header)
                    .and_then(|v| v.to_str().ok())
                    .unwrap();
                let value = expected.as_str().unwrap().replace("{marker}", &self.marker);
                assert!(actual == value, "invalid request header {header}");
            }
        }
        let mut headers = HeaderMap::new();
        if let Some(map) = call["headers"].as_object() {
            for (key, v) in map {
                headers.insert(
                    reqwest::header::HeaderName::from_bytes(key.as_bytes()).unwrap(),
                    reqwest::header::HeaderValue::from_str(v.as_str().unwrap()).unwrap(),
                );
            }
        }
        let bytes = match status {
            Some(200) => b"{".to_vec(),
            Some(204) => Vec::new(),
            Some(_) => br#"{"message":"private failure"}"#.to_vec(),
            None if call["bytes"].is_array() => call["bytes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as u8)
                .collect(),
            None if call.get("raw").is_some() => call["raw"].as_str().unwrap().as_bytes().to_vec(),
            None => serde_json::to_vec(&call["body"]).unwrap(),
        };
        let status = status.unwrap_or_else(|| call["status"].as_u64().unwrap_or(200) as u16);
        Ok(Reply {
            bytes,
            headers,
            status,
        })
    }
}

fn request(row: &Value, profile: Profile, marker: &str) -> Request {
    let id = row["id"].as_str().unwrap();
    let mut req = Request::new(id, profile, Path::new("fixture"));
    let descriptor = coderim_contracts::provider(id).unwrap();
    req.allow_paid = descriptor.paid;
    if let Some(key) = descriptor.fields.first().filter(|key| {
        matches!(
            key.as_str(),
            "api_key" | "token" | "credential" | "admin_key"
        )
    }) {
        let value = if key == "credential" {
            format!("authorized={marker}")
        } else {
            marker.into()
        };
        req.config.insert(key.clone(), value);
    }
    if let Some(config) = row["config"].as_object() {
        for (k, v) in config {
            assert!(descriptor.fields.contains(k), "{id} does not expose {k}");
            req.config.insert(
                k.to_owned(),
                v.as_str().unwrap().replace("{marker}", marker),
            );
        }
    }
    req
}

async fn run(
    row: &Value,
    req: &Request,
    marker: &str,
    error: Option<Fault>,
) -> Result<Provider, Failure> {
    let mut client = http::Client::new(req)?;
    client.now = "2026-01-15T12:00:00Z".parse().unwrap();
    client.script = Some(Script {
        calls: Mutex::new(if error == Some(Fault::EmptyObject) {
            VecDeque::from(vec![Value::Null; 16])
        } else {
            row["calls"].as_array().unwrap().iter().cloned().collect()
        }),
        error,
        marker: marker.into(),
    });
    let result = query(&client).await.and_then(|r| checked(req, r));
    if req.cancelled.load(Ordering::Acquire)
        || !req.allow_paid && coderim_contracts::provider(&req.id).is_some_and(|r| r.paid)
    {
        assert_eq!(
            client.script.as_ref().unwrap().calls.lock().unwrap().len(),
            row["calls"].as_array().unwrap().len(),
            "blocked request reached transport"
        );
    }
    if result.is_ok() && error != Some(Fault::EmptyObject) {
        assert!(
            client
                .script
                .as_ref()
                .unwrap()
                .calls
                .lock()
                .unwrap()
                .is_empty(),
            "{} left HTTP calls",
            client.id()
        );
    }
    assert!(!format!("{result:?}").contains(marker));
    result
}

fn expect(row: &Value, reading: &Provider, profile: Profile) {
    let win = reading.limits.windows.first().unwrap();
    let last = reading.limits.windows.last().unwrap();
    let expect = &row["expected"];
    let descriptor = coderim_contracts::provider(&reading.id).unwrap();
    for window in &reading.limits.windows {
        if let Some(unit) = window.unit.as_deref()
            && !descriptor.units.iter().any(|u| u == unit)
        {
            panic!("{} does not declare {unit}", reading.id);
        }
        if window.used_percent.is_some() && !descriptor.units.iter().any(|u| u == "percent") {
            panic!("{} does not declare percent", reading.id);
        }
    }
    assert_eq!(reading.id, row["id"]);
    assert_eq!(
        reading.limits.state.as_str(),
        expect["state"].as_str().unwrap_or("ready")
    );
    if let Some(value) = expect["percent"].as_f64() {
        assert!(
            (win.used_percent.unwrap() - value).abs() < 1e-7,
            "{} expected {value}, got {:?}",
            reading.id,
            win.used_percent
        );
    }
    if let Some(expected) = expect["reset"].as_str() {
        assert_eq!(
            win.resets_at,
            Some(expected.parse().unwrap()),
            "{} reset",
            reading.id
        );
    }
    if let Some(expected) = expect["entries"].as_u64() {
        assert_eq!(
            reading.limits.cost_usage.as_ref().unwrap().entries.len() as u64,
            expected
        );
    }
    if expect["unknown"] == true {
        assert_eq!(win.used_percent, None)
    }
    for (key, actual) in [
        ("first", Some(win.id.as_str())),
        ("name", Some(win.name.as_str())),
        ("headline", reading.headline(profile).map(|w| w.id.as_str())),
        ("unit", win.unit.as_deref()),
        ("plan", reading.plan.as_deref()),
        ("value", win.display_value.as_deref()),
        ("last_value", last.display_value.as_deref()),
    ] {
        if let Some(expected) = expect[key].as_str() {
            assert_eq!(actual, Some(expected), "{} {key}", reading.id);
        }
    }
    for (key, actual) in [
        ("minutes", Some(win.duration_minutes)),
        ("last_minutes", Some(last.duration_minutes)),
        ("used", win.used_count),
        ("remaining", win.remaining_count),
        ("windows", Some(reading.limits.windows.len() as i64)),
    ] {
        if let Some(expected) = expect[key].as_i64() {
            assert_eq!(actual, Some(expected), "{} {key}", reading.id);
        }
    }
}

async fn matrix(source: &str, groups: &[&str]) {
    let rows: Vec<Value> = serde_json::from_str(source).unwrap();
    let mut covered = BTreeSet::new();
    for row in &rows {
        let id = row["id"].as_str().unwrap();
        for profile in [Profile::Mac, Profile::Windows] {
            let marker = "fixture-secret-never-publish";
            let mut req = request(row, profile, marker);
            let result = run(row, &req, marker, None)
                .await
                .unwrap_or_else(|e| panic!("{id} {profile:?}: {e:?}"));
            expect(row, &result, profile);
            if !covered.insert((id, profile == Profile::Mac)) {
                continue;
            }
            for (status, expected) in [
                (401, Failure::NeedsAuth),
                (403, Failure::AccessDenied),
                (429, Failure::RateLimited),
                (500, Failure::Unavailable),
            ] {
                assert_eq!(
                    run(row, &req, marker, Some(Fault::Status(status))).await,
                    Err(expected),
                    "{id} {profile:?} {status}"
                );
            }
            for status in [200, 204] {
                assert!(
                    matches!(
                        run(row, &req, marker, Some(Fault::Status(status))).await,
                        Err(Failure::Invalid | Failure::Unavailable)
                    ),
                    "{id} accepted malformed/empty {status}"
                );
            }
            assert!(
                run(row, &req, marker, Some(Fault::EmptyObject))
                    .await
                    .is_err(),
                "{id} published a reading from an empty object"
            );
            if req.allow_paid {
                req.allow_paid = false;
                assert_eq!(
                    run(row, &req, marker, None).await,
                    Err(Failure::PaidConsent)
                );
                req.allow_paid = true;
            }
            req.cancelled.store(true, Ordering::Release);
            assert_eq!(run(row, &req, marker, None).await, Err(Failure::Cancelled));
            let replacement = request(row, profile, "replacement-fixture-secret");
            let updated = run(row, &replacement, "replacement-fixture-secret", None)
                .await
                .unwrap();
            expect(row, &updated, profile);
        }
    }
    for descriptor in coderim_contracts::catalog()
        .iter()
        .filter(|r| groups.contains(&r.group.as_str()))
    {
        for mac in [true, false] {
            assert!(
                covered.contains(&(descriptor.id.as_str(), mac)),
                "missing {}",
                descriptor.id
            )
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn dedicated_tools() {
    matrix(include_str!("../tests/fixtures/tools.json"), &["B"]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn native_billing() {
    matrix(include_str!("../tests/fixtures/billing.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn platform_usage() {
    matrix(include_str!("../tests/fixtures/platform.json"), &[]).await;
}
#[tokio::test(flavor = "current_thread")]
async fn editor_accounts() {
    matrix(include_str!("../tests/fixtures/editors.json"), &[]).await;
}
#[tokio::test(flavor = "current_thread")]
async fn account_usage() {
    matrix(include_str!("../tests/fixtures/accounts.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn subscriptions() {
    matrix(include_str!("../tests/fixtures/subscriptions.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn token_plans() {
    matrix(include_str!("../tests/fixtures/token_plans.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn allowances() {
    matrix(include_str!("../tests/fixtures/allowances.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn statements() {
    matrix(include_str!("../tests/fixtures/statements.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn signed_billing_requests_match_independently_calculated_headers() {
    // These fixed headers were computed with the Python standard library
    // over the exact empty Volcengine body and the two-byte AWS JSON body.
    for (id, operation, body, url, expected) in [
        (
            "bedrock",
            signed::Operation::Costs,
            b"{}".to_vec(),
            "https://ce.us-east-1.amazonaws.com/",
            "AWS4-HMAC-SHA256 Credential=example/20260115/us-east-1/ce/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token;x-amz-target, Signature=2b67173c2b512c449c8077f33af02b83bbf3c2083b6a9885180c51497783b0d5",
        ),
        (
            "doubao",
            signed::Operation::Coding,
            vec![],
            "https://open.volcengineapi.com/?Action=GetCodingPlanUsage&Version=2024-01-01",
            "HMAC-SHA256 Credential=example/20260115/cn-beijing/ark/request, SignedHeaders=content-type;host;x-content-sha256;x-date, Signature=211e5e5fda15c9df24ee403f444e2b644914c94d5debb5a958d861c9865d3921",
        ),
    ] {
        let marker = "synthetic-signing-fixture";
        let mut req = Request::new(id, Profile::Mac, Path::new("fixture"));
        req.config.insert("api_key".into(), marker.into());
        req.config.insert("access_key_id".into(), "example".into());
        req.config.insert("session_token".into(), "paired".into());
        req.allow_paid = true;
        let mut client = http::Client::new(&req).unwrap();
        client.now = "2026-01-15T12:00:00Z".parse().unwrap();
        client.script = Some(Script {
            marker: marker.into(),
            error: None,
            calls: Mutex::new(VecDeque::from([
                serde_json::json!({"url":url,"method":"POST","sent":{"authorization":expected},"body":{}}),
            ])),
        });
        assert_eq!(
            signed::send(&client, operation, body).await.unwrap().status,
            200
        );
    }
}

const HTTP_FIXTURES: &[&str] = &[
    include_str!("../tests/fixtures/tools.json"),
    include_str!("../tests/fixtures/billing.json"),
    include_str!("../tests/fixtures/platform.json"),
    include_str!("../tests/fixtures/editors.json"),
    include_str!("../tests/fixtures/accounts.json"),
    include_str!("../tests/fixtures/subscriptions.json"),
    include_str!("../tests/fixtures/token_plans.json"),
    include_str!("../tests/fixtures/allowances.json"),
    include_str!("../tests/fixtures/statements.json"),
    include_str!("../tests/fixtures/cloud.json"),
];

#[test]
fn regression_corpus_matches_all_service_ids() {
    let mut local = BTreeSet::from([
        "codex".to_owned(),
        "claude".to_owned(),
        "jetbrains".to_owned(),
    ]);
    for fixture in HTTP_FIXTURES {
        let rows: Vec<Value> = serde_json::from_str(fixture).unwrap();
        for row in rows {
            let id = row["id"].as_str().unwrap();
            assert!(
                !row["calls"].as_array().unwrap().is_empty(),
                "{id} no requests"
            );
            assert!(
                !row["expected"].as_object().unwrap().is_empty(),
                "{id} no expectations"
            );
            local.insert(id.to_owned());
        }
    }
    let catalog = coderim_contracts::catalog();
    assert_eq!(catalog.len(), 70);
    assert_eq!(
        catalog
            .iter()
            .map(|d| d.id.clone())
            .collect::<BTreeSet<_>>(),
        local
    );
    // Keep the connection report actionable when a path or field changes.
    let mut documented = BTreeSet::new();
    for line in include_str!("../README.md")
        .lines()
        .filter(|s| s.starts_with("| [`"))
    {
        let columns: Vec<_> = line.split('|').map(str::trim).collect();
        let id = columns[1].split('`').nth(1).unwrap();
        assert!(documented.insert(id.to_owned()));
        let fields = columns[2].split('`').skip(1).step_by(2);
        assert!(
            fields.eq(coderim_contracts::provider(id).unwrap().fields.iter()),
            "{id}"
        );
        for cell in [columns[1], columns[4]] {
            let path = cell.split_once("](").unwrap().1.strip_suffix(')').unwrap();
            assert!(
                Path::new(env!("CARGO_MANIFEST_DIR")).join(path).is_file(),
                "{id} missing {path}"
            );
        }
    }
    assert_eq!(documented, local);
}

#[tokio::test(flavor = "current_thread")]
async fn cloud() {
    matrix(include_str!("../tests/fixtures/cloud.json"), &[]).await;
}

#[tokio::test(flavor = "current_thread")]
async fn ollama_uses_profile_precedence_and_never_authorizes_the_local_daemon() {
    use serde_json::json;
    for (profile, saved, env, expected) in [
        (
            Profile::Mac,
            Some("saved-fixture"),
            Some("environment-fixture"),
            "environment-fixture",
        ),
        (
            Profile::Windows,
            Some("saved-fixture"),
            Some("environment-fixture"),
            "saved-fixture",
        ),
        (
            Profile::Mac,
            Some("saved-fixture"),
            Some("    "),
            "saved-fixture",
        ),
        (
            Profile::Windows,
            None,
            Some("environment-fixture"),
            "environment-fixture",
        ),
    ] {
        let mut req = Request::new("ollama", profile, Path::new("fixture"));
        if let Some(key) = saved {
            req.config.insert("api_key".into(), key.into());
        }
        let mut client = http::Client::new(&req).unwrap();
        client.ollama_env = env.map(str::to_owned);
        client.script = Some(Script {
            marker: expected.into(),
            error: None,
            calls: Mutex::new(VecDeque::from([
                json!({"url":"https://ollama.com/api/usage","sent":{"authorization":"Bearer {marker}"},"body":{"limits":{"weekly":{"usage":0.2}}}}),
            ])),
        });
        assert_eq!(
            query(&client).await.unwrap().limits.windows[0].used_percent,
            Some(20.)
        );
        req.id = "ollama-local".into();
        let mut client = http::Client::new(&req).unwrap();
        client.ollama_env = env.map(str::to_owned);
        client.script = Some(Script {
            marker: expected.into(),
            error: None,
            calls: Mutex::new(VecDeque::from([
                json!({"url":"http://127.0.0.1:11434/api/ps","body":{"models":[]}}),
            ])),
        });
        assert_eq!(
            query(&client).await.unwrap().limits.windows[0].used_count,
            Some(0)
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_project_regions_and_billing_destinations_fail_before_transport() {
    for (id, k, v) in [
        ("azureopenai", "endpoint", "http://fixture.openai.azure.com"),
        ("azureopenai", "endpoint", "https://example.invalid"),
        (
            "azureopenai",
            "endpoint",
            "https://fixture.openai.azure.com/?private=1",
        ),
        ("vertexai", "project_id", "../other"),
        ("bedrock", "region", "us.east-1"),
        ("doubao", "region", "cn-beijing/api"),
        ("devin", "organization_id", "not-an-org/other"),
        ("alibaba", "region", "unknown"),
        ("minimax", "region", "unknown"),
        ("glm", "organization_id", "missing-project"),
        ("glm", "project_id", "missing-org"),
    ] {
        let mut req = Request::new(id, Profile::Mac, Path::new("fixture"));
        req.config.insert("api_key".into(), "fixture-secret".into());
        req.config.insert("token".into(), "fixture-secret".into());
        req.config
            .insert("access_key_id".into(), "fixture-id".into());
        req.config.insert("deployment".into(), "model".into());
        req.config.insert(k.into(), v.into());
        req.allow_paid = true;
        let mut client = http::Client::new(&req).unwrap();
        client.script = Some(Script {
            marker: "fixture-secret".into(),
            error: None,
            calls: Mutex::default(),
        });
        assert_eq!(query(&client).await, Err(Failure::Invalid), "{id}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn absent_connections_never_issue_http_queries() {
    for descriptor in coderim_contracts::catalog() {
        if matches!(
            descriptor.id.as_str(),
            "codex" | "claude" | "jetbrains" | "ollama-local" | "wayfinder"
        ) {
            continue;
        }
        let req = Request::new(&descriptor.id, Profile::Mac, Path::new("fixture"));
        let mut client = http::Client::new(&req).unwrap();
        client.script = Some(Script {
            marker: "fixture-secret".into(),
            error: None,
            calls: Mutex::default(),
        });
        let actual = query(&client).await;
        if descriptor.paid {
            assert_eq!(actual, Err(Failure::PaidConsent));
        } else {
            assert!(
                matches!(actual, Err(Failure::NeedsAuth | Failure::Invalid)),
                "{} returned {:?}",
                descriptor.id,
                actual
            );
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn never_publish_authorization_echoed_in_a_successful_response() {
    let marker = "fixture-secret-never-publish";
    for row in [
        serde_json::json!({"id":"elevenlabs","calls":[{"url":"https://api.elevenlabs.io/v1/user/subscription",
            "body":{"character_count":3,"character_limit":12,"tier":format!("Pro {marker}")}}]}),
        serde_json::json!({"id":"t3chat","calls":[{"url":"https://t3.chat/api/trpc/getCustomerData",
            "body":[{"result":{"data":{"json":{"usageMonthPercentage":7,"subTier":marker}}}}]}]}),
    ] {
        let req = request(&row, Profile::Windows, marker);
        assert_eq!(run(&row, &req, marker, None).await, Err(Failure::Invalid));
    }
}

/// Exercises the product parsers, both v1 encoders, and their decoders together.
/// The optional file is consumed only by the explicit native test harness.
#[tokio::test(flavor = "current_thread")]
async fn desktop_catalog_projections() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("AIAssistantQuotaManager2.xml");
    std::fs::write(&file, include_str!("../tests/fixtures/jetbrains.xml")).unwrap();
    for (profile, name) in [
        (Profile::Mac, "macos.json"),
        (Profile::Windows, "windows.json"),
    ] {
        let mut req = Request::new("jetbrains", profile, dir.path());
        req.config
            .insert("quota_file".into(), file.to_str().unwrap().into());
        let mut providers = vec![jetbrains::fetch(&req).unwrap()];
        let mut ids = BTreeSet::new();
        for source in HTTP_FIXTURES {
            let rows: Vec<Value> = serde_json::from_str(source).unwrap();
            for row in rows {
                let marker = "fixture-secret-never-publish";
                let req = request(&row, profile, marker);
                if !ids.insert(req.id.clone()) {
                    continue;
                }
                let result = run(&row, &req, marker, None).await.unwrap();
                expect(&row, &result, profile);
                providers.push(result);
            }
        }
        // Codex and Claude are exercised by the existing local collection flow.
        assert_eq!(providers.len(), 68);
        let snapshot = Snapshot {
            generated_at: jiff::Timestamp::now(),
            providers,
        };
        let bytes = snapshot.encode(profile, false).unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let decoded = coderim_contracts::read_snapshot(&path, profile).unwrap();
        assert_eq!(snapshot.providers.len(), decoded.providers.len());
        for (before, after) in snapshot.providers.iter().zip(&decoded.providers) {
            assert_eq!(before.id, after.id);
            assert_eq!(
                before.limits.windows.len(),
                after.limits.windows.len(),
                "{}",
                before.id
            );
            assert!(!after.limits.windows.is_empty());
        }
        if let Some(output) = std::env::var_os("CODERIM_CATALOG_FIXTURE_DIR") {
            let output = PathBuf::from(output);
            assert!(output.is_absolute());
            assert!(coderim_contracts::write_once(&output.join(name), &bytes).unwrap());
        }
    }
}

fn fixture_by_id(id: &str) -> Value {
    HTTP_FIXTURES
        .iter()
        .flat_map(|source| serde_json::from_str::<Vec<Value>>(source).unwrap())
        .find(|row| row["id"] == id)
        .unwrap()
}

async fn quota_principal(row: &Value, profile: Profile) -> MeasuredAccount {
    let marker = "test-only-private-field";
    let mut req = request(row, profile, marker);
    req.capture_account();
    let reply = run(row, &req, marker, None).await.unwrap();
    let measured = req.measured_account();
    if let MeasuredAccount::Verified(digest) = &measured {
        assert_eq!(digest.len(), 64);
        let payload = Snapshot {
            generated_at: reply.limits.updated_at.unwrap(),
            providers: vec![reply],
        }
        .encode(profile, false)
        .unwrap();
        assert!(!std::str::from_utf8(&payload).unwrap().contains(digest));
    }
    measured
}

#[tokio::test(flavor = "current_thread")]
async fn only_authenticated_quota_principals_can_establish_continuity() {
    for id in ["zed", "notion", "ibmbob", "litellm"] {
        let row = fixture_by_id(id);
        let account = quota_principal(&row, Profile::Mac).await;
        assert!(matches!(account, MeasuredAccount::Verified(_)), "{id}");
        assert!(account == quota_principal(&row, Profile::Windows).await);
        let mut changed = row.clone();
        match id {
            "zed" => {
                changed["config"]["user_id"] = "456".into();
                changed["calls"][0]["body"]["user"]["id"] = 456.into();
            }
            "notion" => {
                changed["calls"][1]["body"]["window"]["scope"] = "space".into();
            }
            "ibmbob" => {
                changed["calls"][0]["body"]["instances"][0]["instance_id"] = "other".into();
            }
            "litellm" => changed["calls"][0]["body"]["info"]["team_id"] = "other".into(),
            _ => unreachable!(),
        }
        let other = quota_principal(&changed, Profile::Mac).await;
        assert!(matches!(other, MeasuredAccount::Verified(_)), "{id}");
        assert!(account != other, "{id} mixed subjects");
    }
    let mut proxy = fixture_by_id("litellm");
    proxy["calls"][1]["body"]["user_info"]["user_id"] = Value::Null;
    assert!(quota_principal(&proxy, Profile::Mac).await == MeasuredAccount::Unreported);
    assert!(
        quota_principal(&fixture_by_id("copilot"), Profile::Windows).await
            == MeasuredAccount::Unreported
    );
}

#[tokio::test(flavor = "current_thread")]
async fn changed_team_positions_cannot_inherit_a_numbered_window() {
    let mut row = fixture_by_id("ibmbob");
    let mut second = row["calls"][1].clone();
    second["url"] = second["url"]
        .as_str()
        .unwrap()
        .replace("team1", "team2")
        .into();
    row["calls"].as_array_mut().unwrap().push(second);
    let teams = "/calls/0/body/instances/0/teams";
    row.pointer_mut(teams)
        .unwrap()
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"id":"team2","budget_limit":80}));
    let initial = quota_principal(&row, Profile::Mac).await;
    row.pointer_mut(teams)
        .unwrap()
        .as_array_mut()
        .unwrap()
        .reverse();
    row["calls"].as_array_mut().unwrap().swap(1, 2);
    let changed = quota_principal(&row, Profile::Mac).await;
    assert!(initial != changed);
}

#[tokio::test(flavor = "current_thread")]
async fn custom_bases_are_scoped_to_the_reviewed_endpoint() {
    let marker = "fixture-private-key";
    for profile in [Profile::Mac, Profile::Windows] {
        for (id, origin, custom, expected) in [
            (
                "kimi",
                "https://api.kimi.com",
                "https://fixture.invalid/team/",
                "https://fixture.invalid/team",
            ),
            (
                "kimi",
                "https://api.kimi.com",
                "https://fixture.invalid/team/coding",
                "https://fixture.invalid/team",
            ),
            (
                "kimi",
                "https://api.kimi.com",
                "https://fixture.invalid/team/coding/v1/",
                "https://fixture.invalid/team",
            ),
            (
                "groq",
                "https://api.groq.com/v1",
                "https://fixture.invalid/groq/v1/",
                "https://fixture.invalid/groq/v1",
            ),
            (
                "openrouter",
                "https://openrouter.ai/api/v1",
                "https://fixture.invalid/openrouter/v1/",
                "https://fixture.invalid/openrouter/v1",
            ),
        ] {
            let mut row = if id == "openrouter" {
                serde_json::from_str::<Vec<Value>>(include_str!("../tests/fixtures/platform.json"))
                    .unwrap()
                    .into_iter()
                    .find(|row| row["id"] == id && row["config"]["management_key"].is_string())
                    .unwrap()
            } else {
                fixture_by_id(id)
            };
            assert!(connection::accepts(id, "endpoint", custom));
            row["config"]["endpoint"] = custom.into();
            for call in row["calls"].as_array_mut().unwrap() {
                let url = call["url"].as_str().unwrap();
                if url.starts_with("https://openrouter.ai/api/v1/activity") {
                    call["sent"]["authorization"] = "Bearer fixture-manager".into();
                } else {
                    call["url"] = url.replace(origin, expected).into();
                    call["sent"]["authorization"] = "Bearer {marker}".into();
                }
            }
            let req = request(&row, profile, marker);
            let reading = run(&row, &req, marker, None).await.unwrap();
            expect(&row, &reading, profile);
            if id == "openrouter" {
                let activity = reading
                    .limits
                    .windows
                    .iter()
                    .find(|w| w.id == "activity")
                    .unwrap();
                assert!(activity.name.contains("estimates"));
                assert_eq!(activity.display_value.as_deref(), Some("0.06 USD"));
            }
            row["calls"] = serde_json::json!([]);
            for invalid in [
                "http://localhost:8000",
                "http://example.invalid",
                "https://user@example.invalid",
                "https://example.invalid?private=example",
                "https://example.invalid#fragment",
                "https:/example.invalid",
                "https:///example.invalid",
                "https://example.invalid/line\nbreak",
            ] {
                assert!(!connection::accepts(id, "endpoint", invalid));
                let mut denied = request(&row, profile, marker);
                denied.config.insert("endpoint".into(), invalid.into());
                assert_eq!(
                    run(&row, &denied, marker, None).await,
                    Err(Failure::Invalid),
                    "{id}"
                );
            }
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn openrouter_limit_amount_matches_its_period_even_for_partial_replies() {
    let marker = "fixture-private-key";
    for profile in [Profile::Mac, Profile::Windows] {
        let mut row = fixture_by_id("openrouter");
        let req = request(&row, profile, marker);
        let reading = run(&row, &req, marker, None).await.unwrap();
        expect(&row, &reading, profile);
        let windows = &reading.limits.windows;
        for (id, expected) in [
            ("spend", "4.00 / 10.00 USD"),
            ("key-left", "6.00 USD"),
            ("lifetime", "40.00 USD"),
            ("balance", "15.00 USD"),
        ] {
            assert_eq!(
                windows
                    .iter()
                    .find(|w| w.id == id)
                    .unwrap()
                    .display_value
                    .as_deref(),
                Some(expected)
            );
        }
        let mut partial = row.clone();
        partial["calls"][0]["status"] = 403.into();
        let reading = run(&partial, &req, marker, None).await.unwrap();
        assert_eq!(reading.limits.state, coderim_contracts::State::Partial);
        assert_eq!(reading.limits.windows[0].used_percent, Some(40.));
        assert!(!reading.limits.windows.iter().any(|w| w.id == "balance"));
        row["calls"][1]["body"]["data"]["limit_remaining"] = Value::Null;
        row["calls"][1]["body"]["data"]["limit_reset"] = "weekly".into();
        row["calls"][1]["body"]["data"]["usage_weekly"] = 7.into();
        let reading = run(&row, &req, marker, None).await.unwrap();
        assert_eq!(reading.limits.windows[0].used_percent, Some(70.));
        assert_eq!(
            reading.limits.windows[0].display_value.as_deref(),
            Some("7.00 / 10.00 USD")
        );
        row["calls"][1]["body"]["data"]["usage_weekly"] = Value::Null;
        let reading = run(&row, &req, marker, None).await.unwrap();
        assert_eq!(reading.limits.state, coderim_contracts::State::Partial);
        assert!(
            reading
                .limits
                .windows
                .iter()
                .all(|w| w.used_percent.is_none())
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_usd_budget_never_becomes_a_non_usd_cap() {
    let marker = "fixture-private-key";
    for profile in [Profile::Mac, Profile::Windows] {
        let mut row = fixture_by_id("bedrock");
        row["calls"][0]["body"]["ResultsByTime"][0]["Groups"][0]["Metrics"]["UnblendedCost"]["Unit"] =
            "EUR".into();
        let mut req = request(&row, profile, marker);
        req.allow_paid = false;
        assert_eq!(
            run(&row, &req, marker, None).await,
            Err(Failure::PaidConsent)
        );
        req.allow_paid = true;
        let result = run(&row, &req, marker, None).await.unwrap().limits;
        assert_eq!(result.state, coderim_contracts::State::Partial);
        assert_eq!(
            result.windows[0].display_value.as_deref(),
            Some("25.00 EUR")
        );
        assert_eq!(result.windows[0].unit.as_deref(), Some("EUR"));
        assert!(result.windows[0].used_percent.is_none());
        assert_eq!(result.cost_usage.unwrap().currency, "EUR");
    }
}
