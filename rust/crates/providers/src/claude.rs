//! Read the helper's small private projection. Resolve an account scope from
//! the selected account or the local account metadata. Never use a token as
//! an identity, never feed a status callback back into a login command.
use crate::{Failure, Request, value::*};
use coderim_contracts::{Error, Profile, Provider, State, Window, read_bounded};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{env, path::PathBuf};

#[derive(Deserialize)]
struct AccountFile {
    #[serde(rename = "oauthAccount")]
    account: Account,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    organization_uuid: String,
    account_uuid: String,
}

pub(super) fn scope(request: &Request) -> Option<String> {
    if let Some(value) = request.setting("account_scope") {
        return (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| value.to_ascii_uppercase());
    }
    let path = request
        .setting("claude_profile")
        .map(PathBuf::from)
        .or_else(|| {
            let key = if request.profile == Profile::Mac {
                "HOME"
            } else {
                "USERPROFILE"
            };
            env::var_os("CLAUDE_CONFIG_DIR")
                .filter(|p| !p.is_empty())
                .or_else(|| env::var_os(key))
                .map(|p| PathBuf::from(p).join(".claude.json"))
        })?;
    if !path.is_absolute() {
        return None;
    }
    let profile: AccountFile = serde_json::from_slice(&read_bounded(&path, 262_144).ok()?).ok()?;
    let org = profile.account.organization_uuid;
    let account = profile.account.account_uuid;
    if [&org, &account]
        .iter()
        .any(|s| s.is_empty() || s.chars().count() > 320 || s.chars().any(char::is_control))
    {
        return None;
    }
    let identity = format!("{}:{org}{account}", org.encode_utf16().count());
    Some(format!("{:X}", Sha256::digest(identity.as_bytes())))
}

pub(super) fn fetch(request: &Request) -> Result<Provider, Failure> {
    let (filename, max) = match request.profile {
        Profile::Mac => ("Claude/ClaudeLimits.json", 131_072),
        Profile::Windows => ("claude-limits.json", 1_048_576),
    };
    let bytes = read_bounded(&request.data_root.join(filename), max).map_err(|err| match err {
        Error::Missing => Failure::Waiting,
        Error::Invalid => Failure::Invalid,
        _ => Failure::Unavailable,
    })?;
    let root = crate::wire::parse(&bytes)?;
    if !root.is_object() {
        return Err(Failure::Invalid);
    }
    let expected = scope(request).ok_or(Failure::Waiting)?;
    if text(&root["accountScope"]) != Some(expected.as_str()) {
        return Err(Failure::Waiting);
    }
    // The helper projection has already been matched to this profile.
    request.record_account(Some(expected))?;
    parse(request, &root, Timestamp::now())
}

fn parse(request: &Request, root: &Value, now: Timestamp) -> Result<Provider, Failure> {
    let mac = request.profile == Profile::Mac;
    let (at, limits, used, reset, labels) = if mac {
        (
            number(&root["fetchedAt"]).and_then(epoch),
            root,
            "usedPercentage",
            "resetsAt",
            [
                ("sevenDay", "claude-seven-day", "Weekly", 10080),
                ("fiveHour", "claude-five-hour", "5 hours", 300),
            ],
        )
    } else {
        (
            date(&root["updatedAt"]),
            &root["rate_limits"],
            "used_percentage",
            "resets_at",
            [
                ("five_hour", "five_hour", "5 hours", 300),
                ("seven_day", "seven_day", "Weekly", 10080),
            ],
        )
    };
    let at = at.ok_or(Failure::Invalid)?;
    let mut windows = Vec::new();
    for (key, id, label, minutes) in labels {
        let Some(item) = limits.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let percent = number(&item[used])
            .filter(|n| (0.0..=100.0).contains(n))
            .ok_or(Failure::Invalid)?;
        windows.push(Window {
            id: id.into(),
            name: label.into(),
            duration_minutes: minutes,
            used_percent: Some(percent),
            resets_at: date(&item[reset]),
            ..Default::default()
        });
    }
    if windows.is_empty() {
        return Err(Failure::Waiting);
    }
    let mut row = reading(request, windows, at)?;
    row.limits.stale_after_seconds = 900.;
    let seconds = (now.as_nanosecond() - at.as_nanosecond()) as f64 / 1e9;
    if !(-300.0..=900.0).contains(&seconds)
        || row
            .limits
            .windows
            .iter()
            .any(|w| w.resets_at.is_some_and(|t| t <= now))
    {
        row.limits.state = State::Stale;
    }
    tightest(&mut row);
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statusline_freshness_expires_after_fifteen_minutes_or_at_an_earlier_reset() {
        let now = Timestamp::from_second(1_768_478_400).unwrap();
        let req = Request::new("claude", Profile::Mac, std::path::Path::new("fixture"));
        for (age, reset, expected) in [
            (900, 30, State::Ready),
            (901, 30, State::Stale),
            (20, 0, State::Stale),
            (20, 1, State::Ready),
        ] {
            let payload = serde_json::json!({
                "fetchedAt": now.as_second() - age,
                "fiveHour": {"usedPercentage": 60, "resetsAt": now.as_second() + reset},
                "sevenDay": {"usedPercentage": 25}
            });
            let p = parse(&req, &payload, now).unwrap();
            assert_eq!(p.limits.state, expected);
            assert_eq!(p.limits.headline_id.as_deref(), Some("claude-five-hour"));
            assert_eq!(p.limits.windows[0].duration_minutes, 10080);
            assert_eq!(p.limits.windows[1].duration_minutes, 300);
        }
    }

    #[test]
    fn helper_response_binds_only_a_matching_account_without_exporting_it() {
        for profile in [Profile::Mac, Profile::Windows] {
            let tmp = tempfile::tempdir().unwrap();
            let mut request = Request::new("claude", profile, tmp.path());
            let scope = "A".repeat(64);
            let now = Timestamp::now();
            let (path, data) = match profile {
                Profile::Mac => (
                    "Claude/ClaudeLimits.json",
                    serde_json::json!({
                        "accountScope":scope,"fetchedAt":now.as_second(),
                        "fiveHour":{"usedPercentage":100}
                    }),
                ),
                Profile::Windows => (
                    "claude-limits.json",
                    serde_json::json!({
                        "accountScope":scope,"updatedAt":now.to_string(),
                        "rate_limits":{"five_hour":{"used_percentage":100}}
                    }),
                ),
            };
            let file = tmp.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, data.to_string()).unwrap();
            request
                .config
                .insert("account_scope".into(), "B".repeat(64));
            request.capture_account();
            assert_eq!(fetch(&request), Err(Failure::Waiting));
            assert!(request.measured_account() == crate::MeasuredAccount::Unreported);
            request.config.insert("account_scope".into(), scope.clone());
            request.capture_account();
            let result = fetch(&request).unwrap();
            assert_eq!(result.limits.state, State::Ready);
            assert!(!format!("{result:?}").contains(&scope));
            assert!(request.measured_account() == crate::MeasuredAccount::Verified(scope));
        }
    }
}
