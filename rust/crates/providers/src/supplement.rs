//! Supplemental readings are separate from quotas. A time percentage, a
//! route share or money saved must never trigger a quota alert.
use crate::{Failure, value::Rows};
use coderim_contracts::Window;
use serde_json::Value;

impl Rows {
    pub(crate) fn description(&mut self, id: &str, name: &str, value: &str) {
        if !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control) {
            self.add(Window {
                id: id.into(),
                name: name.into(),
                display_value: Some(value.into()),
                ..Default::default()
            });
        }
    }
}

/// Retain an authenticated primary reading if an independent breakdown is
/// disabled, unreachable, or slow. Cancellation still invalidates both.
pub(crate) async fn optional_json(
    response: impl Future<Output = Result<Value, Failure>>,
    rows: &mut Rows,
) -> Result<Value, Failure> {
    match tokio::time::timeout(std::time::Duration::from_secs(3), response).await {
        Ok(Ok(data)) => Ok(data),
        Ok(Err(Failure::Cancelled)) => Err(Failure::Cancelled),
        Ok(Err(e)) if rows.windows.is_empty() => Err(e),
        _ => {
            rows.partial = true;
            Ok(Value::Null)
        }
    }
}

impl Rows {
    pub(crate) fn counter(&mut self, id: &str, name: &str, n: Option<i64>, unit: &str) {
        self.add(Window {
            id: id.into(),
            name: name.into(),
            used_count: n,
            unit: Some(unit.into()),
            ..Default::default()
        });
    }

    pub(crate) fn section(&mut self, start: usize, title: &str) {
        for row in &mut self.windows[start..] {
            row.group = Some(title.into());
        }
    }
}
