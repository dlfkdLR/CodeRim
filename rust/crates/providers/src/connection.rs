//! Input validation shared with the connection form. Validation is local and
//! never probes a host or reads an account. Adapters also validate on use.
use crate::{cloud, editors, http, signed, windsurf};

/// Vertex's region filters results from a fixed endpoint. Kiro's profile
/// selects the host even when no region has been entered separately.
pub fn destination(id: &str, field: &str) -> bool {
    match field {
        "endpoint" => id != "wayfinder",
        "region" => id != "vertexai",
        "profile_arn" => id == "kiro",
        _ => false,
    }
}

fn region<'a>(id: &str, value: Option<&'a str>) -> Option<&'a str> {
    match (id, value) {
        ("moonshot" | "qoder" | "glm", None | Some("intl" | "international"))
        | ("glm", Some("global")) => Some("intl"),
        ("moonshot" | "qoder" | "glm", Some("china" | "cn")) | ("glm", Some("bigmodel-cn")) => {
            Some("cn")
        }
        ("alibaba" | "alibabatokenplan", None | Some("intl")) => Some("intl"),
        ("alibaba" | "alibabatokenplan", Some("cn")) => Some("cn"),
        ("alibabatokenplan", Some("cn-personal" | "intl-personal")) => value,
        ("minimax", None | Some("global")) => Some("global"),
        ("minimax", Some("cn")) => Some("cn"),
        ("kiro", Some("us-east-1" | "eu-central-1")) => value,
        ("bedrock", None) => Some("us-east-1"),
        ("doubao", None) => Some("cn-beijing"),
        ("bedrock" | "doubao", Some(s)) if signed::valid_region(s).is_ok() => value,
        ("vertexai", Some(_)) => value,
        _ => None,
    }
}

fn endpoint(id: &str, value: &str) -> Option<String> {
    let url = if id == "azureopenai" {
        cloud::azure_endpoint(value).ok()?
    } else {
        http::base_url(value, id == "wayfinder").ok()?
    };
    if url.scheme() != "https" && !matches!(id, "llmproxy" | "litellm" | "sub2api" | "wayfinder") {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

/// Validate a new input before the app invalidates a reading or replaces
/// credentials. The caller separately checks the catalog's field allowlist.
pub fn accepts(id: &str, field: &str, value: &str) -> bool {
    if value.trim().is_empty() || value.len() > 16_384 || value.chars().any(char::is_control) {
        return false;
    }
    if let Some(ok) = crate::reports::accepts(id, field, value) {
        return ok;
    }
    match (id, field) {
        (_, "region") => region(id, Some(value)).is_some(),
        (_, "endpoint") => endpoint(id, value).is_some(),
        ("kiro", "profile_arn") => {
            editors::kiro_region(value).is_ok_and(|r| region("kiro", Some(r)).is_some())
        }
        ("windsurf", "token") => windsurf::account(value).is_ok(),
        _ => true,
    }
}

/// Equivalent spellings of the same destination retain their existing key.
/// Changing a target, including resetting to a different default, does not.
pub fn changed(id: &str, field: &str, previous: Option<&str>, value: Option<&str>) -> bool {
    if previous == value || !destination(id, field) {
        return false;
    }
    match field {
        "region" => {
            !matches!((region(id, previous), region(id, value)), (Some(a), Some(b)) if a == b)
        }
        "endpoint" => {
            !matches!((previous.and_then(|v| endpoint(id, v)), value.and_then(|v| endpoint(id, v))), (Some(a), Some(b)) if a == b)
        }
        _ => true,
    }
}
