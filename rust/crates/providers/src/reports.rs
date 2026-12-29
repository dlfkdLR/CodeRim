//! Explicitly selected usage reports. Only the documented plan cache entry
//! is queried in the Windsurf database. Login records are never needed.
use crate::{Failure, http::Client, value::*};
use coderim_contracts::{Provider, State, Window, read_bounded};
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{fs, path::Path, time::Duration};

mod console;
mod tools;

fn local(id: &str) -> bool {
    matches!(id, "windsurf" | "mimo" | "deepseek" | "groq") || tools::supported(id)
}

pub(super) fn enabled(c: &Client<'_>) -> bool {
    local(c.id()) && c.setting("quota_file").is_some()
        || c.id() == "deepseek" && c.setting("cost_file").is_some()
}

fn plan_db(id: &str, path: &Path) -> bool {
    id == "windsurf" && path.ends_with("Windsurf/User/globalStorage/state.vscdb")
}

pub(super) fn accepts(id: &str, field: &str, value: &str) -> Option<bool> {
    if !(field == "quota_file" && local(id) || field == "cost_file" && id == "deepseek") {
        return None;
    }
    let path = Path::new(value);
    Some(
        path.is_absolute()
            && (path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("json"))
                || plan_db(id, path)),
    )
}

fn stamp(path: &Path) -> Result<Timestamp, Failure> {
    let meta = fs::symlink_metadata(path).map_err(|_| Failure::Unavailable)?;
    if !meta.is_file() {
        return Err(Failure::Invalid);
    }
    meta.modified()
        .map_err(|_| Failure::Unavailable)?
        .try_into()
        .map_err(|_| Failure::Invalid)
}

fn cached_plan(path: &Path) -> Result<Value, Failure> {
    // macOS exposes its temporary directory through /var -> /private/var.
    // Resolve parent directories only and leave NOFOLLOW on the selected file.
    let path = fs::canonicalize(path.parent().ok_or(Failure::Invalid)?)
        .map_err(|_| Failure::Unavailable)?
        .join("state.vscdb");
    if !plan_db("windsurf", &path) {
        return Err(Failure::Invalid);
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| Failure::Unavailable)?;
    db.busy_timeout(Duration::from_millis(250))
        .map_err(|_| Failure::Unavailable)?;
    db.execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")
        .map_err(|_| Failure::Invalid)?;
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT CAST(value AS BLOB) FROM ItemTable
         WHERE key = 'windsurf.settings.cachedPlanInfo'
           AND length(CAST(value AS BLOB)) BETWEEN 1 AND 1048576 LIMIT 1",
            [],
            |r| r.get(0),
        )
        .map_err(|_| Failure::Unavailable)?;
    if bytes.starts_with(&[255, 254])
        || bytes.starts_with(&[254, 255])
        || bytes.starts_with(&[0, b'{'])
        || bytes.starts_with(&[b'{', 0])
    {
        let be = bytes[0] == 254 || bytes[0] == 0;
        let data = if bytes[0] >= 254 { &bytes[2..] } else { &bytes };
        if data.len() % 2 != 0 {
            return Err(Failure::Invalid);
        }
        let chars = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|x| {
                if be {
                    u16::from_be_bytes([x[0], x[1]])
                } else {
                    u16::from_le_bytes([x[0], x[1]])
                }
            })
            .collect::<Vec<_>>();
        return crate::wire::parse(
            String::from_utf16(&chars)
                .map_err(|_| Failure::Invalid)?
                .as_bytes(),
        );
    }
    crate::wire::parse(&bytes)
}

fn report(c: &Client<'_>, field: &str) -> Result<Option<(Value, Timestamp)>, Failure> {
    let Some(raw) = c.setting(field) else {
        return Ok(None);
    };
    if !crate::connection::accepts(c.id(), field, raw) {
        return Err(Failure::Invalid);
    }
    let path = Path::new(raw);
    let at = stamp(path)?;
    if at.as_second() > c.now.as_second() + 60 {
        return Err(Failure::Invalid);
    }
    let value = if plan_db(c.id(), path) {
        cached_plan(path)?
    } else {
        crate::wire::parse(&read_bounded(path, 8 * 1024 * 1024).map_err(|_| Failure::Invalid)?)?
    };
    if stamp(path)? != at {
        return Err(Failure::Unavailable);
    }
    c.request.check()?;
    Ok(Some((value, at)))
}

fn windsurf(data: &Value) -> Result<Rows, Failure> {
    let mut rows = Rows {
        plan: text(&data["planName"]).map(str::to_owned),
        ..Default::default()
    };
    let quota = &data["quotaUsage"];
    for (interval, label, mins) in [("daily", "Daily", 1440), ("weekly", "Weekly", 10080)] {
        let v = &quota[format!("{interval}RemainingPercent")];
        if let Some(n) = positive(v).filter(|n| *n <= 100.) {
            rows.percent(
                interval,
                label,
                Some(100. - n),
                wire_date(&quota[format!("{interval}ResetAtUnix")]),
                mins,
            );
        } else if !v.is_null() {
            rows.partial = true;
        }
    }
    if rows.windows.is_empty() {
        let usage = &data["usage"];
        for (key, label, unit) in [
            ("Messages", "Messages", "messages"),
            ("FlowActions", "Flow actions", "actions"),
            ("FlexCredits", "Flex credits", "credits"),
        ] {
            let cap = count(&usage[format!("{}{}", key[..1].to_lowercase(), &key[1..])]);
            let left = count(&usage[format!("remaining{key}")]);
            let used = count(&usage[format!("used{key}")]).or_else(|| {
                cap.zip(left)
                    .and_then(|(n, l)| n.checked_sub(l).filter(|n| *n >= 0))
            });
            rows.add(Window {
                id: unit.into(),
                name: label.into(),
                unit: Some(unit.into()),
                resets_at: wire_date(&data["endTimestamp"]),
                duration_minutes: duration(
                    wire_date(&data["startTimestamp"]),
                    wire_date(&data["endTimestamp"]),
                ),
                used_count: used,
                remaining_count: left,
                used_percent: ratio(used.map(|n| n as f64), cap.map(|n| n as f64)),
                ..Default::default()
            });
        }
    }
    Ok(rows)
}

fn mimo(data: &Value, at: &mut Timestamp) -> Result<Rows, Failure> {
    if let Some(v) = data.get("updated_at") {
        *at = wire_date(v).ok_or(Failure::Invalid)?.min(*at);
    }
    let mut rows = Rows::default();
    for (id, label) in [
        ("today", "Today"),
        ("week", "Week"),
        ("all_time", "All time"),
    ] {
        let obj = &data["windows"][id];
        if obj.is_null() {
            rows.partial = true;
            continue;
        }
        let mut total = None;
        for key in ["input", "output", "cache_read", "cache_create"] {
            if let Some(v) = obj.get(key) {
                if let Some(n) = count(v) {
                    total = Some(n.checked_add(total.unwrap_or(0)).ok_or(Failure::Invalid)?);
                } else {
                    rows.partial = true;
                }
            }
        }
        rows.counter(id, label, total, "tokens");
    }
    rows.counter(
        "sessions",
        "Sessions",
        count(&data["sessions_scanned"]),
        "sessions",
    );
    Ok(rows)
}

fn measurement(c: &Client<'_>) -> Result<(Rows, Timestamp), Failure> {
    let usage = report(c, "quota_file");
    let costs = if c.id() == "deepseek" {
        report(c, "cost_file")
    } else {
        Ok(None)
    };
    c.request.check()?;
    let (usage, costs, partial) = match (usage, costs) {
        (Ok(u), Ok(v)) => (u, v, false),
        (Ok(Some(u)), Err(_)) => (Some(u), None, true),
        (Err(_), Ok(Some(v))) => (None, Some(v), true),
        (Err(e), _) | (_, Err(e)) => return Err(e),
    };
    let mut at = usage
        .iter()
        .chain(costs.iter())
        .map(|(_, t)| *t)
        .max()
        .ok_or(Failure::Unavailable)?;
    let data = usage.as_ref().map(|(v, _)| v);
    let mut rows = if c.id() == "deepseek" {
        console::deepseek(data, costs.as_ref().map(|(v, _)| v), &mut at)?
    } else {
        let data = data.ok_or(Failure::Unavailable)?;
        match c.id() {
            "windsurf" => windsurf(data)?,
            "mimo" => mimo(data, &mut at)?,
            "groq" => console::groq(data, &mut at)?,
            id => tools::read(id, data, at, c.request.profile)?,
        }
    };
    if rows.windows.is_empty() {
        return Err(Failure::Unavailable);
    }
    rows.partial |= partial;
    if let (Some((_, usage_at)), Some((_, cost_at))) = (&usage, &costs)
        && (usage_at.as_second() - cost_at.as_second()).abs() > 300
    {
        // Asynchronous downloads must not hide a newer day's activity.
        rows.partial = true;
        rows.description("report-usage-date", "Usage file", &usage_at.to_string());
        rows.description("report-cost-date", "Cost file", &cost_at.to_string());
    }
    Ok((rows, at))
}

pub(super) async fn read(c: &Client<'_>) -> Result<Provider, Failure> {
    let result = measurement(c);
    c.request.check()?;
    let live = if matches!(c.id(), "deepseek" | "groq") && c.setting("api_key").is_some() {
        Some(crate::subscriptions::read(c).await?)
    } else {
        None
    };
    let (mut rows, at) = match result {
        Ok(r) => r,
        Err(Failure::Cancelled) => return Err(Failure::Cancelled),
        Err(e) => {
            let mut primary = live.ok_or(e)?;
            primary.partial = true;
            return primary.finish(c.request, c.now);
        }
    };
    let stale = c.now.as_second() - at.as_second() > 300
        || rows
            .windows
            .iter()
            .any(|w| w.resets_at.is_some_and(|r| r <= c.now));
    rows.description(
        "report-source",
        if stale { "Older report" } else { "Report" },
        &at.to_string(),
    );
    if let Some(mut primary) = live {
        primary.partial |= rows.partial || stale;
        primary.cost_usage = rows.cost_usage;
        for mut w in rows.windows {
            w.group.get_or_insert_with(|| "Usage report".into());
            primary.add(w);
        }
        return primary.finish(c.request, c.now);
    }
    let mut provider = rows.finish(c.request, at)?;
    if stale {
        provider.limits.state = State::Stale;
    }
    Ok(provider)
}
