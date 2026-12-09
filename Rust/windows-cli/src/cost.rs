//! Typed projection of the Windows companion's ProviderCostUsage record.
use crate::{date, wire::J};
use std::borrow::Cow;

// Keep validated rows together. The eight output keys need no per-row storage.
#[derive(Clone, Debug)]
pub struct Entry<'a> {
    date: Cow<'a, str>,
    model: Option<Cow<'a, str>>,
    counts: [Option<i64>; 4],
    cost: Option<f64>,
    estimate: Option<f64>,
}

impl Entry<'_> {
    pub fn fields(&self) -> [(&'static str, J<'_>); 8] {
        let [input, output, reasoning, requests] = self.counts;
        [
            ("date", J::Str(Cow::Borrowed(&self.date))),
            (
                "model",
                self.model
                    .as_deref()
                    .map_or(J::Null, |s| J::Str(Cow::Borrowed(s))),
            ),
            ("inputTokens", input.map_or(J::Null, J::Int)),
            ("outputTokens", output.map_or(J::Null, J::Int)),
            ("reasoningTokens", reasoning.map_or(J::Null, J::Int)),
            ("requests", requests.map_or(J::Null, J::Int)),
            ("cost", self.cost.map_or(J::Null, J::Float)),
            ("estimatedCost", self.estimate.map_or(J::Null, J::Float)),
        ]
    }
}

fn entry<'input>(
    row: &J<'input>,
    credits: bool,
    output: Option<&mut Vec<Entry<'input>>>,
) -> Option<()> {
    fn count(value: &J) -> Option<Option<i64>> {
        match value {
            J::Null => Some(None),
            _ => {
                let n = value.int()?;
                (n >= 0).then_some(Some(n))
            }
        }
    }
    let amount = |value: &J| match value {
        J::Null => Some(None),
        _ => {
            let n = value.float()?;
            (n.is_finite() && (credits || n >= 0.0)).then_some(Some(n))
        }
    };
    let (mut date, mut model, mut cost, mut estimate) = (None, None, None, None);
    let mut counts = [None; 4];
    let mut extensions = false;
    // The decoder already rejects duplicate members. Check aliases and metadata
    // through the common object rules when any extension is present.
    for (key, value) in row.obj()? {
        match key.as_ref() {
            "date" => {
                let J::Str(s) = value else {
                    return None;
                };
                date::days_since_origin(s.as_bytes())?;
                date = Some(s);
            }
            "model" => {
                model = match value {
                    J::Null => None,
                    J::Str(s) if s.encode_utf16().count() <= 1024 => Some(s),
                    _ => return None,
                }
            }
            "inputTokens" => counts[0] = count(value)?,
            "outputTokens" => counts[1] = count(value)?,
            "reasoningTokens" => counts[2] = count(value)?,
            "requests" => counts[3] = count(value)?,
            "cost" => cost = amount(value)?,
            "estimatedCost" => estimate = amount(value)?,
            _ => extensions = true,
        }
    }
    if extensions {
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
    }
    let day = date?;
    if !credits
        && cost
            .zip(estimate)
            .is_some_and(|(cost, estimate)| estimate > cost)
    {
        return None;
    }
    if let Some(entries) = output {
        entries.push(Entry {
            date: day.clone(),
            model: model.cloned(),
            counts,
            cost,
            estimate,
        });
    }
    Some(())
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
    let mut entries = render.then(|| Vec::with_capacity(rows.len()));
    for row in rows {
        entry(row, credits, entries.as_mut())?;
    }
    let Some(entries) = entries else {
        return Some(J::Null);
    };
    Some(J::object([
        ("currency", J::text(currency)),
        ("historyDays", J::Int(days)),
        ("historyLabel", J::text(label)),
        ("windowEnd", end.clone()),
        ("entries", J::CostEntries(entries)),
        ("allowCredits", J::Bool(credits)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::{J, history};

    fn project(rows: &str, credits: bool, render: bool) -> Option<String> {
        let raw = format!(
            r#"{{"currency":"USD","historyDays":30,"historyLabel":"History","allowCredits":{credits},"entries":[{rows}]}}"#
        );
        let value: J = serde_json::from_str(&raw).ok()?;
        let projected = history(&value, render)?;
        if !render {
            assert!(matches!(projected, J::Null));
        }
        projected.pretty()
    }

    #[test]
    fn entries_keep_field_order_nulls_escaped_names_and_numbers() {
        let rows = r#"{"requests":7,"estimatedCost":-0.5,"model":"A\u002bB","date":"2024-02-29","x":1,"reasoningTokens":3,"cost":-0.0,"outputTokens":2,"inputTokens":9223372036854775807},{"date":"2024-03-01"}"#;
        let json = project(rows, true, true).unwrap();
        let expected = r#"{
  "currency": "USD",
  "historyDays": 30,
  "historyLabel": "History",
  "windowEnd": null,
  "entries": [
    {
      "date": "2024-02-29",
      "model": "A\u002BB",
      "inputTokens": 9223372036854775807,
      "outputTokens": 2,
      "reasoningTokens": 3,
      "requests": 7,
      "cost": -0,
      "estimatedCost": -0.5
    },
    {
      "date": "2024-03-01",
      "model": null,
      "inputTokens": null,
      "outputTokens": null,
      "reasoningTokens": null,
      "requests": null,
      "cost": null,
      "estimatedCost": null
    }
  ],
  "allowCredits": true
}"#;
        let newline = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(json, expected.replace('\n', newline));
        assert!(
            project("", false, true)
                .unwrap()
                .contains("\"entries\": []")
        );
        assert_eq!(project(rows, true, false).as_deref(), Some("null"));
    }

    #[test]
    fn invalid_rows_still_require_the_typed_reader_when_hidden() {
        for invalid in [
            r#"{}"#,
            r#"{"date":"1900-02-29"}"#,
            r#"{"date":"2000-02-29","cost":-1}"#,
            r#"{"date":"2000-02-29","cost":1,"estimatedCost":2}"#,
            r#"{"date":"2000-02-29","model":false}"#,
            r#"{"date":"2000-02-29","requests":-1}"#,
            r#"{"date":"2000-02-29","inputTokens":9223372036854775808}"#,
            r#"{"date":"2000-02-29","Cost":1}"#,
            r#"{"date":"2000-02-29","$id":2}"#,
            r#"{"date":"2000-02-29","requests":1,"requests":2}"#,
        ] {
            for render in [false, true] {
                let rows = format!(r#"{{"date":"2000-01-01"}},{invalid}"#);
                assert!(project(&rows, false, render).is_none(), "{rows}");
            }
        }
    }
}
