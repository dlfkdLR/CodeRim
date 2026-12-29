//! User-selected, non-credential usage snapshots share the HTTP parsers.
//! No provider process is launched to collect or refresh a report.
use super::*;
use crate::{editors, google, plans, subscriptions, tools as coding};
use coderim_contracts::Profile;

pub(super) fn supported(id: &str) -> bool {
    matches!(
        id,
        "cursor"
            | "grok"
            | "glm"
            | "gemini"
            | "gemini-cli"
            | "alibabatokenplan"
            | "minimax"
            | "kimi"
            | "kiro"
            | "augment"
            | "amp"
    )
}

pub(super) fn read(
    id: &str,
    data: &Value,
    at: Timestamp,
    profile: Profile,
) -> Result<Rows, Failure> {
    let rows = match id {
        "cursor" => coding::cursor(data, profile),
        "grok" => coding::grok(data),
        "glm" => coding::glm(data),
        "gemini" | "gemini-cli" => google::exported(data, id == "gemini"),
        "alibabatokenplan" => plans::exported(data),
        "minimax" => subscriptions::minimax_report(data, at),
        "kimi" => subscriptions::kimi(data),
        "kiro" if data.get("usageBreakdownList").is_some() => editors::kiro_limits(data),
        "kiro" => editors::usage::kiro_cli(data, at),
        "augment" if data["usage"].is_string() => editors::usage::auggie(data),
        "augment" => {
            editors::augment_credits(data.get("credits").unwrap_or(data), &data["subscription"])
        }
        "amp" => {
            let raw = data["result"]["displayText"]
                .as_str()
                .or_else(|| data["displayText"].as_str())
                .filter(|s| s.len() <= 131_072 && data["ok"] != false)
                .ok_or(Failure::Invalid)?;
            editors::amp_report(raw, at)
        }
        _ => return Err(Failure::Unsupported),
    }?;
    if rows.windows.is_empty() {
        return Err(Failure::Invalid);
    }
    Ok(rows)
}
