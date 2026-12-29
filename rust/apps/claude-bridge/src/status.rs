//! Concurrent status callbacks can only publish selected numeric limits.
//! The incoming JSON can contain unrelated, sensitive conversation context.

use crate::{Config, identity};
use coderim_contracts::write_atomic;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    path::Path,
};

#[derive(Deserialize)]
pub struct Input {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    rate_limits: Value,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    used: f64,
    resets_at: Option<f64>,
}

impl Input {
    fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Err("Expected a JSON object.");
        }
        serde_json::from_slice(bytes).map_err(|_| "Invalid status-line input.")
    }

    pub fn read(max: usize) -> Result<Self, &'static str> {
        let mut bytes = Vec::new();
        io::stdin()
            .lock()
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Unable to read status-line input.")?;
        if bytes.len() > max {
            return Err("Status-line input is too large.");
        }
        Self::parse(&bytes)
    }

    fn reading(&self, id: &str) -> Option<Reading> {
        let row = self.rate_limits.get(id)?;
        let used = row.get("used_percentage")?.as_f64()?;
        let resets_at = row
            .get("resets_at")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite());
        (0.0..=100.0)
            .contains(&used)
            .then_some(Reading { used, resets_at })
    }

    pub fn publish_mac(
        &self,
        config: &Config,
        path: &Path,
        now: Timestamp,
    ) -> Result<String, &'static str> {
        let mut payload = json!({"fetchedAt":now.as_nanosecond() as f64 / 1e9});
        let mut lines = Vec::new();
        for (key, field, label) in [
            ("five_hour", "fiveHour", "5h"),
            ("seven_day", "sevenDay", "7d"),
        ] {
            if let Some(value) = self.reading(key) {
                lines.push(format!(
                    "{label} {}% left",
                    (100.0 - value.used).round() as i32
                ));
                payload[field] = json!({"usedPercentage":value.used});
                if let Some(reset) = value.resets_at {
                    payload[field]["resetsAt"] = json!(reset);
                }
            }
        }
        if lines.is_empty() {
            return Ok("Claude limits appear after the first response.".to_owned());
        }
        // A callback from a previous Claude login must never be rebound to
        // a new account. Both platforms bind session IDs at SessionStart.
        if let Some(session) = &self.session_id
            && let Some(scope) = identity::profile_scope(config)
            && identity::matches(config, session, &scope)
            && identity::profile_scope(config).as_ref() == Some(&scope)
        {
            payload["accountScope"] = json!(scope);
        } else {
            return Ok(lines.join(" · "));
        }
        write_atomic(
            path,
            &serde_json::to_vec(&payload).map_err(|_| "Invalid limits.")?,
        )
        .map_err(|_| "Unable to publish local Claude limits.")?;
        Ok(lines.join(" · "))
    }

    pub fn publish_windows(&self, config: &Config, now: Timestamp) -> Result<String, &'static str> {
        let mut quotas = json!({});
        let mut lines = Vec::new();
        for (key, label) in [("five_hour", "5 hours"), ("seven_day", "Weekly")] {
            if let Some(value) = self.reading(key) {
                lines.push(format!("{label} {:.0}%", value.used));
                let reset = value
                    .resets_at
                    .filter(|t| (-62_135_596_800.0..253_402_300_800.0).contains(t))
                    .map(|t| t.floor() as i64);
                quotas[key] = json!({"used_percentage":value.used,"resets_at":reset});
            }
        }
        if lines.is_empty() {
            return Ok(String::new());
        }
        if let Some(session) = &self.session_id
            && let Some(scope) = identity::current_scope(config)
            && identity::matches(config, session, &scope)
        {
            let bytes = serde_json::to_vec(&json!({
                "updatedAt":now, "accountScope":scope, "rate_limits":quotas,
            }))
            .map_err(|_| "Invalid limits.")?;
            if identity::current_scope(config).as_ref() == Some(&scope) {
                write_atomic(&config.data.join("claude-limits.json"), &bytes)
                    .map_err(|_| "Unable to publish local Claude limits.")?;
            }
        }
        Ok(lines.join(" · "))
    }
}
