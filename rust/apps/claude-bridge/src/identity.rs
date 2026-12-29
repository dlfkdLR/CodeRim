//! The callback may update the private quota projection only for its original
//! login. Do not expose account labels or session IDs in filenames or output.

use crate::Config;
use coderim_contracts::{read_bounded, write_once};
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const MAX_CONFIG: usize = 262_144;

pub(crate) fn digest(value: &str) -> String {
    format!("{:X}", Sha256::digest(value.as_bytes()))
}

#[derive(Deserialize)]
struct Login {
    #[serde(rename = "claudeAiOauth")]
    subscription: Subscription,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subscription {
    #[serde(rename = "accessToken", deserialize_with = "present")]
    has_access: bool,
    #[serde(rename = "refreshToken", deserialize_with = "present")]
    has_refresh: bool,
    expires_at: f64,
    scopes: Vec<String>,
}

// Verify the expected local subscription shape without retaining token values
// in the login model or using them for identity, requests or persistent state.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let text = <&str>::deserialize(d)?;
    Ok(!text.is_empty()
        && text.len() <= 65_536
        && !text.chars().any(|c| c.is_whitespace() || c.is_control()))
}

#[derive(Deserialize)]
struct Profile {
    #[serde(rename = "oauthAccount")]
    account: Account,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    email_address: String,
    organization_uuid: String,
    account_uuid: String,
}

pub fn current_scope(config: &Config) -> Option<String> {
    let credential = config.folder.join(".credentials.json");
    let login: Login = serde_json::from_slice(&read_bounded(&credential, MAX_CONFIG).ok()?).ok()?;
    let subscription = login.subscription;
    if !subscription.has_access
        || !subscription.has_refresh
        || subscription.expires_at <= 0.0
        || !subscription.scopes.iter().any(|v| v == "user:inference")
    {
        return None;
    }
    profile_scope(config)
}

pub fn profile_scope(config: &Config) -> Option<String> {
    let profile: Profile =
        serde_json::from_slice(&read_bounded(&config.profile, MAX_CONFIG).ok()?).ok()?;
    let account = profile.account;
    if [
        &account.email_address,
        &account.organization_uuid,
        &account.account_uuid,
    ]
    .iter()
    .any(|v| v.is_empty() || v.chars().count() > 320 || v.chars().any(char::is_control))
    {
        return None;
    }
    let org = account.organization_uuid;
    Some(digest(&format!(
        "{}:{org}{}",
        org.encode_utf16().count(),
        account.account_uuid
    )))
}

fn session_file(config: &Config, session: &str) -> Option<PathBuf> {
    if session.is_empty() || session.len() > 256 || session.chars().any(char::is_control) {
        return None;
    }
    Some(
        config
            .data
            .join("claude-session-scopes")
            .join(format!("{}.scope", digest(session))),
    )
}

pub fn register(config: &Config, session: &str, scope: &str) -> Result<(), &'static str> {
    let Some(path) = session_file(config, session) else {
        return Ok(());
    };
    // Existing bindings are immutable, even if the user's login changed.
    write_once(&path, scope.as_bytes()).map_err(|_| "Cannot record the local login binding.")?;
    Ok(())
}

pub fn matches(config: &Config, session: &str, scope: &str) -> bool {
    session_file(config, session)
        .and_then(|p| read_bounded(&p, 128).ok())
        .is_some_and(|bytes| bytes == scope.as_bytes())
}
