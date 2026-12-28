//! Deployment validation and cloud quota monitoring have different meaning.
//! Vertex only reads Cloud Monitoring. Azure sends a small model request
//! after explicit consent and reports deployment status with no quota.
use crate::{
    Failure,
    http::{Client, base_url, identifier},
    value::*,
};
use coderim_contracts::Window;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    match c.id() {
        "azureopenai" if !c.request.allow_paid => Err(Failure::PaidConsent),
        "azureopenai" => azure(c).await,
        "vertexai" => vertex(c).await,
        _ => Err(Failure::Unsupported),
    }
}

pub(super) fn azure_endpoint(raw: &str) -> Result<reqwest::Url, Failure> {
    let endpoint = base_url(raw, false)?;
    let host = endpoint.host_str().ok_or(Failure::Invalid)?;
    let official = [
        ".openai.azure.com",
        ".openai.azure.us",
        ".openai.azure.cn",
        ".services.ai.azure.com",
        ".cognitiveservices.azure.com",
    ]
    .iter()
    .any(|suffix| {
        host.strip_suffix(suffix)
            .is_some_and(|part| !part.is_empty() && !part.contains('.'))
    });
    if endpoint.scheme() != "https"
        || !official
        || endpoint.port().is_some()
        || !matches!(
            endpoint.path().trim_end_matches('/'),
            "" | "/openai" | "/openai/v1"
        )
    {
        return Err(Failure::Invalid);
    }
    Ok(endpoint)
}

async fn azure(c: &Client<'_>) -> Result<Rows, Failure> {
    let api_key = c.required("api_key")?;
    let endpoint = azure_endpoint(c.required("endpoint")?)?;
    let host = endpoint.host_str().ok_or(Failure::Invalid)?;
    let deployment = identifier(c.required("deployment")?)?;
    let version = identifier(c.setting("api_version").unwrap_or("2024-10-21"))?;
    let v1 = version.eq_ignore_ascii_case("v1");
    if endpoint.path().trim_end_matches('/') == "/openai/v1" && !v1 {
        return Err(Failure::Invalid);
    }
    let messages = json!([{"role":"user","content":"ping"}]);
    let builder = if v1 {
        c.post(format!("https://{host}/openai/v1/chat/completions"))
            .json(&json!({"messages":messages,"model":deployment,"max_completion_tokens":64}))
    } else {
        c.post(format!(
            "https://{host}/openai/deployments/{deployment}/chat/completions"
        ))
        .query(&[("api-version", version)])
        .json(&json!({"messages":messages,"max_tokens":1}))
    };
    let response = c.json(builder.header("api-key", api_key)).await?;
    if !response["choices"].is_array() && text(&response["model"]).is_none() {
        return Err(Failure::Invalid);
    }
    let mut rows = Rows::default();
    rows.add(Window {
        id: "deployment".into(),
        name: format!("Deployment verified · {deployment}"),
        unit: Some("status".into()),
        display_value: Some(text(&response["model"]).unwrap_or("Verified").into()),
        ..Default::default()
    });
    Ok(rows)
}

#[derive(PartialOrd, Ord, Eq, PartialEq)]
struct Quota {
    metric: String,
    limit: String,
    region: String,
}
type Series = BTreeMap<Quota, f64>;

fn merge_points(target: &mut Series, row: &Value, region: Option<&str>) {
    let metric = &row["metric"]["labels"];
    let resource = &row["resource"]["labels"];
    let Some(name) = text(&metric["quota_metric"]).or_else(|| text(&resource["quota_id"])) else {
        return;
    };
    let location = text(&resource["location"]).unwrap_or("global");
    if region.is_some_and(|r| r != location) {
        return;
    }
    if let Some(value) = list(&row["points"])
        .iter()
        .filter_map(|p| positive(field(&p["value"], &["doubleValue", "int64Value"])))
        .reduce(f64::max)
    {
        let key = Quota {
            metric: name.into(),
            limit: text(&metric["limit_name"]).unwrap_or_default().into(),
            region: location.into(),
        };
        target
            .entry(key)
            .and_modify(|old| *old = old.max(value))
            .or_insert(value);
    }
}

async fn series(
    c: &Client<'_>,
    project: &str,
    token: &str,
    metric: &str,
) -> Result<(Series, bool), Failure> {
    let filter = format!(
        r#"metric.type="serviceruntime.googleapis.com/quota/{metric}" AND resource.type="consumer_quota" AND resource.label.service="aiplatform.googleapis.com""#
    );
    let start = epoch((c.now.as_second() - 86400) as f64)
        .ok_or(Failure::Invalid)?
        .to_string();
    let end = c.now.to_string();
    let prefix = format!("https://monitoring.googleapis.com/v3/projects/{project}/timeSeries");
    let mut seen = BTreeSet::new();
    let mut next = None;
    let mut total = 0;
    let mut data = Series::new();
    for _ in 0..8 {
        let mut req = c.get(&prefix).bearer_auth(token).query(&[
            ("filter", filter.as_str()),
            ("interval.startTime", &start),
            ("interval.endTime", &end),
            ("aggregation.alignmentPeriod", "3600s"),
            ("aggregation.perSeriesAligner", "ALIGN_MAX"),
            ("view", "FULL"),
        ]);
        if let Some(page) = next.take() {
            req = req.query(&[("pageToken", page)]);
        }
        let root = c.json(req).await?;
        let points = match root.get("timeSeries") {
            None if root.is_object() => &[][..],
            Some(v) => v.as_array().ok_or(Failure::Invalid)?.as_slice(),
            None => return Err(Failure::Invalid),
        };
        total += points.len();
        if total > 10000 {
            return Ok((data, true));
        }
        for point in points {
            merge_points(&mut data, point, c.setting("region"));
        }
        let Some(page) = text(&root["nextPageToken"]) else {
            return Ok((data, false));
        };
        if !seen.insert(page.to_owned()) {
            return Ok((data, true));
        }
        next = Some(page.to_owned());
    }
    Ok((data, true))
}

async fn vertex(c: &Client<'_>) -> Result<Rows, Failure> {
    let project = identifier(c.required("project_id")?)?;
    let token = c.required("token")?;
    let (usage, a) = series(c, project, token, "allocation/usage").await?;
    if usage.is_empty() {
        return Err(Failure::Unavailable);
    }
    let (limits, b) = series(c, project, token, "limit").await?;
    let mut candidates = BTreeMap::new();
    for (k, v) in &limits {
        if *v > 0. {
            candidates
                .entry((&k.metric, &k.region))
                .and_modify(|existing| *existing = None)
                .or_insert(Some(*v));
        }
    }
    let mut rows = Rows {
        plan: Some("Cloud Monitoring · last 24 hours".into()),
        partial: a || b,
        ..Default::default()
    };
    for (key, n) in usage {
        let exact = limits.get(&key).copied().filter(|n| *n > 0.);
        let total = if exact.is_none() && key.limit.is_empty() && !b {
            // Multiple limit names in this region are ambiguous.
            candidates
                .get(&(&key.metric, &key.region))
                .copied()
                .flatten()
        } else {
            exact
        };
        let Some(total) = total else {
            continue;
        };
        rows.add(Window {
            id: format!("{}|{}|{}", key.metric, key.limit, key.region),
            name: format!("{} · {}", key.metric, key.region),
            used_percent: ratio(Some(n), Some(total)).map(|x| x.min(100.)),
            unit: Some("quota".into()),
            display_value: Some(format!("{n:.2} / {total:.2}")),
            ..Default::default()
        });
    }
    rows.windows.sort_by(|a, b| {
        b.used_percent
            .unwrap_or_default()
            .total_cmp(&a.used_percent.unwrap_or_default())
    });
    Ok(rows)
}
