//! The signed macOS app-server and the user's selected Windows CLI both
//! speak newline-delimited JSON-RPC. Only request read-only quota data.
//! A bounded, ordered handshake avoids copying auth files or tokens.
use crate::{CodexSignIn, Failure, Identity, LocalSignIn, Request, value::*};
use coderim_contracts::{Profile, Provider, Window};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

const MAX_REPLY: u64 = 2_097_152;
const INITIALIZED: &[u8] = br#"{"method":"initialized","params":{}}
{"id":2,"method":"account/rateLimits/read"}
"#;

async fn app_server(request: &Request) -> Result<Command, Failure> {
    let executable = resolve(request).await?;
    request.check()?;
    let mut command = clean_command(&executable);
    if let Some(home) = request.setting("codex_home") {
        if !Path::new(home).is_absolute() {
            return Err(Failure::Invalid);
        }
        command.env("CODEX_HOME", home);
    }
    command.arg("app-server");
    Ok(command)
}

pub(super) async fn fetch(request: &Request) -> Result<Provider, Failure> {
    read_quota(app_server(request).await?, request).await
}

async fn read_quota(command: Command, request: &Request) -> Result<Provider, Failure> {
    let (response, identity) = tokio::time::timeout(Duration::from_secs(15), rpc(command, request))
        .await
        .map_err(|_| Failure::Unavailable)??;
    let row = crate::checked(request, parse(request, &response, Timestamp::now())?)?;
    if let (Some(measurement), Some(identity)) = (&request.measurement, identity) {
        measurement
            .identity
            .set(Box::new(identity))
            .map_err(|_| Failure::Invalid)?;
    }
    Ok(row)
}

fn clean_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.env_clear();
    for key in [
        "HOME",
        "TMPDIR",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "__CF_USER_TEXT_ENCODING",
        "CODEX_HOME",
        "XDG_CONFIG_HOME",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
        "SystemRoot",
        "SystemDrive",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
        "USERNAME",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    command
}

pub(super) async fn resolve(request: &Request) -> Result<PathBuf, Failure> {
    let candidates: Vec<PathBuf> = if let Some(path) = request.setting("codex_path") {
        vec![path.into()]
    } else if cfg!(target_os = "macos") {
        mac_candidates(env::var_os("HOME").as_deref().map(Path::new))
    } else if cfg!(windows) {
        env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("codex.exe"))
            .collect()
    } else {
        return Err(Failure::Unsupported);
    };
    let mut exists = false;
    for candidate in candidates {
        request.check()?;
        if !candidate.is_absolute() {
            continue;
        }
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        exists = true;
        if cfg!(target_os = "macos") {
            if path.file_name().is_none_or(|v| v != "codex") {
                continue;
            }
            let status = clean_command(Path::new("/usr/bin/codesign"))
                .args([
                    "--verify",
                    "--all-architectures",
                    r#"-R=anchor apple generic and identifier "codex" and certificate leaf[subject.OU] = "2DC432GLL2""#,
                ])
                .arg(&path).status().await;
            if !status.is_ok_and(|s| s.success())
                || candidate.canonicalize().ok().as_ref() != Some(&path)
            {
                continue;
            }
        } else if !cfg!(windows)
            || !path
                .file_name()
                .is_some_and(|v| v.eq_ignore_ascii_case("codex.exe"))
        {
            continue;
        }
        return Ok(path);
    }
    Err(if exists {
        Failure::AccessDenied
    } else {
        Failure::NeedsAuth
    })
}

// GUI applications may not inherit a shell PATH. Every candidate, including
// the resolved target of a standalone installation, must pass the same
// signature and path checks in resolve().
fn mac_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    let home = home.filter(|p| p.is_absolute());
    let mut paths = Vec::new();
    for base in
        std::iter::once(PathBuf::from("/Applications")).chain(home.map(|p| p.join("Applications")))
    {
        for app in ["ChatGPT", "Codex"] {
            let root = base.join(format!("{app}.app/Contents/Resources"));
            paths.push(root.join("codex-cli/CodexCLI.app/Contents/MacOS/codex"));
            paths.push(root.join("codex"));
        }
    }
    if let Some(home) = home {
        paths.push(home.join(".local/bin/codex"));
    }
    paths.extend(["/opt/homebrew/bin/codex", "/usr/local/bin/codex"].map(PathBuf::from));
    paths
}

fn rpc_error(error: &Value) -> Failure {
    let category = integer(&error["code"])
        .and_then(|n| u16::try_from(n).ok())
        .map(failure_code);
    if let Some(failure) = category
        && failure != Failure::Invalid
    {
        return failure;
    }
    let msg = text(&error["message"]).unwrap_or("").to_ascii_lowercase();
    if [
        "login",
        "log in",
        "sign in",
        "not authenticated",
        "unauthorized",
        "authentication",
    ]
    .iter()
    .any(|s| msg.contains(s))
    {
        Failure::NeedsAuth
    } else if msg.contains("forbidden") || msg.contains("denied") {
        Failure::AccessDenied
    } else if msg.contains("too many requests") || msg.contains("rate limited") {
        Failure::RateLimited
    } else {
        Failure::Unavailable
    }
}

async fn rpc(command: Command, request: &Request) -> Result<(Value, Option<Identity>), Failure> {
    // Default profiles can be switched outside CodeRim. Ask the same
    // authorized process which account owns the reading on both sides of
    // the request. A single handshake bounds all three calls together.
    if request.measurement.is_some() {
        exchange(command, request.profile, Query::Measured(request)).await
    } else {
        exchange(command, request.profile, Query::Limits).await
    }
}

const READ_ACCOUNT: &[u8] = br#"{"method":"initialized","params":{}}
{"id":2,"method":"account/read","params":{"refreshToken":false}}
"#;
const READ_CONFIG: &[u8] = br#"{"method":"initialized","params":{}}
{"id":2,"method":"config/read","params":{"includeLayers":false}}
"#;
const READ_LIMITS: &[u8] = br#"{"id":3,"method":"account/rateLimits/read"}
"#;
const RECHECK_ACCOUNT: &[u8] = br#"{"id":4,"method":"account/read","params":{"refreshToken":false}}
"#;
pub(super) async fn local_sign_in(request: &Request) -> Result<LocalSignIn, Failure> {
    let (result, _) = exchange(
        app_server(request).await?,
        request.profile,
        Query::Identity {
            require_id: request.require_codex_account_id,
        },
    )
    .await?;
    login_from_account(&result)
}

fn login_from_account(result: &Value) -> Result<LocalSignIn, Failure> {
    let account = &result["account"];
    if !account["email"].is_null() {
        return account_identity(result).map(LocalSignIn::Account);
    }
    // The app-server schema allows a null ChatGPT email and also names
    // non-ChatGPT connections. Do not infer either from a file or plan name.
    explicit_id(account)?;
    let method = match account["type"].as_str() {
        Some("chatgpt") => CodexSignIn::ChatGpt,
        Some("apiKey") => CodexSignIn::ApiKey,
        Some("amazonBedrock") => CodexSignIn::AmazonBedrock,
        Some("gcp") => CodexSignIn::Gcp,
        _ => return Err(Failure::NeedsAuth),
    };
    Ok(LocalSignIn::Method(method))
}

fn account_identity(result: &Value) -> Result<Identity, Failure> {
    use sha2::{Digest, Sha256};
    let account = &result["account"];
    let clean =
        |s: &&str| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
    let name = account["email"]
        .as_str()
        .filter(clean)
        .ok_or(Failure::NeedsAuth)?;
    let workspace = account["workspaceName"]
        .as_str()
        .filter(clean)
        .or_else(|| account["planType"].as_str().filter(clean))
        .unwrap_or("Codex");
    let scope = explicit_id(account)?.unwrap_or(workspace);
    Ok(Identity {
        label: name.into(),
        workspace: workspace.into(),
        scope: format!("{:x}", Sha256::digest(format!("{name}\0{scope}"))),
    })
}

enum Query<'a> {
    Limits,
    Config(&'a Path),
    Identity { require_id: bool },
    Measured(&'a Request),
}

// Ask the signed CLI for the effective configuration, including managed
// settings. Never force a credentials backend or change the user's config.
pub(super) async fn switch_policy(
    request: &Request,
    home: &Path,
    workspace: &str,
) -> Result<(), Failure> {
    let mut command = app_server(request).await?;
    command
        .env("CODEX_HOME", home)
        .current_dir(home.parent().ok_or(Failure::Invalid)?);
    let (reply, _) = exchange(command, request.profile, Query::Config(home)).await?;
    validate_policy(&reply["config"], workspace)
}

fn validate_policy(config: &Value, workspace: &str) -> Result<(), Failure> {
    if !config.is_object() || workspace.is_empty() {
        return Err(Failure::Invalid);
    }
    let storage = &config["cli_auth_credentials_store"];
    if !storage.is_null() && storage != "file" {
        return Err(Failure::Unsupported);
    }
    let method = &config["forced_login_method"];
    let allowed = match &config["forced_chatgpt_workspace_id"] {
        Value::Null => true,
        Value::String(id) => id == workspace,
        Value::Array(ids) => {
            ids.iter().all(Value::is_string) && ids.iter().any(|id| id == workspace)
        }
        _ => false,
    };
    if (!method.is_null() && method != "chatgpt") || !allowed {
        return Err(Failure::AccessDenied);
    }
    Ok(())
}

fn explicit_id(account: &Value) -> Result<Option<&str>, Failure> {
    let mut owner = None;
    for key in ["accountId", "workspaceId"] {
        let field = &account[key];
        if !field.is_null() {
            let id = checked_id(field)?;
            if owner.is_some_and(|previous| previous != id) {
                return Err(Failure::NeedsAuth);
            }
            owner = Some(id);
        }
    }
    Ok(owner)
}

fn checked_id(field: &Value) -> Result<&str, Failure> {
    field
        .as_str()
        .filter(|s| {
            !s.is_empty() && s.trim() == *s && s.len() <= 256 && !s.chars().any(char::is_control)
        })
        .ok_or(Failure::NeedsAuth)
}

// A default login may omit IDs altogether. If present, the two account
// replies must agree with each other and with the owner of the quota.
fn consistent_id<'a>(
    first: &'a Value,
    last: &Value,
    quota: &'a Value,
) -> Result<Option<&'a str>, Failure> {
    let initial = explicit_id(&first["account"])?;
    if initial != explicit_id(&last["account"])? {
        return Err(Failure::NeedsAuth);
    }
    if quota["accountId"].is_null() {
        return Ok(initial);
    }
    let id = checked_id(&quota["accountId"])?;
    if initial.is_some_and(|old| old != id) {
        return Err(Failure::NeedsAuth);
    }
    Ok(Some(id))
}

/// Some official app-server versions include the actual workspace ID only
/// at the top level of account/rateLimits/read. Never substitute a plan,
/// display name or a different reading's owner for the ID in a saved link.
fn verified_owner(mut first: Value, last: &Value, quota: &Value) -> Result<Value, Failure> {
    if account_identity(&first)? != account_identity(last)? {
        return Err(Failure::NeedsAuth);
    }
    let id = consistent_id(&first, last, quota)?
        .ok_or(Failure::NeedsAuth)?
        .to_owned();
    first["account"]["accountId"] = Value::String(id);
    Ok(first)
}

fn default_reading(
    request: &Request,
    first: Value,
    last: Value,
    quota: Result<Value, Failure>,
) -> Result<(Value, Option<Identity>), Failure> {
    let before = account_identity(&first).ok();
    let after = account_identity(&last).ok();
    let scope = before.as_ref().map(|i| &i.scope);
    // A conflicting owner invalidates the reading itself, even when the
    // account labels match or neither account reply supplied an email.
    if scope != after.as_ref().map(|i| &i.scope)
        || consistent_id(&first, &last, quota.as_ref().unwrap_or(&Value::Null)).is_err()
    {
        request.record_account(None)?;
        return Err(Failure::NeedsAuth);
    }
    // A quota-only ID must not change the default login's established
    // scope. Keep that scope for retry decisions even when quota failed.
    request.record_account(scope.cloned())?;
    let quota = quota?;
    let preview = before.filter(|identity| after.as_ref() == Some(identity));
    Ok((quota, preview))
}

async fn exchange(
    mut command: Command,
    profile: Profile,
    query: Query<'_>,
) -> Result<(Value, Option<Identity>), Failure> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Failure::Unavailable)?;
    let mut stdin = child.stdin.take().ok_or(Failure::Unavailable)?;
    let max = if profile == Profile::Mac {
        MAX_REPLY
    } else {
        MAX_REPLY / 2
    };
    let output = child
        .stdout
        .take()
        .ok_or(Failure::Unavailable)?
        .take(max + 1);
    let mut reader = BufReader::new(output);
    let hello = json!({
        "id": 1, "method": "initialize",
        "params": {
            "clientInfo": {"name": "coderim", "title": "CodeRim", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"optOutNotificationMethods": ["remoteControl/status/changed"]}
        }
    });
    stdin
        .write_all(format!("{hello}\n").as_bytes())
        .await
        .map_err(|_| Failure::Unavailable)?;
    let mut expected = 1;
    let mut first = None;
    let mut limits = None;
    let mut size = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| Failure::Unavailable)?;
        size += n;
        if n == 0 || size > max as usize {
            return Err(Failure::Invalid);
        }
        let Ok(mut root) = crate::wire::parse(&line) else {
            continue;
        };
        let Some(id) = integer(&root["id"]) else {
            continue;
        };
        if id != expected {
            continue;
        }
        let result = if let Some(error) = root.get("error") {
            Err(rpc_error(error))
        } else if root["result"].is_object() {
            Ok(root["result"].take())
        } else {
            Err(Failure::Invalid)
        };
        let next = match (id, &query) {
            (1, _) => {
                let initialized = result?;
                match query {
                    Query::Limits => INITIALIZED,
                    Query::Config(expected) => {
                        if let Some(actual) = initialized.get("codexHome")
                            && actual.as_str().map(Path::new) != Some(expected)
                        {
                            return Err(Failure::AccessDenied);
                        }
                        READ_CONFIG
                    }
                    _ => READ_ACCOUNT,
                }
            }
            (2, Query::Identity { require_id: true })
                if result.as_ref().is_ok_and(|v| {
                    account_identity(v).is_ok() && explicit_id(&v["account"]) == Ok(None)
                }) =>
            {
                first = result.ok();
                READ_LIMITS
            }
            (2, Query::Measured(_)) => {
                first = result.ok();
                READ_LIMITS
            }
            (3, _) => {
                // Even if quota failed, check the owner before retaining old data.
                limits = Some(result);
                RECHECK_ACCOUNT
            }
            (_, binding) => {
                drop(stdin);
                // The server can outlive stdin. Reap it before returning.
                if tokio::time::timeout(Duration::from_millis(200), child.wait())
                    .await
                    .is_err()
                {
                    let _ = child.kill().await;
                }
                let require_id = match binding {
                    Query::Limits | Query::Config(_) | Query::Identity { require_id: false } => {
                        return result.map(|value| (value, None));
                    }
                    Query::Identity { require_id: true } if id == 2 => {
                        let identity = result?;
                        explicit_id(&identity["account"])?.ok_or(Failure::NeedsAuth)?;
                        return Ok((identity, None));
                    }
                    Query::Identity { require_id: true } => true,
                    Query::Measured(r) => {
                        r.check()?;
                        r.require_codex_account_id
                    }
                };
                let quota = limits.ok_or(Failure::Invalid)?;
                if require_id {
                    let owner = first.zip(result.ok()).ok_or(Failure::NeedsAuth).and_then(
                        |(start, end)| {
                            verified_owner(start, &end, quota.as_ref().unwrap_or(&Value::Null))
                        },
                    );
                    if let Query::Measured(r) = binding {
                        let identity = owner.and_then(|v| account_identity(&v));
                        r.record_account(identity.as_ref().ok().map(|i| i.scope.clone()))?;
                        let identity = identity?;
                        return Ok((quota?, Some(identity)));
                    }
                    return owner.map(|value| (value, None));
                }
                let Query::Measured(request) = binding else {
                    return Err(Failure::Invalid);
                };
                return default_reading(
                    request,
                    first.unwrap_or(Value::Null),
                    result.unwrap_or(Value::Null),
                    quota,
                );
            }
        };
        expected += 1;
        stdin
            .write_all(next)
            .await
            .map_err(|_| Failure::Unavailable)?;
    }
}

fn band(minutes: i64) -> String {
    match minutes {
        270..=330 => "5 hours".into(),
        9000..=11000 => "Weekly".into(),
        1 => "1 minute".into(),
        1440..=2879 => "1 day".into(),
        n if n >= 1440 => format!("{} days", n / 1440),
        n => format!("{n} minutes"),
    }
}

fn bucket(
    key: &str,
    group: &Value,
    profile: Profile,
    windows: &mut Vec<Window>,
) -> Result<(), Failure> {
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._/".contains(&b))
    {
        return Err(Failure::Invalid);
    }
    let name = text(&group["limitName"]).or_else(|| text(&group["modelName"]));
    let fallback = match key {
        "codex" => "Codex".to_owned(),
        "codex_bengalfox" => "GPT-5.3-Codex-Spark".to_owned(),
        _ => key.replace('_', " "),
    };
    let mut seen = BTreeSet::new();
    for slot in ["primary", "secondary"] {
        let item = &group[slot];
        let Some(minutes) =
            integer(&item["windowDurationMins"]).filter(|n| (1..=i64::from(i32::MAX)).contains(n))
        else {
            continue;
        };
        let Some(used) = number(&item["usedPercent"])
            .or_else(|| number(&item["remainingPercent"]).map(|n| 100. - n))
        else {
            continue;
        };
        let reset = number(&item["resetsAt"]);
        if !seen.insert((minutes, reset.map(f64::to_bits))) {
            continue;
        }
        let label = band(minutes);
        let (id, label) = match profile {
            Profile::Windows => (
                format!("{key}.{slot}"),
                if key.eq_ignore_ascii_case("codex") {
                    label
                } else {
                    format!("{key} · {label}")
                },
            ),
            Profile::Mac => (format!("{key}|{minutes}|{:?}", reset.unwrap_or(-1.)), label),
        };
        windows.push(Window {
            id,
            name: label,
            duration_minutes: minutes,
            used_percent: Some(used.clamp(0., 100.)),
            resets_at: reset.and_then(epoch),
            group: Some(name.unwrap_or(&fallback).to_owned()),
            account_limit_name: name.map(str::to_owned),
            ..Default::default()
        });
    }
    Ok(())
}

fn reset_credits(source: &Value) -> Option<Window> {
    let count = integer(source.get("availableCount").unwrap_or(&source["count"])).map(|n| n.max(0));
    let unlimited = source["unlimited"].as_bool() == Some(true);
    let expires = ["expiresAt", "expiry", "resetsAt"]
        .into_iter()
        .find_map(|k| source.get(k))
        .and_then(number)
        .and_then(epoch);
    if count.is_none() && !unlimited && expires.is_none() {
        return None;
    }
    Some(Window {
        id: "rate-limit-reset-credits".into(),
        name: "Reset credits".into(),
        resets_at: expires,
        remaining_count: if unlimited { None } else { count },
        unit: Some("resets".into()),
        display_value: if unlimited {
            Some("Unlimited resets".into())
        } else if count.is_none() {
            Some("Reset count unavailable".into())
        } else {
            None
        },
        ..Default::default()
    })
}

fn parse(request: &Request, result: &Value, at: Timestamp) -> Result<Provider, Failure> {
    let mut windows = Vec::new();
    let groups = result["rateLimitsByLimitId"]
        .as_object()
        .filter(|m| !m.is_empty());
    if let Some(groups) = groups {
        if groups.len() > 256 {
            return Err(Failure::Invalid);
        }
        for (key, value) in groups {
            bucket(key, value, request.profile, &mut windows)?;
        }
    } else {
        bucket(
            "codex",
            &result["rateLimits"],
            request.profile,
            &mut windows,
        )?;
    }
    windows.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(a.duration_minutes.cmp(&b.duration_minutes))
    });
    let plan = request
        .setting("plan")
        .or_else(|| text(&result["rateLimits"]["planType"]))
        .or_else(|| text(&result["rateLimitsByLimitId"]["codex"]["planType"]));
    if plan.is_some_and(|s| s.eq_ignore_ascii_case("pro"))
        && windows
            .iter()
            .any(|win| !(270..=330).contains(&win.duration_minutes))
    {
        windows.retain(|win| !(270..=330).contains(&win.duration_minutes));
    }
    let one_group = windows
        .first()
        .is_some_and(|first| windows.iter().all(|w| w.group == first.group));
    for win in &mut windows {
        if one_group || request.profile == Profile::Windows {
            win.group = None;
        }
        if request.profile == Profile::Mac {
            win.account_limit_name = None;
        }
    }
    if let Some(credits) = reset_credits(&result["rateLimitResetCredits"]) {
        windows.push(credits);
    }
    let mut row = reading(request, windows, at)?;
    row.plan = plan
        .filter(|s| {
            s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
        })
        .map(str::to_owned);
    tightest(&mut row);
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_checks_effective_storage_login_method_and_managed_workspaces() {
        for config in [
            json!({}),
            json!({"cli_auth_credentials_store":"file","forced_login_method":"chatgpt"}),
            json!({"forced_chatgpt_workspace_id":"one"}),
            json!({"forced_chatgpt_workspace_id":["two","one"]}),
        ] {
            assert_eq!(validate_policy(&config, "one"), Ok(()));
        }
        for config in [
            Value::Null,
            json!({"cli_auth_credentials_store":"keyring"}),
            json!({"cli_auth_credentials_store":"auto"}),
            json!({"forced_login_method":"api"}),
            json!({"forced_chatgpt_workspace_id":"two"}),
            json!({"forced_chatgpt_workspace_id":[false,"one"]}),
            json!({"forced_chatgpt_workspace_id":[]}),
        ] {
            assert!(validate_policy(&config, "one").is_err());
        }
    }

    #[test]
    fn mac_cli_discovery_uses_fixed_locations_without_a_shell_path() {
        // The simulated home must be absolute on the test host. The fixed
        // system locations are always macOS paths, even on Windows runners.
        let home = Path::new(if cfg!(windows) {
            r"C:\Users\example"
        } else {
            "/Users/example"
        });
        let locations = mac_candidates(Some(home));
        assert_eq!(
            locations[0],
            Path::new(
                "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex"
            )
        );
        assert!(locations.contains(&PathBuf::from(
            "/Applications/Codex.app/Contents/Resources/codex"
        )));
        assert!(locations.contains(&home.join(".local/bin/codex")));
        assert!(locations.contains(&home.join("Applications/Codex.app/Contents/Resources/codex")));
        assert!(locations.contains(&PathBuf::from("/opt/homebrew/bin/codex")));
        assert!(locations.contains(&PathBuf::from("/usr/local/bin/codex")));
        assert!(
            locations
                .iter()
                .all(|p| p.has_root() && p.ends_with("codex"))
        );
        assert_eq!(
            mac_candidates(Some(Path::new("relative"))),
            mac_candidates(None)
        );
    }

    #[test]
    fn separated_limits_tightest_pro_policy_and_credits() {
        let root = json!({
            "rateLimits":{"primary":{"windowDurationMins":60,"usedPercent":100}},
            "rateLimitsByLimitId":{
                "codex":{"primary":{"windowDurationMins":300,"usedPercent":95},"secondary":{"windowDurationMins":10080,"remainingPercent":8,"resetsAt":1900000000.125}},
                "codex_bengalfox":{"primary":{"windowDurationMins":10080,"usedPercent":56},"secondary":{"windowDurationMins":10080,"usedPercent":56}}
            },
            "rateLimitResetCredits":{"availableCount":2,"expiresAt":1900000000}
        });
        for profile in [Profile::Mac, Profile::Windows] {
            let mut req = Request::new("codex", profile, Path::new("fixture"));
            for pro in [false, true] {
                if pro {
                    req.config.insert("plan".into(), "pro".into());
                }
                let row = parse(&req, &root, Timestamp::UNIX_EPOCH).unwrap();
                assert_eq!(row.limits.windows.len(), if pro { 3 } else { 4 });
                assert_eq!(
                    row.headline(profile).unwrap().used_percent,
                    Some(if pro { 92. } else { 95. })
                );
                assert_eq!(row.limits.windows.last().unwrap().remaining_count, Some(2));
                assert_eq!(
                    row.limits
                        .windows
                        .iter()
                        .find(|w| w.used_percent == Some(92.))
                        .unwrap()
                        .resets_at
                        .unwrap()
                        .subsec_nanosecond(),
                    125_000_000
                );
                assert!(row.local_usage.is_none());
            }
            let legacy = json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":120.0},"secondary":{"windowDurationMins":true,"usedPercent":99}}});
            let fallback = parse(&req, &legacy, Timestamp::UNIX_EPOCH).unwrap();
            assert_eq!(fallback.limits.windows.len(), 1);
            assert_eq!(fallback.limits.windows[0].used_percent, Some(100.));
            assert_eq!(
                parse(&req, &json!({}), Timestamp::UNIX_EPOCH),
                Err(Failure::Unavailable)
            );
        }
    }

    #[test]
    fn identity_needs_account_information_and_is_scoped_to_the_workspace() {
        let sample = |id: &str| {
            account_identity(&json!({"account":{"email":"user@example.invalid","workspaceId":id,"workspaceName":"Test"}})).unwrap()
        };
        assert_ne!(sample("a").scope, sample("b").scope);
        assert!(account_identity(&json!({"account":null})).is_err());
    }

    #[test]
    fn sign_in_method_is_evidence_of_a_tool_connection_but_not_an_account() {
        for (kind, method) in [
            ("chatgpt", CodexSignIn::ChatGpt),
            ("apiKey", CodexSignIn::ApiKey),
            ("amazonBedrock", CodexSignIn::AmazonBedrock),
            ("gcp", CodexSignIn::Gcp),
        ] {
            let value = json!({"account":{"type":kind,"email":null}});
            assert!(matches!(login_from_account(&value),Ok(LocalSignIn::Method(m)) if m == method));
            assert!(matches!(account_identity(&value), Err(Failure::NeedsAuth)));
        }
        for account in [
            Value::Null,
            json!({}),
            json!({"planType":"plus"}),
            json!({"type":"future"}),
            json!({"type":"chatgpt","email":" "}),
            json!({"type":"chatgpt","email":false}),
            json!({"type":"chatgpt","email":null,"accountId":"a","workspaceId":"b"}),
        ] {
            assert!(matches!(
                login_from_account(&json!({"account":account})),
                Err(Failure::NeedsAuth)
            ));
        }
        assert!(matches!(login_from_account(&json!({"account":{
            "type":"chatgpt","email":"a@example.invalid","workspaceName":"Work"}})),
            Ok(LocalSignIn::Account(i)) if i.label=="a@example.invalid" && i.workspace=="Work"));
    }

    #[test]
    fn account_id_aliases_must_be_valid_and_agree() {
        let account = |id: Value, workspace: Value| json!({"account":{"email":"a@example.invalid","accountId":id,"workspaceId":workspace}});
        let one = json!("one");
        let expected = account_identity(&account(one.clone(), Value::Null)).unwrap();
        for id in [Value::Null, one.clone()] {
            let value = account(id, one.clone());
            assert!(account_identity(&value).unwrap() == expected);
        }
        for bad in [
            json!("two"),
            json!(""),
            json!(" one"),
            json!("one\n"),
            json!("x".repeat(257)),
            json!(42),
            json!(false),
        ] {
            for value in [account(bad.clone(), one.clone()), account(one.clone(), bad)] {
                assert_eq!(account_identity(&value).err(), Some(Failure::NeedsAuth));
            }
        }
    }

    #[test]
    fn rpc_errors_never_export_server_messages() {
        for (code, expected) in [
            (401, Failure::NeedsAuth),
            (403, Failure::AccessDenied),
            (429, Failure::RateLimited),
            (500, Failure::Unavailable),
        ] {
            assert_eq!(
                rpc_error(&json!({"code":code,"message":"private server details"})),
                expected
            );
        }
        assert_eq!(
            rpc_error(&json!({"code":-32000,"message":"Not authenticated"})),
            Failure::NeedsAuth
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn real_pipes_handshake_receives_no_secrets_and_ignores_unrelated_ids() {
        let mut mock = clean_command(Path::new("/bin/sh"));
        mock.args(["-c",r#"
        IFS= read -r first || exit 1
        case "$first" in *'"method":"initialize"'*) ;; *) exit 2 ;; esac
        echo '{"id":2,"result":{"injected":true}}'
        echo '{"id":1,"result":{}}'
        IFS= read -r second || exit 3
        IFS= read -r third || exit 4
        case "$second" in *'"method":"initialized"'*) ;; *) exit 5 ;; esac
        case "$third" in *'"method":"account/rateLimits/read"'*) ;; *) exit 6 ;; esac
        echo '{"id":true,"result":{}}'
        echo '{"id":2,"result":{"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":44}}}}'
        "#]);
        let request = Request::new("codex", Profile::Mac, Path::new("/"));
        let (result, identity) = tokio::time::timeout(Duration::from_secs(2), rpc(mock, &request))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["rateLimits"]["primary"]["usedPercent"], 44);
        assert!(identity.is_none());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn account_check_brackets_the_reading_on_one_mock_server() {
        use crate::MeasuredAccount;
        let account = |id| json!({"account":{"email":"sample@example.invalid","workspaceId":id}});
        let a = account("one");
        let b = account("two");
        let unknown = json!({"account":null});
        let ok = json!({"id":3,"result":{"rateLimits":{"primary":{"usedPercent":8}}}});
        let limited = json!({"id":3,"error":{"code":429}});
        for (first, quota, last, expected) in [
            (&a, &ok, &a, None),
            (&a, &ok, &b, Some(Failure::NeedsAuth)),
            (&a, &limited, &b, Some(Failure::NeedsAuth)),
            (&a, &ok, &unknown, Some(Failure::NeedsAuth)),
            (&unknown, &ok, &unknown, None),
            (&b, &limited, &b, Some(Failure::RateLimited)),
        ] {
            let mock = account_server(first, quota, last);
            let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
            request.capture_account();
            let result = tokio::time::timeout(Duration::from_secs(2), rpc(mock, &request))
                .await
                .unwrap();
            assert_eq!(result.err(), expected);
            if first == last && first != &unknown {
                assert!(
                    request.measured_account()
                        == MeasuredAccount::Verified(account_identity(first).unwrap().scope)
                );
            } else {
                assert!(request.measured_account() == MeasuredAccount::Unknown);
            }
        }
    }
    #[cfg(unix)]
    fn account_server(first: &Value, quota: &Value, last: &Value) -> Command {
        let mut mock = clean_command(Path::new("/bin/sh"));
        mock.args(["-c", r#"
            IFS= read -r hello || exit 1
            echo '{"id":1,"result":{}}'
            IFS= read -r initialized || exit 2
            IFS= read -r request || exit 3
            case "$request" in *'"method":"account/read"'*'"refreshToken":false'*) ;; *) exit 4 ;; esac
            printf '%s\n' "$1"
            IFS= read -r request || exit 5
            case "$request" in *'"method":"account/rateLimits/read"'*) ;; *) exit 6 ;; esac
            printf '%s\n' "$2"
            IFS= read -r request || exit 7
            case "$request" in *'"method":"account/read"'*'"refreshToken":false'*) ;; *) exit 8 ;; esac
            printf '%s\n' "$3"
            "#, "fixture"])
                .arg(json!({"id":2,"result":first}).to_string())
                .arg(quota.to_string())
                .arg(json!({"id":4,"result":last}).to_string());
        mock
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn default_identity_probe_finishes_after_account_read_without_quota() {
        let account = json!({"account":{"email":"sample@example.invalid","planType":"pro"}});
        let mock = account_server(
            &account,
            &json!({"id":3,"error":{"code":403}}),
            &Value::Null,
        );
        let (result, preview) = tokio::time::timeout(
            Duration::from_secs(2),
            exchange(mock, Profile::Mac, Query::Identity { require_id: false }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result, account);
        assert!(preview.is_none());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn successful_measurement_yields_one_private_preview_with_the_exact_measured_scope() {
        use crate::MeasuredAccount;

        let account = json!({"account":{"email":"preview@example.invalid",
            "workspaceName":"Private workspace"}});
        let mut explicit = account.clone();
        explicit["account"]["accountId"] = json!("account-one");
        let quota = json!({"id":3,"result":{"accountId":"account-one",
            "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":8}}}});
        for (source, require_id, expected) in [
            (&account, false, &account),
            (&explicit, false, &explicit),
            (&account, true, &explicit),
        ] {
            let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
            request.require_codex_account_id = require_id;
            request.capture_account();
            let row = read_quota(account_server(source, &quota, source), &request)
                .await
                .unwrap();
            let expected = account_identity(expected).unwrap();
            let bytes = coderim_contracts::Snapshot {
                generated_at: Timestamp::now(),
                providers: vec![row],
            }
            .encode(request.profile, false)
            .unwrap();
            let exported = String::from_utf8(bytes).unwrap();
            for private in [
                &expected.label[..],
                &expected.workspace,
                &expected.scope,
                "account-one",
            ] {
                assert!(!exported.contains(private));
            }
            let owner = MeasuredAccount::Verified(expected.scope.clone());
            assert!(request.measured_account() == owner);
            assert!(request.take_measured_identity() == Some(expected));
            assert!(request.take_measured_identity().is_none());
            assert!(request.measured_account() == owner);
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn failed_or_ambiguous_measurements_never_offer_a_preview() {
        use crate::MeasuredAccount;
        let account = json!({"account":{"email":"a@example.invalid","workspaceId":"one",
            "workspaceName":"First"}});
        let mut changed = account.clone();
        changed["account"]["workspaceId"] = json!("two");
        let mut renamed = account.clone();
        renamed["account"]["workspaceName"] = json!("Second");
        let unknown = json!({"account":null});
        let success = json!({"id":3,"result":{
            "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":8}}}});
        let mut quota_only = success.clone();
        quota_only["result"]["accountId"] = json!("two");
        let limited = json!({"id":3,"error":{"code":429}});
        let malformed = json!({"id":3,"result":{"rateLimits":{}}});
        for (first, quota, last, error) in [
            (&account, &success, &changed, Some(Failure::NeedsAuth)),
            (&account, &limited, &account, Some(Failure::RateLimited)),
            (&account, &malformed, &account, Some(Failure::Unavailable)),
            (&unknown, &success, &unknown, None),
            (&unknown, &quota_only, &unknown, None),
            (&account, &success, &renamed, None),
        ] {
            let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
            request.capture_account();
            let result = read_quota(account_server(first, quota, last), &request).await;
            assert_eq!(result.err(), error);
            let owner = if first == &unknown || error == Some(Failure::NeedsAuth) {
                MeasuredAccount::Unknown
            } else {
                MeasuredAccount::Verified(account_identity(first).unwrap().scope)
            };
            assert!(request.measured_account() == owner);
            assert!(request.take_measured_identity().is_none());
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn conflicting_or_malformed_owner_rejects_the_reading_and_its_scope() {
        let account = json!({"account":{"email":"a@example.invalid","workspaceId":"one"}});
        let unlabelled = json!({"account":{"workspaceId":"one"}});
        let mut contradictory = account.clone();
        contradictory["account"]["accountId"] = json!("two");
        let mut malformed = account.clone();
        malformed["account"]["accountId"] = json!(false);
        let quota = |id: Value| {
            json!({"id":3,"result":{"accountId":id,
            "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":8}}}})
        };
        for (first, id, last) in [
            (&account, json!("two"), &account),
            (&unlabelled, json!("two"), &unlabelled),
            (&account, json!(" one"), &account),
            (&account, json!(42), &account),
            (&contradictory, json!("two"), &contradictory),
            (&malformed, json!("one"), &malformed),
            (&account, json!("one"), &malformed),
        ] {
            for require_id in [false, true] {
                let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
                request.require_codex_account_id = require_id;
                request.capture_account();
                let command = account_server(first, &quota(id.clone()), last);
                assert_eq!(read_quota(command, &request).await, Err(Failure::NeedsAuth));
                assert!(request.measured_account() == crate::MeasuredAccount::Unknown);
                assert!(request.take_measured_identity().is_none());
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn cancellation_before_owner_commit_leaves_the_measurement_unreported() {
        let account = json!({"account":{"email":"a@example.invalid","workspaceId":"one"}});
        for require_id in [false, true] {
            for id in ["one", "two"] {
                let quota = json!({"id":3,"result":{"accountId":id,
                    "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":8}}}});
                let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
                request.require_codex_account_id = require_id;
                request.capture_account();
                request
                    .cancelled
                    .store(true, std::sync::atomic::Ordering::Release);
                // Bypass the outer cancellation loop to exercise the check at
                // the point where a completed handshake would record its owner.
                let command = account_server(&account, &quota, &account);
                assert_eq!(read_quota(command, &request).await, Err(Failure::Cancelled));
                assert!(request.measured_account() == crate::MeasuredAccount::Unreported);
                assert!(request.take_measured_identity().is_none());
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_or_replaced_measurements_discard_unread_previews() {
        let account = json!({"account":{"email":"a@example.invalid","workspaceId":"one"}});
        let quota = json!({"id":3,"result":{
            "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":8}}}});
        for cancel in [false, true] {
            let mut request = Request::new("codex", Profile::Mac, Path::new("/"));
            request.capture_account();
            read_quota(account_server(&account, &quota, &account), &request)
                .await
                .unwrap();
            if cancel {
                request
                    .cancelled
                    .store(true, std::sync::atomic::Ordering::Release);
            } else {
                request.capture_account();
                assert!(request.measured_account() == crate::MeasuredAccount::Unreported);
            }
            assert!(request.take_measured_identity().is_none());
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn cancelling_a_stalled_identity_probe_drops_the_server_before_its_deadline() {
        let temp = tempfile::tempdir().unwrap();
        let ready = temp.path().join("ready");
        let mut mock = clean_command(Path::new("/bin/sh"));
        mock.args(["-c", r#"
            IFS= read -r hello || exit 1
            echo '{"id":1,"result":{}}'
            IFS= read -r initialized || exit 2
            IFS= read -r request || exit 3
            case "$request" in *'"method":"account/read"'*'"refreshToken":false'*) ;; *) exit 4 ;; esac
            : > "$1"
            exec /bin/sleep 15
            "#, "fixture"])
            .arg(&ready);
        let request = Request::new("codex", Profile::Mac, temp.path());
        let probe = exchange(mock, request.profile, Query::Identity { require_id: false });
        let cancel = async {
            while !ready.is_file() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            request
                .cancelled
                .store(true, std::sync::atomic::Ordering::Release);
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                crate::bounded(&request, Duration::from_secs(15), probe),
                cancel
            )
        })
        .await
        .unwrap();
        assert!(matches!(result, Err(Failure::Cancelled)));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn linked_account_uses_the_quota_owner_without_trusting_a_plan_or_name() {
        use crate::MeasuredAccount;
        let account = json!({"account":{"type":"chatgpt","email":"shared@example.invalid",
            "workspaceName":"shared", "planType":"pro"}});
        let other = json!({"account":{"email":"other@example.invalid","workspaceName":"shared"}});
        let old = json!({"account":{"email":"shared@example.invalid","workspaceId":"wrong"}});
        let quota = json!({"id":3,"result":{"accountId":"workspace-1","rateLimits":{}}});
        let absent = json!({"id":3,"result":{"rateLimits":{}}});
        let bad = json!({"id":3,"result":{"accountId":"  ","rateLimits":{}}});
        let expected = account_identity(&json!({"account":{"email":"shared@example.invalid",
            "accountId":"workspace-1"}}))
        .unwrap()
        .scope;
        let measured = |ok| {
            if ok {
                MeasuredAccount::Verified(expected.clone())
            } else {
                MeasuredAccount::Unknown
            }
        };
        for (first, reading, last, ok) in [
            (&account, &quota, &account, true),
            (&account, &absent, &account, false),
            (&account, &bad, &account, false),
            (&account, &quota, &other, false),
            (&old, &quota, &old, false),
        ] {
            let mut r = Request::new("codex", Profile::Mac, Path::new("/"));
            r.require_codex_account_id = true;
            r.capture_account();
            let cmd = account_server(first, reading, last);
            let result = tokio::time::timeout(Duration::from_secs(3), rpc(cmd, &r))
                .await
                .unwrap();
            assert_eq!(result.err(), (!ok).then_some(Failure::NeedsAuth));
            assert!(r.measured_account() == measured(ok));
            if first == &account {
                let cmd = account_server(first, reading, last);
                let query = Query::Identity { require_id: true };
                let resolved = tokio::time::timeout(
                    Duration::from_secs(3),
                    exchange(cmd, Profile::Mac, query),
                )
                .await
                .unwrap()
                .and_then(|(identity, preview)| {
                    assert!(preview.is_none());
                    account_identity(&identity)
                });
                assert_eq!(resolved.ok().map(|i| i.scope), ok.then(|| expected.clone()));
            }
        }
    }

    #[test]
    fn same_name_and_different_quota_ids_are_separate_accounts() {
        let raw = json!({"account":{"email":"same@example.invalid","workspaceName":"both"}});
        let read = |id| {
            let v = verified_owner(raw.clone(), &raw, &json!({"accountId":id})).unwrap();
            account_identity(&v).unwrap().scope
        };
        assert_ne!(read("a"), read("b"));
    }
}
