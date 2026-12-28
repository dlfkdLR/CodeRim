//! v1 mobile snapshots are reconstructed from a field allowlist. Desktop
//! account labels, paths, prompts and provider credentials have no wire field.
use crate::{Error, INVALID, Result, array, number, require, safe_integer, string, timestamp};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::LazyLock};

pub const ONLINE_WINDOW: f64 = 660.0;
pub const READING_AGE: f64 = 300.0;
pub const BODY_LIMIT: usize = 262144;

pub fn text(value: &Value, max: usize) -> String {
    static CONTROLS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
    let filtered = CONTROLS.replace_all(string(value), "");
    // v1 uses UTF-16 code units, replacing a trailing unpaired surrogate.
    let units = filtered.trim().encode_utf16().take(max).collect::<Vec<_>>();
    String::from_utf16_lossy(&units)
}

fn id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| {
            (1..=48).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
        .ok_or(INVALID)
}

fn state(value: &Value) -> bool {
    matches!(
        string(value),
        "ready"
            | "partial"
            | "stale"
            | "loading"
            | "disabled"
            | "unavailable"
            | "needsAuth"
            | "accessDenied"
            | "unsupported"
    )
}

fn bounded(value: &Value, max: f64) -> Value {
    if value.as_f64().is_some_and(|v| (0.0..=max).contains(&v)) {
        value.clone()
    } else {
        Value::Null
    }
}

fn time(value: &Value) -> Value {
    bounded(value, 4102444800.0)
}

pub fn label(body: &Value) -> Result<Value> {
    let platform = body.get("platform").map_or("macOS", string);
    if !matches!(platform, "windows" | "macOS") {
        return Err(INVALID);
    }
    let mut name = text(&body["name"], 24);
    if name.is_empty() {
        name = if platform == "windows" {
            "Windows PC"
        } else {
            "Mac"
        }
        .into();
    }
    Ok(json!({"platform":platform,"name":name}))
}

pub fn preferences(body: &Value) -> Result<Value> {
    let ids = body["providerIDs"]
        .as_array()
        .filter(|list| list.len() <= 100)
        .ok_or(INVALID)?;
    let mut seen = BTreeSet::new();
    for item in ids {
        if !seen.insert(id(item)?) {
            return Err(INVALID);
        }
    }
    Ok(json!({"providerIDs":ids}))
}

pub fn sanitize(body: &Value, now: f64) -> Result<Value> {
    if body["schemaVersion"] != 1 {
        return Err(INVALID);
    }
    let list = body["providers"]
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or(INVALID)?;
    let generated = time(&body["generatedAt"]);
    require(
        !generated.is_null() && (number(&generated) - now).abs() <= 120.0,
        "invalid_timestamp",
    )?;
    let mut seen = BTreeSet::new();
    let mut providers = Vec::with_capacity(list.len());
    for p in list {
        let id = id(&p["id"])?;
        if !seen.insert(id) || !state(&p["state"]) {
            return Err(INVALID);
        }
        let windows = p["windows"]
            .as_array()
            .filter(|v| v.len() <= 2)
            .ok_or(INVALID)?;
        let windows=windows.iter().map(|w|json!({
            "name":text(&w["name"],32),"remainingPercent":bounded(&w["remainingPercent"],100.0),
            "resetsAt":time(&w["resetsAt"]),
        })).collect::<Vec<_>>();
        let tokens = &p["todayTokens"];
        let local = if state(&p["localState"]) {
            string(&p["localState"])
        } else {
            "unavailable"
        };
        providers.push(json!({
            "id":id,"name":text(&p["name"],32),"state":p["state"],"windows":windows,
            "todayTokens":if safe_integer(tokens)&&number(tokens)>=0. {tokens}else{&Value::Null},
            "localState":local, "updatedAt":time(&p["updatedAt"]),
        }));
    }
    let list = body["sessions"]
        .as_array()
        .filter(|v| v.len() <= 64)
        .ok_or(INVALID)?;
    let mut sessions = Vec::with_capacity(list.len());
    for s in list {
        let provider = string(&s["providerID"]);
        let phase = string(&s["phase"]);
        if !seen.contains(provider)
            || !matches!(phase, "working" | "waiting" | "idle" | "unavailable")
        {
            return Err(INVALID);
        }
        sessions.push(json!({"providerID":provider,"phase":phase,"title":text(&s["title"],60),"since":time(&s["since"])}));
    }
    Ok(json!({"schemaVersion":1,"generatedAt":generated,"providers":providers,"sessions":sessions}))
}

pub fn online_window(device: &Value) -> f64 {
    device["onlineWindow"].as_f64().unwrap_or(ONLINE_WINDOW)
}

pub fn connected(device: &Value, now: f64) -> bool {
    let seen = number(&device["receivedAt"]);
    seen > 0.0 && now < seen + online_window(device)
}

pub fn content(snapshot: &Value, prefs: &Value, received: f64, now: f64, window: f64) -> Value {
    let stale = if received == 0.0 {
        now
    } else {
        received + window
    };
    let connected = !snapshot.is_null() && now < stale;
    let ids = array(&prefs["providerIDs"]);
    let providers = ids
        .iter()
        .filter_map(|id| {
            array(&snapshot["providers"])
                .iter()
                .find(|p| &p["id"] == id)
        })
        .map(|p| {
            let mut item = p.clone();
            let updated = number(&p["updatedAt"]);
            let reset = array(&p["windows"]).iter().any(|w| {
                let at = number(&w["resetsAt"]);
                at > 0.0 && at <= now
            });
            if matches!(string(&p["state"]), "ready" | "partial")
                && (updated == 0.0 || now - updated > READING_AGE || reset)
            {
                item["state"] = json!("stale");
            }
            item
        })
        .collect::<Vec<_>>();
    let rank = |s: &Value| match string(&s["phase"]) {
        "waiting" => 0,
        "working" => 1,
        "idle" => 2,
        _ => 3,
    };
    let mut sessions = array(&snapshot["sessions"])
        .iter()
        .filter(|s| ids.contains(&s["providerID"]))
        .collect::<Vec<_>>();
    sessions.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| number(&b["since"]).total_cmp(&number(&a["since"])))
    });
    let count = |phase: &str| sessions.iter().filter(|s| s["phase"] == phase).count();
    json!({
        "connection":if connected{"connected"}else{"offline"},
        "updatedAt":timestamp(snapshot["generatedAt"].as_f64().unwrap_or(now)),
        "staleAt":timestamp(stale),
        "providers":providers, "sessions":&sessions[..sessions.len().min(2)],
        "additionalSessionCount":sessions.len().saturating_sub(2),
        "workingCount":count("working"), "waitingCount":count("waiting"),
        "unavailableCount":count("unavailable"),
    })
}

pub fn payload(state: &Value, now: f64, event: &str, options: &Value) -> Result<Value> {
    if !matches!(event, "start" | "update" | "end") {
        return Err(INVALID);
    }
    let mut aps = json!({
        "timestamp":timestamp(now.floor()),"event":event,"content-state":state,
        "stale-date":timestamp(number(&state["staleAt"]).floor()),
    });
    if event == "end" {
        aps["dismissal-date"] = timestamp(now.floor());
    }
    if let Some(attributes) = options.get("attributes").filter(|a| a.is_object()) {
        aps["attributes-type"] = json!("CodeRimActivityAttributes");
        aps["attributes"] = attributes.clone();
    }
    if let Some(alert) = options.get("alert").filter(|a| a.is_object()) {
        aps["alert"] = json!({"title":text(&alert["title"],60),"body":text(&alert["body"],160)});
    }
    let body = json!({"aps":aps});
    require(
        serde_json::to_vec(&body)?.len() <= 3800,
        "activity_too_large",
    )?;
    Ok(body)
}

pub fn wire(method: &str, path: &str, query: bool, length: u64) -> Result<()> {
    if path.encode_utf16().count() > 256 || query || method.is_empty() {
        return Err(Error::new(400, "invalid_path"));
    }
    if length > BODY_LIMIT as u64 {
        return Err(Error::new(413, "payload_too_large"));
    }
    Ok(())
}

pub fn decode(data: &str, mime: &str) -> Result<Value> {
    if data.is_empty() {
        return Ok(json!({}));
    }
    if data.len() > BODY_LIMIT {
        return Err(Error::new(413, "payload_too_large"));
    }
    if !mime.starts_with("application/json") {
        return Err(Error::new(415, "json_required"));
    }
    parse_json(data.as_bytes())
        .ok()
        .filter(Value::is_object)
        .ok_or(Error::new(400, "invalid_json"))
}

pub fn working(state: &Value) -> bool {
    state["connection"] == "connected"
        && number(&state["workingCount"]) + number(&state["waitingCount"]) > 0.0
}

pub fn fresh_until(state: &Value, now: f64) -> f64 {
    let mut due = f64::INFINITY;
    for p in array(&state["providers"])
        .iter()
        .filter(|p| matches!(string(&p["state"]), "ready" | "partial"))
    {
        let at = number(&p["updatedAt"]);
        if at > 0.0 && at + READING_AGE + 1.0 > now {
            due = due.min(at + READING_AGE + 1.0);
        }
        for window in array(&p["windows"]) {
            let at = number(&window["resetsAt"]);
            if at > now {
                due = due.min(at);
            }
        }
    }
    due
}

/// JSON.parse accepts isolated UTF-16 surrogates. v1 then normalizes them
/// with toWellFormed when constructing labels. Rust strings require Unicode
/// scalar values even while parsing. Repair only isolated \uDxxx escapes.
/// Escaped backslashes and valid high/low pairs pass through verbatim.
pub fn parse_json(bytes: &[u8]) -> serde_json::Result<Value> {
    fn escaped_unit(bytes: &[u8]) -> Option<u16> {
        let hex = bytes.strip_prefix(br"\u")?.get(..4)?;
        if !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    }
    let error = match serde_json::from_slice(bytes) {
        Ok(v) => return Ok(v),
        Err(error) => error,
    };
    let mut copy = bytes.to_vec();
    let mut index = 0;
    let mut repaired = false;
    while index < copy.len() {
        if copy[index] != b'\\' {
            index += 1;
            continue;
        }
        let Some(unit) = escaped_unit(&copy[index..]) else {
            index += 2;
            continue;
        };
        if (0xd800..=0xdbff).contains(&unit)
            && escaped_unit(&copy[index + 6..]).is_some_and(|n| (0xdc00..=0xdfff).contains(&n))
        {
            index += 12;
            continue;
        }
        if (0xd800..=0xdfff).contains(&unit) {
            copy[index..index + 6].copy_from_slice(br"\uFFFD");
            repaired = true;
        }
        index += 6;
    }
    if repaired {
        serde_json::from_slice(&copy)
    } else {
        Err(error)
    }
}
