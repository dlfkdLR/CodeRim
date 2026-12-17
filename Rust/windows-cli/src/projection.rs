use crate::{
    date,
    options::{Options, PROVIDERS},
    wire::J,
};
use std::collections::HashSet;

const MINUTE: i64 = 600_000_000;
fn opt_text(v: &J) -> Option<()> {
    (matches!(v, J::Null) || v.s().is_some()).then_some(())
}
fn nonblank<'a>(v: &'a J<'_>) -> Option<&'a str> {
    let s = v.s()?;
    (!s.trim().is_empty()).then_some(s)
}
fn opt_int(v: &J) -> Option<Option<i64>> {
    if matches!(v, J::Null) {
        Some(None)
    } else {
        Some(Some(v.int()?))
    }
}
fn tokens<'input>(t: &J<'input>, render: bool) -> Option<J<'input>> {
    let keys = [
        "inputTokens",
        "cachedInputTokens",
        "outputTokens",
        "cacheWriteInputTokens",
    ];
    t.fields(
        &keys,
        &["isZero", "totalTokens", "isValid", "uncachedInputTokens"],
    )?;
    let i = t.get(keys[0]).unwrap_or(&J::Int(0)).int()?;
    let c = t.get(keys[1]).unwrap_or(&J::Int(0)).int()?;
    let o = t.get(keys[2]).unwrap_or(&J::Int(0)).int()?;
    let w = opt_int(t.nullable(keys[3]))?;
    if i < 0 || c < 0 || o < 0 || c > i || w.is_some_and(|x| x < 0 || x > i - c) {
        return None;
    }
    if !render {
        return Some(J::Null);
    }
    Some(J::object([
        ("inputTokens", J::Int(i)),
        ("cachedInputTokens", J::Int(c)),
        ("outputTokens", J::Int(o)),
        ("cacheWriteInputTokens", w.map_or(J::Null, J::Int)),
        (
            "isZero",
            J::Bool(i == 0 && c == 0 && o == 0 && w.unwrap_or(0) == 0),
        ),
        ("totalTokens", J::Int(i.saturating_add(o))),
        ("isValid", J::Bool(true)),
        ("uncachedInputTokens", J::Int(i - c - w.unwrap_or(0))),
    ]))
}
fn local<'input>(v: &J<'input>, period: Option<&str>, now: i64) -> Option<J<'input>> {
    if matches!(v, J::Null) {
        return Some(J::Null);
    }
    let keys = [
        "scope",
        "state",
        "updatedAt",
        "periodsAsOf",
        "timeZoneIdentifier",
        "totals",
    ];
    v.fields(&keys, &["stale", "historyComplete"])?;
    let incomplete_history = match v.nullable("historyComplete") {
        J::Null => false,
        flag => !flag.boolean()?,
    };
    if v.get("scope")?.s()? != "this-pc" {
        return None;
    }
    let mut state = v.get("state")?.s()?;
    let updated = date::canonical(v.nullable("updatedAt"))?;
    let asof = date::parse(v.get("periodsAsOf")?.s()?)?;
    let clock = asof.utc;
    let zone = v.get("timeZoneIdentifier")?.s()?;
    let raw = v.get("totals")?.obj()?;
    if raw.len() > 4 {
        return None;
    }
    let mut selected = Vec::new();
    for (key, value) in raw {
        if !matches!(key.as_ref(), "today" | "week" | "month" | "all-time") {
            return None;
        }
        let requested = period == Some(key.as_ref());
        let usage = tokens(value, requested)?;
        if requested {
            selected.push((key.clone(), usage));
        }
    }
    let mut stale = match v.get("stale") {
        Some(x) => x.boolean()?,
        None => false,
    };
    if matches!(state, "ready" | "partial" | "stale") {
        stale = stale
            || now - clock > 5 * MINUTE
            || clock - now > MINUTE
            || crate::system::stale_local_day(clock, now, zone)?;
        if period == Some("all-time") && !selected.is_empty() && incomplete_history {
            stale |= state == "stale";
            state = "partial";
        }
        if stale && state != "partial" {
            state = "stale";
        }
    }
    if period.is_none() {
        return Some(J::Null);
    }
    let mut out = J::object([
        ("scope", J::text("this-pc")),
        ("state", J::text(state)),
        ("updatedAt", updated),
        ("periodsAsOf", asof.json()),
        ("timeZoneIdentifier", J::text(zone)),
        ("totals", J::Obj(selected)),
    ]);
    if stale {
        out.put("stale", J::Bool(true))?;
    }
    Some(out)
}
fn window<'input>(v: &J<'input>, show: bool) -> Option<J<'input>> {
    let keys = [
        "id",
        "name",
        "usedPercent",
        "resetsAt",
        "durationMinutes",
        "usedCount",
        "remainingCount",
        "unit",
        "displayValue",
    ];
    v.fields(&keys, &["group", "accountLimitName", "remainingPercent"])?;
    let id = nonblank(v.get("id")?)?;
    let name = nonblank(v.get("name")?)?;
    let raw = v.nullable("usedPercent");
    let percent = if matches!(raw, J::Null) {
        None
    } else {
        let x = raw.float()?;
        if !x.is_finite() || x < 0.0 {
            return None;
        }
        Some(x)
    };
    let reset = date::canonical(v.nullable("resetsAt"))?;
    let duration = i32::try_from(v.get("durationMinutes").unwrap_or(&J::Int(0)).int()?).ok()?;
    if duration < 0 {
        return None;
    }
    for k in ["usedCount", "remainingCount"] {
        if opt_int(v.nullable(k))?.is_some_and(|n| n < 0) {
            return None;
        }
    }
    for k in ["unit", "displayValue"] {
        opt_text(v.nullable(k))?;
    }
    opt_text(v.nullable("group"))?;
    let account = v.nullable("accountLimitName");
    opt_text(account)?;
    if account
        .s()
        .is_some_and(|s| s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control))
    {
        return None;
    }
    if !show {
        return Some(J::Null);
    }
    let mut out = J::object([
        ("id", J::text(id)),
        ("name", J::text(name)),
        ("usedPercent", percent.map_or(J::Null, J::Float)),
        ("resetsAt", reset),
        ("durationMinutes", J::Int(i64::from(duration))),
        ("usedCount", v.nullable("usedCount").clone()),
        ("remainingCount", v.nullable("remainingCount").clone()),
        ("unit", v.nullable("unit").clone()),
        ("displayValue", v.nullable("displayValue").clone()),
    ]);
    for k in ["group", "accountLimitName"] {
        if let Some(s) = v.get(k).and_then(J::s) {
            out.put(k, J::text(s))?;
        }
    }
    out.put(
        "remainingPercent",
        percent.map_or(J::Null, |p| J::Float((100.0 - p).clamp(0.0, 100.0))),
    )?;
    Some(out)
}
// The public CLI omits account metadata from every rendering, but its typed
// reader still validates both the displayed and cached readings first.
fn account_metadata(account: &J) -> Option<()> {
    if matches!(account, J::Null) {
        return Some(());
    }
    account.fields(&["source"], &["label", "region"])?;
    for key in ["source", "label"] {
        match account.get(key) {
            None | Some(J::Null) if key == "label" => continue,
            Some(J::Str(value))
                if !value.is_empty()
                    && value.len() <= 256
                    && value.trim() == value
                    && !value.chars().any(char::is_control) => {}
            _ => return None,
        }
    }
    match account.get("region") {
        None | Some(J::Null) => Some(()),
        Some(J::Str(region)) if matches!(region.as_ref(), "global" | "bigmodel-cn") => Some(()),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadingView {
    Hidden,
    Text,
    Json,
}
fn reading<'input>(v: &J<'input>, id: &str, now: i64, view: ReadingView) -> Option<J<'input>> {
    let keys = [
        "id",
        "state",
        "windows",
        "updatedAt",
        "message",
        "plan",
        "costUsage",
    ];
    v.fields(&keys, &["account", "headline"])?;
    if v.get("id")?.s()? != id {
        return None;
    }
    if let Some(account) = v.get("account") {
        account_metadata(account)?;
    }
    let mut state = match v.get("state") {
        Some(value) => value.s()?,
        None => "ready",
    };
    if !matches!(
        state,
        "ready"
            | "loading"
            | "partial"
            | "stale"
            | "needsAuth"
            | "unsupported"
            | "unavailable"
            | "error"
            | "disabled"
    ) {
        return None;
    }
    let ts = date::canonical(v.nullable("updatedAt"))?;
    for k in ["message", "plan"] {
        opt_text(v.nullable(k))?;
    }
    let items = v.get("windows")?.array()?;
    if items.len() > 512 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut windows = Vec::with_capacity(if view == ReadingView::Hidden {
        0
    } else {
        items.len()
    });
    let mut expired = false;
    let mut winner: Option<(usize, f64)> = None;
    for (index, w) in items.iter().enumerate() {
        let item = window(w, view != ReadingView::Hidden)?;
        if !seen.insert(w.get("id")?.s()?) {
            return None;
        }
        if view == ReadingView::Hidden {
            continue;
        }
        if let Some(t) = item.get("resetsAt")?.s() {
            expired |= date::parse(t)?.utc <= now;
        }
        if let Some(p) = item.get("usedPercent")?.float()
            && winner.is_none_or(|(_, old)| p > old)
        {
            winner = Some((index, p));
        }
        windows.push(item);
    }
    let cost = crate::cost::history(v.nullable("costUsage"), view == ReadingView::Json)?;
    if view == ReadingView::Hidden {
        return Some(J::Null);
    }
    if matches!(state, "ready" | "partial") {
        let stale = if let Some(t) = ts.s() {
            let age = now - date::parse(t)?.utc;
            match id {
                "codex" => !(-MINUTE..5 * MINUTE).contains(&age),
                "claude" => !(-5 * MINUTE..=15 * MINUTE).contains(&age) || expired,
                _ => !(-MINUTE..=5 * MINUTE).contains(&age) || expired,
            }
        } else {
            true
        };
        if stale {
            state = "stale";
        }
    }
    let head = windows
        .get(if matches!(id, "codex" | "claude") {
            winner.map_or(0, |(i, _)| i)
        } else {
            0
        })
        .cloned()
        .unwrap_or(J::Null);
    Some(J::object([
        ("id", J::text(id)),
        ("state", J::text(state)),
        ("windows", J::Array(windows)),
        ("updatedAt", ts),
        ("message", v.nullable("message").clone()),
        ("plan", v.nullable("plan").clone()),
        ("costUsage", cost),
        ("headline", head),
    ]))
}
pub fn render(options: &Options, bytes: &[u8]) -> Option<Result<String, String>> {
    // Keep the original bytes alive for an exact in-memory handoff when an uncommon
    // type, legacy encoding error or extended date requires the Windows typed reader.
    let json = crate::encoding::json_utf8(bytes)?;
    if json.first() != Some(&b'{') {
        return None;
    }
    let snapshot = crate::snapshot::header(&json)?;
    let generated = date::parse(&snapshot.generated)?;
    if generated.utc == 0 {
        return None;
    }
    let now = date::now();
    let mut found = HashSet::new();
    let mut output = Vec::new();
    // Canonical streamed snapshots already accept the full file budget.
    // Extended documents over 2 MiB still need a persisted history array.
    let mut needs_history = bytes.len() > 2 * 1024 * 1024 && snapshot.extended;
    if needs_history && !snapshot.may_have_entries() {
        return None;
    }
    snapshot.for_each_provider(|p| {
        if needs_history
            && ["limits", "cachedLimits"].iter().any(|name| {
                p.get(name)
                    .and_then(|reading| reading.get("costUsage"))
                    .and_then(|cost| cost.get("entries"))
                    .and_then(J::array)
                    .is_some()
            })
        {
            needs_history = false;
        }
        provider(p, options, now, &mut found, &mut output)
    })?;
    if needs_history {
        return None;
    }
    finish(options, generated, output)
}

fn provider<'input>(
    p: &J<'input>,
    options: &Options,
    now: i64,
    found: &mut HashSet<&'static str>,
    output: &mut Vec<J<'input>>,
) -> Option<()> {
    p.fields(
        &["id", "name", "enabled", "localUsage", "limits"],
        &["accountScope", "cachedLimits"],
    )?;
    let requested_id = p.get("id")?.s()?;
    let id = PROVIDERS
        .iter()
        .copied()
        .find(|known| *known == requested_id)?;
    if !found.insert(id) {
        return None;
    }
    let name = nonblank(p.get("name")?)?;
    let enabled = p.get("enabled").unwrap_or(&J::Bool(false)).boolean()?;
    if let Some(scope) = p.get("accountScope") {
        opt_text(scope)?;
        if scope.s().is_some_and(|s| s.encode_utf16().count() > 128) {
            return None;
        }
    }
    let selected = enabled
        && options
            .provider
            .as_ref()
            .is_none_or(|requested| requested == id);
    let period = (selected && options.command != "limits").then_some(options.period.as_str());
    let local = local(p.nullable("localUsage"), period, now)?;
    let view = if !selected || options.command == "tokens" {
        ReadingView::Hidden
    } else if options.json {
        ReadingView::Json
    } else {
        ReadingView::Text
    };
    let limits = reading(p.get("limits")?, id, now, view)?;
    if let Some(cache) = p.get("cachedLimits")
        && !matches!(cache, J::Null)
    {
        reading(cache, id, now, ReadingView::Hidden)?;
    }
    if selected {
        output.push(J::object([
            ("id", J::text(id)),
            ("name", J::text(name)),
            ("enabled", J::Bool(true)),
            ("localUsage", local),
            (
                "limits",
                if options.command == "tokens" {
                    J::Null
                } else {
                    limits
                },
            ),
        ]));
    }

    Some(())
}

fn finish(
    options: &Options,
    generated: date::Stamp<'_>,
    output: Vec<J>,
) -> Option<Result<String, String>> {
    if options.provider.is_some() && output.is_empty() {
        return Some(Err("Unable to read valid CodeRim data.".into()));
    }
    if !options.json {
        return crate::display::text(options, generated.utc, &output).map(Ok);
    }
    let result = J::object([
        ("schemaVersion", J::Int(1)),
        ("generatedAt", generated.json()),
        ("command", J::text(&options.command)),
        ("period", J::text(&options.period)),
        ("providers", J::Array(output)),
    ]);
    result.pretty().map(Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifetime_repairs_preserve_staleness_and_stay_out_of_calendar_output() {
        // Use an expired observation to avoid depending on the machine's time zone.
        let stamp = "2026-07-01T00:00:00+00:00";
        let now = date::parse(stamp).unwrap().utc + 6 * MINUTE;
        let mut reading = J::object([
            ("scope", J::text("this-pc")),
            ("state", J::text("ready")),
            ("periodsAsOf", J::text(stamp)),
            ("timeZoneIdentifier", J::text("UTC")),
            (
                "totals",
                J::object([
                    ("week", J::object([("inputTokens", J::Int(100))])),
                    ("all-time", J::object([("inputTokens", J::Int(150))])),
                ]),
            ),
        ]);
        let check = |input: &J, period, expected| {
            let output = local(input, Some(period), now).unwrap();
            assert_eq!(output.get("state").and_then(J::s), Some(expected));
            assert_eq!(output.get("stale").and_then(J::boolean), Some(true));
            assert!(output.get("historyComplete").is_none());
        };
        check(&reading, "all-time", "stale");
        reading.put("historyComplete", J::Bool(false)).unwrap();
        check(&reading, "week", "stale");
        check(&reading, "all-time", "partial");
        reading.put("historyComplete", J::Bool(true)).unwrap();
        check(&reading, "all-time", "stale");
    }
}
