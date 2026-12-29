//! A service can reflect authorization data in a successful response, even
//! inside a plan or model label. Suppress the entire reading in that case.
use crate::{Failure, http::Client};
use coderim_contracts::Provider;
use serde_json::Value;

pub(super) fn guard(client: &Client<'_>, reading: Provider) -> Result<Provider, Failure> {
    let mut protected = Vec::new();
    for name in [
        "api_key",
        "token",
        "credential",
        "management_key",
        "admin_key",
        "session_token",
        "sec_token",
        "csrf",
        "vibe_credential",
        "vibe_csrf",
        "access_key_id",
    ] {
        let Some(raw) = client.setting(name) else {
            continue;
        };
        protected.push(raw.to_owned());
        if name.ends_with("credential") {
            for part in raw.split(';').take(128) {
                if let Some((_, value)) = part.split_once('=')
                    && value.len() >= 8
                {
                    protected.push(value.trim().to_owned());
                }
            }
        }
        if name == "token"
            && raw.starts_with('{')
            && let Ok(Value::Object(obj)) = crate::wire::parse(raw.as_bytes())
        {
            for (field, value) in obj {
                if field.to_ascii_lowercase().contains("token")
                    && let Value::String(secret) = value
                {
                    protected.push(secret);
                }
            }
        }
    }
    if let Some(secret) = client
        .ollama_env
        .as_ref()
        .filter(|_| client.id() == "ollama")
    {
        protected.push(secret.trim().into());
    }
    protected.retain(|s| s.len() >= 8);
    if protected.is_empty() {
        return Ok(reading);
    }
    let contains = |s: &str| protected.iter().any(|needle| s.contains(needle.as_str()));
    let limits = &reading.limits;
    if reading.plan.as_deref().is_some_and(contains)
        || limits.message.as_deref().is_some_and(contains)
        || limits.windows.iter().any(|w| {
            [
                Some(w.id.as_str()),
                Some(w.name.as_str()),
                w.unit.as_deref(),
                w.display_value.as_deref(),
                w.group.as_deref(),
                w.account_limit_name.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(contains)
        })
        || limits.cost_usage.as_ref().is_some_and(|cost| {
            contains(&cost.currency)
                || contains(&cost.history_label)
                || cost
                    .entries
                    .iter()
                    .filter_map(|entry| entry.model.as_deref())
                    .any(contains)
        })
    {
        return Err(Failure::Invalid);
    }
    Ok(reading)
}
