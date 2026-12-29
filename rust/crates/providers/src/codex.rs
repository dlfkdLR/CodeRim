//! The signed macOS app-server and the user's selected Windows CLI both
//! speak newline-delimited JSON-RPC. Only request read-only quota data.
//! A bounded, ordered handshake avoids copying auth files or tokens.
use crate::{Failure, Request, value::*};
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

pub(super) async fn fetch(request: &Request) -> Result<Provider, Failure> {
    let executable = resolve(request).await?;
    let mut command = clean_command(&executable);
    if let Some(home) = request.setting("codex_home") {
        if !Path::new(home).is_absolute() {
            return Err(Failure::Invalid);
        }
        command.env("CODEX_HOME", home);
    }
    command.arg("app-server");
    let response = tokio::time::timeout(Duration::from_secs(15), rpc(command, request))
        .await
        .map_err(|_| Failure::Unavailable)??;
    parse(request, &response, Timestamp::now())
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
        ["ChatGPT", "Codex"]
            .into_iter()
            .flat_map(|app| {
                let root = PathBuf::from(format!("/Applications/{app}.app/Contents/Resources"));
                [
                    root.join("codex-cli/CodexCLI.app/Contents/MacOS/codex"),
                    root.join("codex"),
                ]
            })
            .collect()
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

async fn rpc(command: Command, request: &Request) -> Result<Value, Failure> {
    // Default profiles can be switched outside CodeRim. Ask the same
    // authorized process which account owns the reading on both sides of
    // the request. A single handshake bounds all three calls together.
    if request.measured_account.is_some() {
        exchange(command, request.profile, READ_ACCOUNT, Some(request)).await
    } else {
        exchange(command, request.profile, INITIALIZED, None).await
    }
}

const READ_ACCOUNT: &[u8] = br#"{"method":"initialized","params":{}}
{"id":2,"method":"account/read","params":{"refreshToken":false}}
"#;
const READ_LIMITS: &[u8] = br#"{"id":3,"method":"account/rateLimits/read"}
"#;
const RECHECK_ACCOUNT: &[u8] = br#"{"id":4,"method":"account/read","params":{"refreshToken":false}}
"#;
pub(super) async fn identity(request: &Request) -> Result<super::Identity, Failure> {
    let executable = resolve(request).await?;
    let mut command = clean_command(&executable);
    if let Some(home) = request.setting("codex_home") {
        if !Path::new(home).is_absolute() {
            return Err(Failure::Invalid);
        }
        command.env("CODEX_HOME", home);
    }
    command.arg("app-server");
    let result = exchange(command, request.profile, READ_ACCOUNT, None).await?;
    account_identity(&result)
}

fn account_identity(result: &Value) -> Result<super::Identity, Failure> {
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
    let scope = account["accountId"]
        .as_str()
        .filter(clean)
        .or_else(|| account["workspaceId"].as_str().filter(clean))
        .unwrap_or(workspace);
    Ok(super::Identity {
        label: name.into(),
        workspace: workspace.into(),
        scope: format!("{:x}", Sha256::digest(format!("{name}\0{scope}"))),
    })
}

async fn exchange(
    mut command: Command,
    profile: Profile,
    payload: &[u8],
    measurement: Option<&Request>,
) -> Result<Value, Failure> {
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
    let mut first_scope = None;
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
        let next = match (id, measurement) {
            (1, _) => {
                result?;
                payload
            }
            (2, Some(_)) => {
                first_scope = result
                    .ok()
                    .and_then(|v| account_identity(&v).ok())
                    .map(|v| v.scope);
                READ_LIMITS
            }
            (3, Some(_)) => {
                // A temporary quota error may retain an old reading. Check
                // the owner even on the failure path before allowing that.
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
                let Some(request) = binding else {
                    return result;
                };
                let last_scope = result
                    .ok()
                    .and_then(|v| account_identity(&v).ok())
                    .map(|v| v.scope);
                if first_scope != last_scope {
                    request.record_account(None)?;
                    return Err(Failure::NeedsAuth);
                }
                // Some account types provide only quota. Keep that reading
                // available but never use it to infer a recovery or a match.
                request.record_account(first_scope)?;
                return limits.ok_or(Failure::Invalid)?;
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
        let result = tokio::time::timeout(Duration::from_secs(2), rpc(mock, &request))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["rateLimits"]["primary"]["usedPercent"], 44);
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
}
