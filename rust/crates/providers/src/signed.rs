//! The only supported signed operations are the four read-only APIs below.
//! Destinations, methods, query names and content types are fixed here.
//! All key material comes from the current account's explicit configuration.
use crate::{
    Failure,
    http::{Client, Reply, key},
};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) enum Operation {
    Costs,
    Metrics,
    Coding,
    Agent,
}

pub(super) fn region<'a>(client: &'a Client<'_>) -> Result<&'a str, Failure> {
    let s = client
        .setting("region")
        .unwrap_or(if client.id() == "doubao" {
            "cn-beijing"
        } else {
            "us-east-1"
        });
    valid_region(s)?;
    Ok(s)
}

pub(super) fn valid_region(s: &str) -> Result<(), Failure> {
    if s.is_empty()
        || s.len() > 64
        || s.starts_with('-')
        || s.ends_with('-')
        || !s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}

fn authenticate(key: &[u8], value: &str) -> Result<[u8; 32], Failure> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|_| Failure::Invalid)?;
    mac.update(value.as_bytes());
    Ok(mac.finalize().into_bytes().into())
}

pub(super) async fn send(c: &Client<'_>, op: Operation, body: Vec<u8>) -> Result<Reply, Failure> {
    if !c.request.allow_paid {
        return Err(Failure::PaidConsent);
    }
    let selected = region(c)?;
    let (host, query, service, scope_region, content_type, target) = match op {
        Operation::Costs => (
            "ce.us-east-1.amazonaws.com".into(),
            "",
            "ce",
            "us-east-1",
            "application/x-amz-json-1.1",
            Some("AWSInsightsIndexService.GetCostAndUsage"),
        ),
        Operation::Metrics => {
            let domain = if selected.starts_with("cn-") {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            (
                format!("monitoring.{selected}.{domain}"),
                "",
                "monitoring",
                selected,
                "application/x-amz-json-1.0",
                Some("GraniteServiceVersion20100801.GetMetricData"),
            )
        }
        Operation::Coding | Operation::Agent => {
            let query = match op {
                Operation::Coding => "Action=GetCodingPlanUsage&Version=2024-01-01",
                _ => "Action=GetAFPUsage&Version=2024-01-01",
            };
            (
                "open.volcengineapi.com".into(),
                query,
                "ark",
                selected,
                "application/x-www-form-urlencoded; charset=utf-8",
                None,
            )
        }
    };
    let volc = service == "ark";
    if c.id() != if volc { "doubao" } else { "bedrock" } {
        return Err(Failure::Invalid);
    }
    let id = c.required("access_key_id")?;
    let secret = c.required("api_key")?;
    if id.len() > 512
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || secret.len() > 32768
    {
        return Err(Failure::NeedsAuth);
    }
    let timestamp = c.now.strftime("%Y%m%dT%H%M%SZ").to_string();
    let day = timestamp.get(..8).ok_or(Failure::Invalid)?;
    let digest = format!("{:x}", Sha256::digest(&body));
    let mut headers = BTreeMap::from([("content-type", content_type), ("host", &host)]);
    if volc {
        headers.insert("x-date", &timestamp);
        headers.insert("x-content-sha256", &digest);
    } else {
        headers.insert("x-amz-date", &timestamp);
        headers.insert("x-amz-content-sha256", &digest);
        headers.insert("x-amz-target", target.ok_or(Failure::Invalid)?);
        if let Some(session) = c.setting("session_token") {
            headers.insert("x-amz-security-token", key(session)?);
        }
    }
    let names = headers.keys().copied().collect::<Vec<_>>().join(";");
    let values = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect::<String>();
    // Every operation uses the root path and a pre-sorted ASCII query.
    let canonical = format!("POST\n/\n{query}\n{values}\n{names}\n{digest}");
    let (algorithm, suffix, prefix) = if volc {
        ("HMAC-SHA256", "request", "")
    } else {
        ("AWS4-HMAC-SHA256", "aws4_request", "AWS4")
    };
    let scope = format!("{day}/{scope_region}/{service}/{suffix}");
    let input = format!(
        "{algorithm}\n{timestamp}\n{scope}\n{:x}",
        Sha256::digest(canonical)
    );
    let mut key = authenticate(format!("{prefix}{secret}").as_bytes(), day)?;
    for part in [scope_region, service, suffix] {
        key = authenticate(&key, part)?;
    }
    let signature = authenticate(&key, &input)?
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>();
    let authorization = format!(
        "{algorithm} Credential={id}/{scope}, SignedHeaders={names}, Signature={signature}"
    );
    let mut url = format!("https://{host}/");
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    let mut builder = c.post(url).body(body);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    c.send(builder.header("Authorization", authorization)).await
}
