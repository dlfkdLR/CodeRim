//! MiniMax billing exports may include multiple currencies and failed calls.
//! Keep monetary values in the units supplied by the report and never label
//! an unknown currency as USD or infer a charge from a token quota.
use super::*;
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};

fn timestamp(row: &Value, zone: &TimeZone) -> Option<Timestamp> {
    if let Some(at) = wire_date(&row["created_at"]).or_else(|| date(&row["consume_time"])) {
        return Some(at);
    }
    let value = text(field(row, &["ymd", "consume_time"]))?.replace('/', "-");
    let local = if value.len() == 8 {
        Date::strptime("%Y%m%d", &value).ok()?.at(0, 0, 0, 0)
    } else if value.len() == 10 {
        value.parse::<Date>().ok()?.at(0, 0, 0, 0)
    } else {
        value.parse::<DateTime>().ok()?
    };
    Some(local.to_zoned(zone.clone()).ok()?.timestamp())
}

#[derive(Default)]
struct Total {
    tokens: Option<i64>,
    cash: BTreeMap<String, f64>,
}
impl Total {
    fn add(&mut self, tokens: Option<i64>, cash: Option<f64>, unit: &str) -> Result<(), Failure> {
        if let Some(n) = tokens {
            self.tokens = Some(
                self.tokens
                    .unwrap_or_default()
                    .checked_add(n)
                    .ok_or(Failure::Invalid)?,
            );
        }
        if let Some(value) = cash {
            let sum = self.cash.entry(unit.to_owned()).or_default();
            *sum += value;
            if !sum.is_finite() {
                return Err(Failure::Invalid);
            }
        }
        Ok(())
    }
    fn write(&self, rows: &mut Rows, period: &str, name: &str) {
        rows.counter(
            &format!("billing-{period}-tokens"),
            &format!("{name} · Tokens"),
            self.tokens,
            "tokens",
        );
        for (unit, n) in &self.cash {
            let key = format!("billing-{period}-cash-{unit}");
            let title = format!("{name} · Cash");
            if unit.is_empty() {
                rows.description(&key, &title, &format!("{n:.2}"));
            } else {
                rows.amount(&key, &title, Some(*n), unit);
            }
        }
    }
}

pub(super) fn append(rows: &mut Rows, data: &Value, now: Timestamp) -> Result<(), Failure> {
    let report = data.get("billing").unwrap_or(data);
    let Some(entries) = report["charge_records"].as_array() else {
        return Ok(());
    };
    if entries.len() > 50_000 {
        return Err(Failure::Invalid);
    }
    let zone = TimeZone::system();
    let today = now.to_zoned(zone.clone()).date();
    let first = today.checked_sub(29.days()).map_err(|_| Failure::Invalid)?;
    let (mut day, mut month) = (Total::default(), Total::default());
    let mut leaders = [BTreeMap::<&str, i64>::new(), BTreeMap::new()];
    let mut earliest = today;
    for entry in entries {
        let status = field(entry, &["result", "status"]);
        if !status.is_null() && !text(status).is_some_and(|v| v.eq_ignore_ascii_case("SUCCESS")) {
            continue;
        }
        let Some(at) = timestamp(entry, &zone) else {
            rows.partial = true;
            continue;
        };
        let date = at.to_zoned(zone.clone()).date();
        earliest = earliest.min(date);
        if date < first || at > now {
            continue;
        }
        let input = count(&entry["consume_input_token"]);
        let output = count(&entry["consume_output_token"]);
        let tokens = count(&entry["consume_token"])
            .filter(|n| *n > 0)
            .or_else(|| {
                if input.is_none() && output.is_none() {
                    return count(&entry["consume_token"]);
                }
                input.unwrap_or(0).checked_add(output.unwrap_or(0))
            });
        let mut cash = positive(field(
            entry,
            &["consume_cash_after_voucher", "consume_cash"],
        ));
        let currency = text(field(entry, &["currency", "currency_code"]))
            .or_else(|| text(&report["currency"]));
        let unit = match currency {
            Some("USD") => "USD",
            Some("CNY") => "CNY",
            None => "",
            Some(_) => {
                // An unknown currency cannot be added to another ledger.
                // Independently reported token counts are still useful.
                rows.partial |= cash.is_some();
                cash = None;
                ""
            }
        };
        month.add(tokens, cash, unit)?;
        if date == today {
            day.add(tokens, cash, unit)?;
        }
        if let Some(n) = tokens {
            for (field, counts) in ["model", "method"].into_iter().zip(&mut leaders) {
                if let Some(label) = text(&entry[field]) {
                    let count = counts.entry(label).or_default();
                    *count = count.checked_add(n).ok_or(Failure::Invalid)?;
                }
            }
        }
    }
    rows.partial |= count(&report["total_cnt"])
        .is_some_and(|total| total > entries.len() as i64 && earliest >= first);
    let start = rows.windows.len();
    day.write(rows, "today", "Today");
    month.write(rows, "30d", "30 days");
    if !leaders[0].is_empty() {
        rows.counter(
            "billing-model-count",
            "Models",
            Some(leaders[0].len() as i64),
            "models",
        );
    }
    for ((id, title), totals) in [("model", "Top model"), ("method", "Top method")]
        .into_iter()
        .zip(leaders)
    {
        if let Some((name, n)) = totals
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
        {
            rows.counter(
                &format!("billing-top-{id}"),
                &format!("{title} · {name}"),
                Some(n),
                "tokens",
            );
        }
    }
    rows.section(start, "Billing history");
    Ok(())
}
