//! Borrow a title from ordinary JSON and preserve the native decoder for other records.
use crate::json_compat::{Object, supported_strings};
use serde::Deserialize;

pub(super) const MARKER: &[u8] = br#"-title""#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    custom_title: Option<&'a str>,
    ai_title: Option<&'a str>,
}

pub(super) fn project(line: &[u8]) -> Option<(u8, &[u8])> {
    if !supported_strings::<true>(line, |text| str::from_utf8(text).is_ok()) {
        return Some((0, line));
    }
    let Ok(Object(row)) = serde_json::from_slice::<Object<Metadata<'_>>>(line) else {
        return Some((0, line));
    };
    match row.kind {
        Some("custom-title") => row.custom_title.map(|s| (1, s.as_bytes())),
        Some("ai-title") => row.ai_title.map(|s| (2, s.as_bytes())),
        _ => None,
    }
}
