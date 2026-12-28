//! Read-only plan details. Context usage describes prompt composition, so
//! these values are details and never take part in quota alerts.
use super::*;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};

fn midnight(raw: &str) -> Option<Timestamp> {
    raw.parse::<Date>()
        .ok()?
        .at(0, 0, 0, 0)
        .to_zoned(TimeZone::UTC)
        .ok()
        .map(|t| t.timestamp())
}

pub(super) fn amp_subscription(rows: &mut Rows, clean: &str, now: Timestamp) {
    let plan = Regex::new(concat!(
        r"(?im)^\s*(?:Subscription\s+([^\r\n:]{1,96})|",
        r"Amp\s+([^\r\n:]{1,96})\s+(?:Subscription|Tier)):"
    ))
    .unwrap();
    rows.plan = plan
        .captures(clean)
        .and_then(|v| v.get(1).or_else(|| v.get(2)))
        .map(|v| v.as_str().trim().into());
    let recharge = Regex::new(concat!(
        r"(?im)^\s*Amp Free:\s*\$?[0-9.]+\s*/\s*\$?([0-9.]+)\s+remaining",
        r"\s*\(replenishes\s*\+\$?([0-9.]+)\s*/\s*hour\)"
    ))
    .unwrap();
    if let Some(m) = recharge.captures(clean)
        && let (Ok(amount), Ok(rate)) = (m[1].parse::<f64>(), m[2].parse::<f64>())
        && amount.is_finite()
        && rate.is_finite()
        && amount > 0.
        && rate > 0.
        && let Some(row) = rows.windows.iter_mut().find(|r| r.id == "free")
    {
        let hours = (amount / rate).round().max(1.);
        if hours < f64::from(i32::MAX) / 60. {
            row.duration_minutes = hours as i64 * 60;
        }
    }
    let period = Regex::new(r"(?i)period\s+(\d{4}-\d{2}-\d{2})\s+to\s+(\d{4}-\d{2}-\d{2})")
        .unwrap()
        .captures(clean)
        .and_then(|m| Some((midnight(&m[1])?, midnight(&m[2])?)))
        .filter(|(a, b)| b > a);
    let reset = period.map(|(_, b)| b).or_else(|| {
        let m = Regex::new(r"(?i)resets upon renewal in (\d{1,3}) (day|month)s?\b")
            .unwrap()
            .captures(clean)?;
        let n = m[1].parse::<i32>().ok()?;
        let span = if m[2].eq_ignore_ascii_case("month") {
            n.months()
        } else {
            n.days()
        };
        now.to_zoned(TimeZone::UTC)
            .checked_add(span)
            .ok()
            .map(|t| t.timestamp())
    });
    for win in &mut rows.windows {
        if matches!(win.id.as_str(), "agent" | "other" | "orb") {
            win.resets_at = reset;
            win.duration_minutes = duration(period.map(|(a, _)| a), reset);
        }
    }
    rows.windows.sort_by_key(|w| match w.id.as_str() {
        "agent" => 0,
        "other" => 1,
        "orb" => 2,
        "free" => 3,
        _ => 4,
    });
}

fn credit_row(
    rows: &mut Rows,
    id: &str,
    name: &str,
    used: f64,
    total: f64,
    reset: Option<Timestamp>,
) -> Result<(), Failure> {
    let percent = ratio(Some(used), Some(total))
        .filter(|n| *n <= 100.)
        .ok_or(Failure::Invalid)?;
    rows.add(Window {
        id: id.into(),
        name: name.into(),
        unit: Some("credits".into()),
        used_percent: Some(percent),
        resets_at: reset,
        display_value: Some(format!("{used:.2} / {total:.2} credits")),
        ..Default::default()
    });
    Ok(())
}

pub(super) fn bonus_rows(rows: &mut Rows, info: &Value) -> Result<(), Failure> {
    for item in list(&info["bonuses"]) {
        let used = positive(field(item, &["currentUsageWithPrecision", "currentUsage"]));
        let total = positive(field(item, &["usageLimitWithPrecision", "usageLimit"]));
        if let Some((used, total)) = used.zip(total) {
            credit_row(
                rows,
                "bonus",
                "Bonus credits",
                used,
                total,
                wire_date(field(item, &["expiresAt", "expiryDate"])),
            )?;
        }
    }
    Ok(())
}

const CONTEXT: [(&str, &str); 5] = [
    ("totalPercentUsed", "Context window"),
    ("contextFilesPercent", "Context files"),
    ("toolsPercent", "Tools"),
    ("kiroResponsesPercent", "Kiro responses"),
    ("promptsPercent", "Prompts"),
];

pub(super) fn context_rows(rows: &mut Rows, root: &Value) {
    let begin = rows.windows.len();
    for (key, name) in CONTEXT {
        if let Some(pct) = positive(&root["contextUsage"][key]).filter(|p| *p <= 100.) {
            rows.description(&format!("context.{key}"), name, &format!("{pct}%"));
        }
    }
    rows.section(begin, "Context usage");
}

fn clean_cli(v: &Value) -> Option<String> {
    let s = v.as_str().filter(|s| s.len() <= 131_072)?;
    Some(
        Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]")
            .unwrap()
            .replace_all(s, "")
            .replace(',', ""),
    )
}

pub(crate) fn kiro_cli(root: &Value, at: Timestamp) -> Result<Rows, Failure> {
    let usage = clean_cli(&root["usage"]).ok_or(Failure::Invalid)?;
    let mut rows = Rows::default();
    let reset = Regex::new(r"(?i)resets on (\d{4}-\d{2}-\d{2})")
        .unwrap()
        .captures(&usage)
        .and_then(|m| midnight(&m[1]));
    if let Some(plan) = Regex::new(r"(?im)\|\s*(KIRO [A-Z][A-Z0-9 +_-]{0,44})\s*$")
        .unwrap()
        .captures(&usage)
    {
        rows.plan = Some(plan[1].trim().into());
    }
    let credits =
        Regex::new(r"(?i)Credits\s*\(\s*([0-9.]+)\s+of\s+([0-9.]+)\s+covered in plan\s*\)")
            .unwrap();
    let bonus = Regex::new(concat!(
        r"(?i)Bonus credits:\s*([0-9.]+)\s*/\s*([0-9.]+)\s+credits used",
        r"(?:\s+expires in (\d{1,4}) days?)?"
    ))
    .unwrap();
    if let Some(m) = credits.captures(&usage) {
        credit_row(
            &mut rows,
            "credits",
            "Plan credits",
            m[1].parse().map_err(|_| Failure::Invalid)?,
            m[2].parse().map_err(|_| Failure::Invalid)?,
            reset,
        )?;
    }
    for m in bonus.captures_iter(&usage) {
        let expiry = m
            .get(3)
            .and_then(|v| v.as_str().parse::<i32>().ok())
            .and_then(|n| at.to_zoned(TimeZone::UTC).checked_add(n.days()).ok())
            .map(|d| d.timestamp());
        credit_row(
            &mut rows,
            "bonus",
            "Bonus credits",
            m[1].parse().map_err(|_| Failure::Invalid)?,
            m[2].parse().map_err(|_| Failure::Invalid)?,
            expiry,
        )?;
    }
    if rows.windows.is_empty() {
        return Err(Failure::Invalid);
    }
    if let Some(m) = Regex::new(r"(?i)Overages:\s*(Enabled|Disabled)\b")
        .unwrap()
        .captures(&usage)
    {
        rows.description("overages", "Overages", m[1].trim());
        if m[1].eq_ignore_ascii_case("enabled") {
            for (id, label, pattern, unit) in [
                (
                    "overage",
                    "Overage credits",
                    r"(?im)^\s*Credits used:\s*([0-9.]+)\s*$",
                    "credits",
                ),
                (
                    "rate",
                    "Overage per request",
                    r"(?i)billed at \$([0-9.]+) per request",
                    "USD",
                ),
                (
                    "charges",
                    "Estimated overage charges",
                    r"(?i)Est\.\s*cost:\s*\$([0-9.]+)\s+USD\b",
                    "USD",
                ),
            ] {
                let amount = Regex::new(pattern)
                    .unwrap()
                    .captures(&usage)
                    .and_then(|v| v[1].parse::<f64>().ok())
                    .filter(|n| n.is_finite());
                rows.amount(id, label, amount, unit);
            }
        }
    }
    if let Some(text) = clean_cli(&root["context"]) {
        let mut context = json!({"contextUsage":{}});
        let re = Regex::new(
            r"(?i)(Context window|Context files|Kiro responses|Tools|Prompts):?\s+([0-9.]+)%",
        )
        .unwrap();
        for m in re.captures_iter(&text) {
            if let Some((key, _)) = CONTEXT
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(&m[1]))
            {
                context["contextUsage"][key.to_string()] = Value::String(m[2].into());
            }
        }
        context_rows(&mut rows, &context);
    }
    Ok(rows)
}

// Auggie can list both a monthly base and a larger effective limit when
// credits transfer. Prefer the explicit used/total pair over the base.
pub(crate) fn auggie(data: &Value) -> Result<Rows, Failure> {
    let text = clean_cli(&data["usage"]).ok_or(Failure::Invalid)?;
    let pair = Regex::new(r"(?i)([0-9]+)\s*/\s*([0-9]+)\s+credits used")
        .unwrap()
        .captures(&text);
    let remaining =
        Regex::new(r"(?i)([0-9]+)\s+(?:credits\s+remaining|remaining\s+·\s+[0-9]+\s*/)")
            .unwrap()
            .captures(&text)
            .and_then(|m| m[1].parse::<i64>().ok())
            .ok_or(Failure::Invalid)?;
    let base = Regex::new(r"(?i)([0-9]+)\s+credits\s*/\s*month")
        .unwrap()
        .captures(&text)
        .and_then(|m| m[1].parse::<i64>().ok());
    let mut credits = json!({"usageUnitsRemaining":remaining});
    if let Some(m) = pair {
        let used = m[1].parse::<i64>().map_err(|_| Failure::Invalid)?;
        let limit = m[2].parse::<i64>().map_err(|_| Failure::Invalid)?;
        if used.checked_add(remaining) != Some(limit) {
            return Err(Failure::Invalid);
        }
        credits["usageUnitsConsumedThisBillingCycle"] = json!(used);
        credits["usageUnitsAvailable"] = json!(limit);
    } else if let Some(total) = base.filter(|n| *n >= remaining) {
        credits["usageUnitsAvailable"] = json!(total);
    }
    let mut rows = super::augment_credits(&credits, &Value::Null)?;
    rows.plan = base.map(|value| format!("{value} credits/month"));
    if let Some(row) = rows.windows.first_mut() {
        row.resets_at = Regex::new(r"(?i)billing cycle\s*\(ends\s+(\d{1,2}/\d{1,2}/\d{4})\)")
            .unwrap()
            .captures(&text)
            .and_then(|v| Date::strptime("%m/%d/%Y", &v[1]).ok())
            .and_then(|d| d.to_zoned(TimeZone::system()).ok())
            .map(|t| t.timestamp());
    }
    Ok(rows)
}
