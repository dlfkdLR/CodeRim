//! Bounds and conversions shared at the wire boundary. Each provider chooses
//! its own field names and whether its protocol admits numeric strings.

use crate::{Failure, Request};
use coderim_contracts::{Limits, Provider, State, Window};
use jiff::Timestamp;
use serde_json::Value;

pub(crate) fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

pub(crate) fn integer(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    number(value)
        .filter(|n| n.fract() == 0. && *n >= i64::MIN as f64 && *n < -(i64::MIN as f64))
        .map(|n| n as i64)
}

pub(crate) fn epoch(seconds: f64) -> Option<Timestamp> {
    if !(-62_135_596_800.0..253_402_300_800.).contains(&seconds) {
        return None;
    }
    let whole = seconds.trunc();
    Timestamp::new(whole as i64, (seconds.fract() * 1e9).trunc() as i32).ok()
}

pub(crate) fn date(value: &Value) -> Option<Timestamp> {
    if let Some(s) = text(value) {
        return s.parse().ok();
    }
    let n = number(value).filter(|n| *n > 0.)?;
    epoch(if n > 10_000_000_000. { n / 1000. } else { n })
}

pub(crate) fn reading(
    request: &Request,
    windows: Vec<Window>,
    at: Timestamp,
) -> Result<Provider, Failure> {
    if windows.is_empty() {
        return Err(Failure::Unavailable);
    }
    if windows.len() > 512 {
        return Err(Failure::Invalid);
    }
    let mut provider = Provider::new(&request.id, true).ok_or(Failure::Unsupported)?;
    provider.limits = Limits {
        state: State::Ready,
        updated_at: Some(at),
        windows,
        ..Default::default()
    };
    Ok(provider)
}

pub(crate) fn tightest(row: &mut Provider) {
    row.limits.headline_id = row
        .limits
        .windows
        .iter()
        .rev()
        .filter_map(|win| Some((win.used_percent?, &win.id)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone());
}

pub(crate) fn failure_code(status: u16) -> Failure {
    match status {
        401 => Failure::NeedsAuth,
        403 => Failure::AccessDenied,
        429 => Failure::RateLimited,
        408 | 425 | 500..=599 => Failure::Unavailable,
        _ => Failure::Invalid,
    }
}

// Only formats explicitly accepting decimal strings use this conversion.
pub(crate) fn decimal(value: &Value) -> Option<f64> {
    number(value).or_else(|| text(value)?.parse::<f64>().ok().filter(|n| n.is_finite()))
}
pub(crate) fn positive(value: &Value) -> Option<f64> {
    decimal(value).filter(|n| *n >= 0.)
}
pub(crate) fn count(value: &Value) -> Option<i64> {
    positive(value)
        .filter(|n| n.fract() == 0. && *n <= 1e15)
        .map(|n| n as i64)
}
pub(crate) fn ratio(used: Option<f64>, limit: Option<f64>) -> Option<f64> {
    let used = used.filter(|n| *n >= 0.)?;
    let total = limit.filter(|n| *n > 0.)?;
    let value = used / total * 100.;
    value.is_finite().then_some(value)
}

pub(crate) fn duration(from: Option<Timestamp>, to: Option<Timestamp>) -> i64 {
    from.zip(to)
        .map(|(a, b)| ((b.as_second() - a.as_second()) / 60).clamp(0, i64::from(i32::MAX)))
        .unwrap_or_default()
}

pub(crate) fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn amount(value: f64, unit: &str) -> String {
    let places = if value != 0. && value.abs() < 0.01 {
        6
    } else {
        2
    };
    format!("{value:.places$} {unit}")
}

#[derive(Default)]
pub(crate) struct Rows {
    pub windows: Vec<Window>,
    pub plan: Option<String>,
    pub partial: bool,
    pub headline: Option<String>,
    pub cost_usage: Option<coderim_contracts::CostUsage>,
}

impl Rows {
    pub fn add(&mut self, mut row: Window) {
        if self.windows.len() >= 513 {
            return;
        }
        if row.id.is_empty()
            || row.id.len() > 384
            || row.id.chars().any(char::is_control)
            || row.name.trim().is_empty()
            || row.name.len() > 512
            || row.name.chars().any(char::is_control)
        {
            self.partial = true;
            return;
        }
        if self.windows.iter().any(|w| w.id == row.id) {
            let prefix = format!("{}.", row.id);
            let mut taken = [false; 514];
            for existing in &self.windows {
                if let Some(slot) = existing
                    .id
                    .strip_prefix(&prefix)
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|idx| taken.get_mut(idx))
                {
                    *slot = true;
                }
            }
            let Some(index) = (2..=513).find(|i| !taken[*i]) else {
                return;
            };
            row.id = format!("{}.{index}", row.id);
        }
        if row.used_percent.is_some_and(|n| n < 0. || !n.is_finite()) {
            row.used_percent = None;
        }
        if row.used_percent.is_some()
            || row.used_count.is_some()
            || row.remaining_count.is_some()
            || row.display_value.is_some()
        {
            self.windows.push(row);
        }
    }

    pub fn percent(
        &mut self,
        id: &str,
        name: &str,
        value: Option<f64>,
        reset: Option<Timestamp>,
        minutes: i64,
    ) {
        self.add(Window {
            id: id.into(),
            name: name.into(),
            used_percent: value,
            resets_at: reset,
            duration_minutes: minutes.clamp(0, i64::from(i32::MAX)),
            ..Default::default()
        })
    }

    pub fn amount(&mut self, id: &str, name: &str, value: Option<f64>, unit: &str) {
        if let Some(n) = value.filter(|n| n.is_finite()) {
            self.add(Window {
                id: id.into(),
                name: name.into(),
                unit: Some(unit.into()),
                display_value: Some(amount(n, unit)),
                ..Default::default()
            })
        }
    }

    pub fn finish(self, request: &Request, now: Timestamp) -> Result<Provider, Failure> {
        let mut row = reading(request, self.windows, now)?;
        row.plan = self
            .plan
            .filter(|s| s.len() <= 128 && !s.chars().any(char::is_control));
        row.limits.cost_usage = self.cost_usage;
        row.limits.headline_id = self
            .headline
            .filter(|id| row.limits.windows.iter().any(|w| &w.id == id))
            .or_else(|| row.limits.windows.first().map(|w| w.id.clone()));
        if self.partial {
            row.limits.state = State::Partial;
        }
        Ok(row)
    }
}

pub(crate) fn field<'a>(source: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .find_map(|key| source.get(*key).filter(|v| !v.is_null()))
        .unwrap_or(&Value::Null)
}

/// Some first-party responses wrap the same documented rows in different
/// envelopes. Bound both collection size and descent before projecting rows.
pub(crate) fn objects(root: &Value) -> Vec<&Value> {
    fn visit<'a>(node: &'a Value, depth: usize, nodes: &mut Vec<&'a Value>) {
        if depth > 12 || nodes.len() >= 2048 {
            return;
        }
        match node {
            Value::Object(map) => {
                nodes.push(node);
                for child in map.values() {
                    visit(child, depth + 1, nodes);
                }
            }
            Value::Array(list) => {
                for child in list {
                    visit(child, depth + 1, nodes);
                }
            }
            _ => (),
        }
    }
    let mut nodes = Vec::new();
    visit(root, 0, &mut nodes);
    nodes
}

/// Some provider APIs transmit Unix time as a decimal string.
pub(crate) fn wire_date(value: &Value) -> Option<Timestamp> {
    date(value).or_else(|| {
        let s = text(value)?;
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        date(&Value::from(s.parse::<u64>().ok()?))
    })
}

pub(crate) fn until(now: Timestamp, seconds: Option<f64>) -> Option<Timestamp> {
    let n = seconds.filter(|n| *n > 0. && *n < 315_360_000.)?;
    epoch(now.as_second() as f64 + n)
}
