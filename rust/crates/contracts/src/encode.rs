//! Explicit allowlists prevent display-only metadata from leaking to CLI JSON.
//! Mac commands keep all fields and periods. Windows commands narrow the
//! returned sections and periods, retaining the legacy explicit nulls.

use crate::{
    Error, History, LocalUsage, Period, Profile, Provider, SCHEMA_VERSION, Snapshot, Tokens, View,
    Window,
};
use jiff::Timestamp;
use serde_json::{Value, json};

fn date(value: Timestamp, profile: Profile) -> String {
    match profile {
        Profile::Mac => format!("{value:.0}"),
        Profile::Windows => value.to_string().replace('Z', "+00:00"),
    }
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn omit_missing(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|_, v| !v.is_null());
    }
    value
}

fn tokens(t: Tokens, profile: Profile) -> Value {
    let mut result = json!({
        "inputTokens":t.input_tokens,
        "cachedInputTokens":t.cached_input_tokens,
        "outputTokens":t.output_tokens,
        "totalTokens":t.total(),
    });
    if profile == Profile::Windows {
        result["cacheWriteInputTokens"] = json!(t.cache_write_input_tokens);
        result["isZero"] = json!(t.total() == 0);
        result["isValid"] = json!(t.valid());
        result["uncachedInputTokens"] =
            json!(t.input_tokens - t.cached_input_tokens - t.cache_write_input_tokens.unwrap_or(0));
    }
    result
}

fn local(local: &LocalUsage, profile: Profile, period: Option<Period>) -> Value {
    let totals: serde_json::Map<_, _> = local
        .totals
        .iter()
        .filter(|(key, _)| period.is_none_or(|wanted| wanted == **key))
        .map(|(key, value)| (key.as_str().to_owned(), tokens(*value, profile)))
        .collect();
    let mut result = json!({
        "scope":profile.scope(),
        "state":local.state,
        "updatedAt":local.updated_at.map(|v| date(v, profile)),
        "periodsAsOf":date(local.periods_as_of, profile),
        "timeZoneIdentifier": local.time_zone_identifier,
        "totals": totals,
    });
    match profile {
        Profile::Mac => {
            result["historyComplete"] = json!(local.history_complete);
            omit_missing(result)
        }
        Profile::Windows => {
            if local.stale {
                result["stale"] = json!(true);
            }
            result
        }
    }
}

fn window(item: &Window, profile: Profile) -> Value {
    let mut result = json!({
        "id":item.id,
        "name":item.name,
        "durationMinutes":item.duration_minutes,
        "usedPercent":item.used_percent.map(number),
        "remainingCount":item.remaining_count,
        "usedCount":item.used_count,
        "unit":item.unit,
        "displayValue":item.display_value,
        "resetsAt":item.resets_at.map(|v| date(v,profile)),
    });
    match profile {
        Profile::Mac => omit_missing(result),
        Profile::Windows => {
            result["remainingPercent"] = json!(item.remaining_percent().map(number));
            if let Some(group) = &item.group {
                result["group"] = json!(group);
            }
            if let Some(title) = &item.account_limit_name {
                result["accountLimitName"] = json!(title);
            }
            result
        }
    }
}

fn limits(row: &Provider, profile: Profile) -> Value {
    let limits = &row.limits;
    let mut result = json!({
        "state":limits.state,
        "updatedAt":limits.updated_at.map(|v| date(v,profile)),
        "message":limits.message,
        "windows":limits.windows.iter().map(|w| window(w, profile)).collect::<Vec<_>>(),
    });
    match profile {
        Profile::Mac => {
            result["headlineID"] = json!(limits.headline_id);
            result["staleAfterSeconds"] = number(limits.stale_after_seconds);
            omit_missing(result)
        }
        Profile::Windows => {
            result["id"] = json!(row.id);
            result["plan"] = json!(row.plan);
            result["costUsage"] = json!(limits.cost_usage);
            result["headline"] = json!(row.headline(profile).map(|w| window(w, profile)));
            result
        }
    }
}

fn mac_history(history: &History) -> Value {
    let days: Vec<_> = history
        .days
        .iter()
        .map(|day| {
            omit_missing(json!({
                "date":date(day.date, Profile::Mac),
                "tokens":day.tokens,
                "estimatedCostUSD":day.estimated_cost_usd.map(number),
                "costIsPartial":day.cost_is_partial,
            }))
        })
        .collect();
    omit_missing(json!({
        "scope":Profile::Mac.scope(),
        "state":history.state,
        "updatedAt":date(history.updated_at, Profile::Mac),
        "timeZoneIdentifier":history.time_zone_identifier,
        "days":days,
        "totalTokens":history.total_tokens,
        "estimatedCostUSD":history.estimated_cost_usd.map(number),
        "costIsPartial":history.cost_is_partial,
    }))
}

fn mac_provider(row: &Provider) -> Value {
    omit_missing(json!({
        "id":row.id, "name":row.name, "enabled":row.enabled,
        "fidelity":row.fidelity, "plan":row.plan,
        "localUsage":row.local_usage.as_ref().map(|u|local(u,Profile::Mac,None)),
        "history":row.history.as_ref().map(mac_history),
        "limits":limits(row,Profile::Mac),
    }))
}

fn windows_provider(row: &Provider, query: Option<(View, Period)>) -> Value {
    let (view, period) = query.unzip();
    let usage = row
        .local_usage
        .as_ref()
        .filter(|_| view != Some(View::Limits))
        .map(|u| local(u, Profile::Windows, period));
    json!({
        "id":row.id, "name":row.name, "enabled":row.enabled,
        "localUsage":usage,
        "limits":(view != Some(View::Tokens)).then(|| limits(row,Profile::Windows)),
    })
}

impl Snapshot {
    fn json(
        &self,
        profile: Profile,
        query: Option<(View, Period)>,
        pretty: bool,
    ) -> Result<Vec<u8>, Error> {
        self.validate(profile)?;
        let rows: Vec<_> = self
            .providers
            .iter()
            .filter(|row| profile != Profile::Windows || query.is_none() || row.enabled)
            .map(|row| match profile {
                Profile::Mac => mac_provider(row),
                Profile::Windows => windows_provider(row, query),
            })
            .collect();
        let mut envelope = json!({
            "schemaVersion": SCHEMA_VERSION,
            "generatedAt": date(self.generated_at,profile),
            "providers":rows,
        });
        if profile == Profile::Windows
            && let Some((view, period)) = query
        {
            envelope["command"] = json!(view);
            envelope["period"] = json!(period);
        }
        let bytes = if pretty {
            serde_json::to_vec_pretty(&envelope)
        } else {
            serde_json::to_vec(&envelope)
        }
        .map_err(|_| Error::Invalid)?;
        if query.is_none() && bytes.len() > profile.max_bytes() {
            return Err(Error::Invalid);
        }
        Ok(bytes)
    }

    pub fn encode(&self, profile: Profile, pretty: bool) -> Result<Vec<u8>, Error> {
        self.json(profile, None, pretty)
    }

    pub fn cli_json(
        &self,
        profile: Profile,
        view: View,
        period: Period,
        pretty: bool,
    ) -> Result<Vec<u8>, Error> {
        self.json(profile, Some((view, period)), pretty)
    }
}
