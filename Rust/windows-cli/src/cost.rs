//! Typed projection of the Windows companion's ProviderCostUsage record.
use crate::{date, wire::J};

fn entry<'input>(row: &J<'input>, credits: bool, render: bool) -> Option<J<'input>> {
    const COUNTS: [&str; 4] = ["inputTokens", "outputTokens", "reasoningTokens", "requests"];
    row.fields(
        &["date"],
        &[
            "model",
            "inputTokens",
            "outputTokens",
            "reasoningTokens",
            "requests",
            "cost",
            "estimatedCost",
        ],
    )?;
    let day = row.get("date")?;
    date::days_since_origin(day.s()?.as_bytes())?;
    let model = row.get("model").unwrap_or(&J::Null);
    if !matches!(model, J::Null) && model.s()?.encode_utf16().count() > 1024 {
        return None;
    }
    let counts = COUNTS.map(|key| row.nullable(key));
    for value in counts {
        if !matches!(value, J::Null) && value.int()? < 0 {
            return None;
        }
    }
    let amount = |key| match row.get(key) {
        None | Some(J::Null) => Some(None),
        Some(value) => {
            let amount = value.float()?;
            (amount.is_finite() && (credits || amount >= 0.0)).then_some(Some(amount))
        }
    };
    let cost = amount("cost")?;
    let estimate = amount("estimatedCost")?;
    if !credits
        && cost
            .zip(estimate)
            .is_some_and(|(cost, estimate)| estimate > cost)
    {
        return None;
    }
    if !render {
        return Some(J::Null);
    }
    let [input, output, reasoning, requests] = counts;
    Some(J::object([
        ("date", day.clone()),
        ("model", model.clone()),
        ("inputTokens", input.clone()),
        ("outputTokens", output.clone()),
        ("reasoningTokens", reasoning.clone()),
        ("requests", requests.clone()),
        ("cost", cost.map_or(J::Null, J::Float)),
        ("estimatedCost", estimate.map_or(J::Null, J::Float)),
    ]))
}

pub fn history<'input>(raw: &J<'input>, render: bool) -> Option<J<'input>> {
    if matches!(raw, J::Null) {
        return Some(J::Null);
    }
    raw.fields(
        &["currency", "historyDays", "historyLabel", "entries"],
        &["windowEnd", "allowCredits"],
    )?;
    let currency = raw.get("currency")?.s()?;
    let days = raw.get("historyDays")?.int()?;
    let label = raw.get("historyLabel")?.s()?;
    if currency.trim().is_empty()
        || currency.encode_utf16().count() > 16
        || !(1..=366).contains(&days)
        || label.trim().is_empty()
        || label.encode_utf16().count() > 256
    {
        return None;
    }
    let end = raw.get("windowEnd").unwrap_or(&J::Null);
    if !matches!(end, J::Null) {
        date::days_since_origin(end.s()?.as_bytes())?;
    }
    let credits = match raw.get("allowCredits") {
        Some(v) => v.boolean()?,
        None => false,
    };
    let rows = raw.get("entries")?.array()?;
    let mut entries = if render {
        Vec::with_capacity(rows.len())
    } else {
        Vec::new()
    };
    for row in rows {
        let checked = entry(row, credits, render)?;
        if render {
            entries.push(checked);
        }
    }
    if !render {
        return Some(J::Null);
    }
    Some(J::object([
        ("currency", J::text(currency)),
        ("historyDays", J::Int(days)),
        ("historyLabel", J::text(label)),
        ("windowEnd", end.clone()),
        ("entries", J::Array(entries)),
        ("allowCredits", J::Bool(credits)),
    ]))
}
