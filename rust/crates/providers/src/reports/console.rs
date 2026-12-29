//! Daily usage exports. Keep file dates independent of the refresh clock and
//! keep different currencies in separate rows. Only a single-currency series
//! can be represented by the contract's cost chart.
use super::*;
use coderim_contracts::{CostEntry, CostUsage};
use jiff::{Span, civil::Date, tz::TimeZone};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Totals {
    input: Option<i64>,
    cached: Option<i64>,
    uncached: Option<i64>,
    output: Option<i64>,
    requests: Option<i64>,
    money: BTreeMap<String, f64>,
}

fn sum(a: Option<i64>, b: Option<i64>) -> Result<Option<i64>, Failure> {
    match (a, b) {
        (Some(x), Some(y)) => x.checked_add(y).map(Some).ok_or(Failure::Invalid),
        _ => Ok(a.or(b)),
    }
}

impl Totals {
    fn tokens(&self) -> Result<Option<i64>, Failure> {
        sum(self.input, self.output)
    }
    fn empty(&self) -> bool {
        self.input.is_none()
            && self.output.is_none()
            && self.requests.is_none()
            && self.money.is_empty()
    }
    fn add(&mut self, rhs: &Self) -> Result<(), Failure> {
        self.input = sum(self.input, rhs.input)?;
        self.cached = sum(self.cached, rhs.cached)?;
        self.uncached = sum(self.uncached, rhs.uncached)?;
        self.output = sum(self.output, rhs.output)?;
        self.requests = sum(self.requests, rhs.requests)?;
        for (currency, v) in &rhs.money {
            let total = self.money.entry(currency.clone()).or_default();
            *total += v;
            if !total.is_finite() {
                return Err(Failure::Invalid);
            }
        }
        Ok(())
    }
    fn present(
        &self,
        rows: &mut Rows,
        prefix: &str,
        section: &str,
        detail: bool,
    ) -> Result<(), Failure> {
        let start = rows.windows.len();
        rows.counter(
            &format!("{prefix}-tokens"),
            "Tokens",
            self.tokens()?,
            "tokens",
        );
        rows.counter(
            &format!("{prefix}-requests"),
            "Requests",
            self.requests,
            "requests",
        );
        if detail {
            for (id, title, n) in [
                ("input", "Input", self.input),
                ("cached", "Cached input", self.cached),
                ("uncached", "Uncached input", self.uncached),
                ("output", "Output", self.output),
            ] {
                rows.counter(&format!("{prefix}-{id}"), title, n, "tokens");
            }
        }
        for (currency, value) in &self.money {
            rows.amount(
                &format!("{prefix}-cost-{currency}"),
                "Cost",
                Some(*value),
                currency,
            );
        }
        rows.section(start, section);
        Ok(())
    }
}

#[derive(Default)]
struct Series {
    days: BTreeMap<(Date, Option<String>), Totals>,
    tracking_ids: BTreeMap<Date, BTreeSet<String>>,
    partial: bool,
    monthly: bool,
}

fn day(value: &Value) -> Option<Date> {
    wire_date(value)
        .map(|v| v.to_zoned(TimeZone::UTC).date())
        .or_else(|| text(value)?.parse::<Date>().ok())
}

fn model(value: &Value) -> Option<String> {
    text(value)
        .filter(|name| {
            name.len() <= 128
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " .-/_:()".contains(c))
        })
        .map(str::to_owned)
}

impl Series {
    fn push(&mut self, date: Option<Date>, name: &Value, data: Totals) -> Result<(), Failure> {
        let Some(date) = date.filter(|_| !data.empty()) else {
            self.partial = true;
            return Ok(());
        };
        self.days
            .entry((date, model(name)))
            .or_default()
            .add(&data)?;
        if self.days.len() > 10_000 {
            return Err(Failure::Invalid);
        }
        Ok(())
    }

    fn finish(mut self, at: &mut Timestamp) -> Result<Rows, Failure> {
        let stamp = at.to_zoned(TimeZone::UTC).date();
        self.days.retain(|(date, _), _| {
            self.partial |= *date > stamp;
            *date <= stamp
        });
        let end = self.days.keys().next_back().ok_or(Failure::Unavailable)?.0;
        if end < stamp {
            *at = end
                .to_zoned(TimeZone::UTC)
                .map_err(|_| Failure::Invalid)?
                .timestamp();
        }
        let days = if self.monthly {
            i64::from(end.day())
        } else {
            30
        };
        let begin = end
            .checked_sub(Span::new().days(days - 1))
            .map_err(|_| Failure::Invalid)?;
        self.days.retain(|(date, _), _| *date >= begin);
        let label = format!("{begin} – {end} (UTC)");
        let mut totals = Totals::default();
        let mut last = Totals::default();
        let mut models: BTreeMap<&str, Totals> = BTreeMap::new();
        for ((date, name), data) in &self.days {
            totals.add(data)?;
            if *date == end {
                last.add(data)?;
            }
            if let Some(name) = name {
                models.entry(name).or_default().add(data)?;
            }
        }
        let mut rows = Rows {
            partial: self.partial,
            ..Default::default()
        };
        totals.present(&mut rows, "report", &label, true)?;
        let keys = self
            .tracking_ids
            .range(begin..=end)
            .flat_map(|(_, ids)| ids.iter())
            .collect::<BTreeSet<_>>();
        if !keys.is_empty() {
            let start = rows.windows.len();
            rows.counter("report-keys", "Keys", Some(keys.len() as i64), "keys");
            rows.section(start, &label);
        }
        last.present(&mut rows, "report-day", &format!("{end} (UTC)"), false)?;
        let mut ranked = models.into_iter().collect::<Vec<_>>();
        ranked.sort_by_key(|(name, v)| {
            (
                std::cmp::Reverse(v.input.unwrap_or(0).saturating_add(v.output.unwrap_or(0))),
                std::cmp::Reverse(v.requests),
                *name,
            )
        });
        for (i, (name, v)) in ranked.iter().take(20).enumerate() {
            v.present(&mut rows, &format!("report-model-{}", i + 1), name, false)?;
        }
        if totals.money.len() == 1 {
            let currency = totals.money.into_keys().next().ok_or(Failure::Invalid)?;
            let entries = self
                .days
                .into_iter()
                .map(|((date, model), v)| CostEntry {
                    date,
                    model,
                    input_tokens: v.input,
                    output_tokens: v.output,
                    requests: v.requests,
                    cost: v.money.get(&currency).copied(),
                    ..Default::default()
                })
                .collect();
            rows.cost_usage = Some(CostUsage {
                currency,
                history_days: days,
                history_label: label,
                window_end: Some(end),
                entries,
                allow_credits: false,
            });
        }
        Ok(rows)
    }
}

pub(super) fn groq(root: &Value, at: &mut Timestamp) -> Result<Rows, Failure> {
    let mut report = Series::default();
    for row in root["data"].as_array().ok_or(Failure::Invalid)? {
        let mut value = Totals {
            input: count(&row["n_context_tokens_total"]),
            uncached: count(&row["n_non_cached_context_tokens_total"]),
            output: count(&row["n_generated_tokens_total"]),
            requests: count(&row["num_requests"]),
            ..Default::default()
        };
        if let Some((input, non)) = value.input.zip(value.uncached) {
            if non <= input {
                value.cached = Some(input - non);
            } else {
                value.uncached = None;
                report.partial = true;
            }
        }
        if let Some(cost) = positive(&row["cost"]) {
            value.money.insert("USD".to_owned(), cost);
        } else if !row["cost"].is_null() {
            report.partial = true;
        }
        report.push(day(&row["timestamp"]), &row["model"], value)?;
    }
    report.finish(at)
}

fn deepseek_data(root: &Value) -> Result<&Value, Failure> {
    for code in [&root["code"], &root["data"]["biz_code"]] {
        if !code.is_null() && count(code) != Some(0) {
            return Err(Failure::Invalid);
        }
    }
    Ok(&root["data"]["biz_data"])
}

impl Series {
    fn categories<'a>(
        &mut self,
        items: impl Iterator<Item = (&'a str, &'a Value)>,
        currency: Option<&str>,
    ) -> Result<Totals, Failure> {
        let mut v = Totals::default();
        for (key, raw) in items {
            let field = match key {
                "PROMPT_CACHE_HIT_TOKEN" => &mut v.cached,
                "PROMPT_CACHE_MISS_TOKEN" => &mut v.uncached,
                "RESPONSE_TOKEN" => &mut v.output,
                "REQUEST" if currency.is_none() => &mut v.requests,
                _ => continue,
            };
            if let Some(currency) = currency {
                if let Some(n) = positive(raw) {
                    *v.money.entry(currency.to_owned()).or_default() += n;
                } else {
                    self.partial = true;
                }
            } else if let Some(n) = count(raw) {
                *field = sum(*field, Some(n))?;
            } else {
                self.partial = true;
            }
        }
        v.input = sum(v.cached, v.uncached)?;
        Ok(v)
    }

    fn block(&mut self, block: &Value, currency: Option<&str>) -> Result<(), Failure> {
        if let Some(days) = block["days"].as_array() {
            self.monthly = true;
            for row in days {
                for item in list(&row["data"]) {
                    let totals = self.categories(
                        list(&item["usage"])
                            .iter()
                            .filter_map(|x| Some((text(&x["type"])?, &x["amount"]))),
                        currency,
                    )?;
                    self.push(day(&row["date"]), &item["model"], totals)?;
                }
            }
        } else if let Some(series) = block["series"].as_array() {
            for line in series {
                let tracking_id = text(&line["api_key"]["tracking_id"]);
                for bucket in list(&line["buckets"]) {
                    let v = if let Some(unit) = currency {
                        let mut totals = Totals::default();
                        if let Some(n) = positive(&bucket["cost"]) {
                            totals.money.insert(unit.to_owned(), n);
                        }
                        totals
                    } else {
                        self.categories(
                            bucket["usage"]
                                .as_object()
                                .into_iter()
                                .flatten()
                                .map(|(k, v)| (k.as_str(), v)),
                            None,
                        )?
                    };
                    let date = day(&bucket["time"]);
                    if let (Some(id), Some(d)) = (tracking_id, date)
                        && !v.empty()
                    {
                        self.tracking_ids
                            .entry(d)
                            .or_default()
                            .insert(id.to_owned());
                    }
                    self.push(date, &line["model"], v)?;
                }
            }
        } else {
            self.partial = true;
        }
        Ok(())
    }
}

pub(super) fn deepseek(
    usage: Option<&Value>,
    cost: Option<&Value>,
    at: &mut Timestamp,
) -> Result<Rows, Failure> {
    let mut report = Series::default();
    if let Some(data) = usage {
        match deepseek_data(data) {
            Ok(block) => report.block(block, None)?,
            Err(e) if cost.is_none() => return Err(e),
            Err(_) => report.partial = true,
        }
    }
    if let Some(data) = cost {
        match deepseek_data(data) {
            Ok(blocks) => {
                let blocks = blocks.as_array().or_else(|| blocks["data"].as_array());
                if blocks.is_none() {
                    report.partial = true;
                }
                for block in blocks.into_iter().flatten() {
                    let Some(currency @ ("USD" | "CNY")) = text(&block["currency"]) else {
                        report.partial = true;
                        continue;
                    };
                    report.block(block, Some(currency))?;
                }
            }
            Err(e) if usage.is_none() => return Err(e),
            Err(_) => report.partial = true,
        }
    }
    report.finish(at)
}
