//! Collapse a normal single-project usage response before the pinned Windows
//! plugin parses it. The plugin still formats the measurements and the period.
use crate::json_compat::{Object, within_dotnet_json_depth};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::slice;

const MAX_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Breakdown<'a> {
    start: Option<&'a str>,
    end: Option<&'a str>,
    resolution: Option<Object<Resolution<'a>>>,
    #[serde(borrow)]
    results: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resolution<'a> {
    units: Option<&'a str>,
    amount: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row<'a> {
    #[serde(borrow)]
    hours: Option<&'a RawValue>,
    total_hours: Option<&'a RawValue>,
    agent_hours: Option<&'a RawValue>,
    tokens_in: Option<&'a RawValue>,
    tokens_out: Option<&'a RawValue>,
    tts_characters: Option<&'a RawValue>,
    requests: Option<&'a RawValue>,
    // The pinned usage breakdown fixture includes these unused grouping labels.
    grouping: Option<Object<Grouping<'a>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grouping<'a> {
    start: Option<&'a str>,
    end: Option<&'a str>,
    endpoint: Option<&'a str>,
}

fn regular_text(value: Option<&str>) -> bool {
    value.is_none_or(|s| s.is_ascii() && s.len() <= 64)
}

fn number(raw: Option<&RawValue>) -> Option<f64> {
    let Some(raw) = raw else { return Some(0.0) };
    let text = raw.get();
    if text.len() > 32 || text.contains(['e', 'E']) {
        return None;
    }
    let value = text.parse::<f64>().ok()?;
    (value == 0.0 || (1e-9..=(1u64 << 42) as f64).contains(&value)).then_some(value)
}

fn count(raw: Option<&RawValue>) -> Option<u64> {
    let n = number(raw)?;
    (n.fract() == 0.0).then_some(n as u64)
}

#[derive(Serialize, Default)]
struct Total {
    hours: f64,
    total_hours: f64,
    agent_hours: f64,
    tokens_in: u64,
    tokens_out: u64,
    tts_characters: u64,
    requests: u64,
}

#[derive(Serialize)]
struct Projected<'a> {
    start: Option<&'a str>,
    end: Option<&'a str>,
    results: [Total; 1],
}

fn project(body: &[u8], output: &mut [u8]) -> Option<usize> {
    if !within_dotnet_json_depth(body) {
        return None;
    }
    let Object(page): Object<Breakdown> = serde_json::from_slice(body).ok()?;
    if !(16..=512).contains(&page.results.len())
        || !regular_text(page.start)
        || !regular_text(page.end)
    {
        return None;
    }
    if let Some(Object(r)) = page.resolution {
        if !regular_text(r.units) {
            return None;
        }
        count(r.amount)?;
    }
    let mut sum = Total::default();
    for raw in page.results {
        let Object(row): Object<Row> = serde_json::from_str(raw.get()).ok()?;
        if let Some(Object(g)) = row.grouping
            && ![g.start, g.end, g.endpoint].into_iter().all(regular_text)
        {
            return None;
        }
        // Use the script's order and binary64 addition for hours. Every
        // integer subtotal is exact at the bounded row count and input size.
        sum.hours += number(row.hours)?;
        sum.total_hours += number(row.total_hours)?;
        sum.agent_hours += number(row.agent_hours)?;
        sum.tokens_in += count(row.tokens_in)?;
        sum.tokens_out += count(row.tokens_out)?;
        sum.tts_characters += count(row.tts_characters)?;
        sum.requests += count(row.requests)?;
    }
    let mut cursor = std::io::Cursor::new(output);
    serde_json::to_writer(
        &mut cursor,
        &Projected {
            start: page.start,
            end: page.end,
            results: [sum],
        },
    )
    .ok()?;
    usize::try_from(cursor.position()).ok()
}

/// # Safety
/// The input and output must be disjoint readable/writable buffers of the
/// stated sizes. Neither buffer is retained. Zero selects the unchanged body.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_deepgram_usage(
    body: *const u8,
    length: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if body.is_null()
        || output.is_null()
        || !(1536..=MAX_BYTES).contains(&length)
        || capacity > 1024
    {
        return 0;
    }
    let body = unsafe { slice::from_raw_parts(body, length) };
    let output = unsafe { slice::from_raw_parts_mut(output, capacity) };
    project(body, output).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breakdown(rows: &[String]) -> Vec<u8> {
        format!(
            r#"{{"results":[{}],"resolution":{{"units":"day","amount":1}}}}"#,
            rows.join(",")
        )
        .into_bytes()
    }

    #[test]
    fn sums_the_pinned_fields_and_leaves_grouping_and_nulls_out() {
        let rows =
            vec![
                r#"{"hours":0.25,"requests":2,"tokens_out":null,"grouping":{"endpoint":"listen"}}"#
                    .into();
                32
            ];
        let mut output = [0; 1024];
        let n = project(&breakdown(&rows), &mut output).unwrap();
        let page: serde_json::Value = serde_json::from_slice(&output[..n]).unwrap();
        assert_eq!(page["results"][0]["hours"], 8.0);
        assert_eq!(page["results"][0]["requests"], 64);
        assert_eq!(page["results"][0]["tokens_out"], 0);
        assert!(page["results"][0].get("grouping").is_none());
    }

    #[test]
    fn preserves_original_body_for_unusual_inputs_and_small_output() {
        let mut rows = vec![r#"{"requests":1}"#.to_owned(); 16];
        assert!(project(&breakdown(&rows), &mut [0; 8]).is_none());
        for bad in [
            "[]",
            r#"{"requests":1.5}"#,
            r#"{"requests":1,"requests":2}"#,
            r#"{"hours":1e999}"#,
            r#"{"future":0}"#,
            r#"{"grouping":[]}"#,
        ] {
            rows[15] = bad.into();
            assert!(
                project(&breakdown(&rows), &mut [0; 1024]).is_none(),
                "{bad}"
            );
        }
        assert!(project(&breakdown(&vec!["{}".into(); 513]), &mut [0; 1024]).is_none());
    }
}
