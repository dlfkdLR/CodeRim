//! No raw input or provider metadata is interpolated in diagnostics. This
//! reporting path only receives the public snapshot or a classified error.

use coderim_contracts::{Error, Profile, SCHEMA_VERSION, Snapshot, State, Timestamp};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    pub status: &'static str,
    pub schema_version: Option<u32>,
    pub enabled_providers: usize,
    pub latest_measurement_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_source_check_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<Timestamp>,
    pub action: &'static str,
}

pub fn diagnose(result: Result<Snapshot, Error>, profile: Profile) -> Diagnosis {
    let snapshot = match result {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let status = match error {
                Error::Missing => "missing",
                Error::Unsupported => "incompatible",
                Error::Invalid => "invalid",
                Error::Unavailable | Error::Write => "unavailable",
            };
            return Diagnosis {
                status,
                schema_version: None,
                enabled_providers: 0,
                latest_measurement_at: None,
                latest_source_check_at: None,
                published_at: None,
                action: match error {
                    Error::Missing => "Open CodeRim Preview and publish a usage snapshot.",
                    Error::Unsupported => "Install matching desktop and CLI versions.",
                    Error::Invalid => "Refresh usage to replace the invalid snapshot.",
                    Error::Unavailable | Error::Write => "Check access to the local snapshot.",
                },
            };
        }
    };
    let mut count = 0;
    let mut latest = None;
    let mut latest_check = None;
    let mut stale = false;
    let mut partial = false;
    let mut readable = false;
    for row in snapshot.providers.iter().filter(|row| row.enabled) {
        count += 1;
        let mut inspect = |state: State, time: Option<Timestamp>| {
            if state.readable() {
                readable = true;
                latest = latest.max(time);
                stale |= state == State::Stale;
                partial |= state == State::Partial;
            }
        };
        inspect(row.limits.state, row.limits.updated_at);
        if let Some(history) = &row.history {
            inspect(history.state, None);
        }
        if let Some(local) = &row.local_usage {
            inspect(local.state, local.updated_at);
            if profile == Profile::Mac {
                latest_check = latest_check.max(local.updated_at);
            }
            stale |= local.stale && local.state.readable();
        }
    }
    let (status, action) = if count == 0 {
        ("disabled", "Enable a provider in CodeRim Preview.")
    } else if !readable {
        (
            "unavailable",
            "Check provider setup and refresh in CodeRim Preview.",
        )
    } else if stale {
        (
            "stale",
            "Refresh usage in the desktop app and check the local time zone.",
        )
    } else if partial || latest.is_none() {
        (
            "partial",
            "Check collection status in the desktop app before relying on totals.",
        )
    } else {
        ("ok", "No action needed.")
    };
    Diagnosis {
        status,
        schema_version: Some(SCHEMA_VERSION),
        enabled_providers: count,
        latest_measurement_at: latest,
        latest_source_check_at: latest_check,
        published_at: (profile == Profile::Mac).then_some(snapshot.generated_at),
        action,
    }
}

impl Diagnosis {
    pub fn text(&self) -> String {
        let schema = self
            .schema_version
            .map_or_else(|| "unknown".to_owned(), |v| v.to_string());
        let time = self
            .latest_measurement_at
            .map_or_else(|| "unknown".to_owned(), |t| t.to_string());
        let publication = self.published_at.map_or_else(String::new, |published| {
            let checked = self
                .latest_source_check_at
                .map_or_else(|| "unknown".to_owned(), |t| t.to_string());
            format!("\nLatest source check {checked}\nSnapshot exported {published}")
        });
        format!(
            "Snapshot {}\nSchema {}\nEnabled providers {}\nLatest measurement {}{}\n{}",
            self.status, schema, self.enabled_providers, time, publication, self.action
        )
    }
}
