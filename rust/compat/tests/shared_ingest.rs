//! Run both input contracts on every host. Native execution of the binaries
//! is a separate validation and cannot be inferred from these tests.

use coderim_compat::{CLAUDE, CODEX, INVENTORY, NORMALIZATION, PAIRING, REFERENCE_TIME};
use coderim_domain::{Usage, UsageEvent};
use coderim_ingest::{
    Checkpoint, Context, NormalizationState, Observation, Platform, Source, merge_claude,
    normalize, parse_codex_token, read_batch_for,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const PLATFORMS: [Platform; 2] = [Platform::Mac, Platform::Windows];

#[test]
fn baseline_has_62_named_cases_and_pairing_envelope() {
    let mut names = BTreeSet::new();
    for (suite, input, count) in INVENTORY {
        let rows: Vec<Value> = serde_json::from_str(input).unwrap();
        assert_eq!(rows.len(), count, "{suite}");
        for row in rows {
            let name = row["name"].as_str().unwrap();
            assert!(
                !name.is_empty() && names.insert((suite, name.to_string())),
                "{suite} {name}"
            );
        }
    }
    assert_eq!(names.len(), 62);
    let lines: Vec<_> = PAIRING.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "CODERIM-PAIR-1");
    assert_eq!(lines[1], "https://relay.example.com");
    assert!(lines[2..].iter().all(|v| {
        v.len() == 43
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }));
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectedUsage {
    input_tokens: i64,
    cached_input_tokens: i64,
    cache_write_input_tokens: Option<i64>,
    output_tokens: i64,
}

impl From<ExpectedUsage> for Usage {
    fn from(value: ExpectedUsage) -> Self {
        Self {
            input: value.input_tokens,
            cached: value.cached_input_tokens,
            cache_write: value.cache_write_input_tokens,
            output: value.output_tokens,
        }
    }
}

#[derive(Deserialize)]
struct Sequence {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    occurred_at: i64,
    last_usage: Option<ExpectedUsage>,
    cumulative_usage: Option<ExpectedUsage>,
    expected: ExpectedState,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectedState {
    delta: Option<ExpectedUsage>,
    windows_delta: Option<ExpectedUsage>,
    windows_repaired: bool,
    cumulative_high_water_mark: Option<ExpectedUsage>,
    last_observed_at: Option<i64>,
    quality: String,
    diagnostic: Option<String>,
}

#[test]
fn normalization_13_sequences_and_every_intermediate_watermark() {
    let cases: Vec<Sequence> = serde_json::from_str(NORMALIZATION).unwrap();
    assert_eq!(cases.len(), 13);
    for case in cases {
        assert!(!case.steps.is_empty());
        for platform in PLATFORMS {
            let mut state = NormalizationState::default();
            for (index, step) in case.steps.iter().enumerate() {
                let label = format!("{} {platform:?} step {index}", case.name);
                let sample = Observation {
                    occurred_ms: step.occurred_at * 1000,
                    last: step.last_usage.map(Into::into),
                    cumulative: step.cumulative_usage.map(Into::into),
                    ..Default::default()
                };
                let result = normalize(&mut state, &sample, platform);
                let expect = &step.expected;
                let delta = match platform {
                    Platform::Mac => expect.delta,
                    Platform::Windows => expect.windows_delta.or(expect.delta),
                };
                assert_eq!(result.delta, delta.map(Into::into), "{label}");
                assert_eq!(result.diagnostic, expect.diagnostic.as_deref(), "{label}");
                if platform == Platform::Windows {
                    assert_eq!(result.repaired, expect.windows_repaired, "{label}");
                }
                assert_eq!(
                    state.high_water,
                    expect.cumulative_high_water_mark.map(Into::into),
                    "{label}"
                );
                assert_eq!(
                    state.last_observed_ms,
                    expect.last_observed_at.map(|s| s * 1000),
                    "{label}"
                );
                assert_eq!(
                    if state.partial { "partial" } else { "exact" },
                    expect.quality,
                    "{label}"
                );
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenCase {
    name: String,
    line: String,
    expected: ParseResult,
    windows_expected: Option<ParseResult>,
}

#[derive(Deserialize)]
struct ParseResult {
    kind: String,
    diagnostic: Option<String>,
    token: Option<Token>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Token {
    occurred_at: f64,
    ordinal: Option<i64>,
    last_usage: Option<ExpectedUsage>,
    cumulative_usage: Option<ExpectedUsage>,
}

#[test]
fn codex_parser_20_cases_including_both_platform_exceptions() {
    let cases: Vec<TokenCase> = serde_json::from_str(CODEX).unwrap();
    assert_eq!(cases.len(), 20);
    for case in cases {
        for platform in PLATFORMS {
            let label = format!("{} {platform:?}", case.name);
            let result = parse_codex_token(case.line.as_bytes(), platform);
            let expect = match platform {
                Platform::Mac => &case.expected,
                Platform::Windows => case.windows_expected.as_ref().unwrap_or(&case.expected),
            };
            let kind = match result {
                Err(_) => "malformed",
                Ok(None) => "ignored",
                Ok(Some(_)) => "token",
            };
            assert_eq!(kind, expect.kind, "{label}");
            assert_eq!(result.err(), expect.diagnostic.as_deref(), "{label}");
            let observation = expect.token.as_ref().map(|token| Observation {
                occurred_ms: (token.occurred_at * 1000.0).round() as i64,
                sub_ms_ns: 0,
                ordinal: token.ordinal,
                last: token.last_usage.map(Into::into),
                cumulative: token.cumulative_usage.map(Into::into),
            });
            assert_eq!(result.ok().flatten(), observation, "{label}");
        }
    }
}

#[derive(Deserialize)]
struct ClaudeCase {
    name: String,
    files: Vec<Transcript>,
    expected: ClaudeTotals,
}

#[derive(Deserialize)]
struct Transcript {
    name: String,
    lines: Vec<String>,
}

#[derive(Deserialize)]
struct ClaudeTotals {
    #[serde(flatten)]
    usage: ExpectedUsage,
    events: usize,
    sessions: usize,
    children: usize,
    projects: Option<Vec<String>>,
}

fn project_files(case: &ClaudeCase, platform: Platform, batch_limit: usize) -> Vec<UsageEvent> {
    let mut all = BTreeMap::new();
    for file in &case.files {
        let input = file.lines.join("\n") + "\n";
        let context = Context {
            source: Source::Claude,
            filename: &file.name,
            project_key: b"synthetic-compat-installation",
            cutoff_ms: None,
            now_ms: REFERENCE_TIME
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond(),
        };
        let mut checkpoint = Checkpoint::default();
        while checkpoint.offset < input.len() as u64 {
            let mut reader = &input.as_bytes()[checkpoint.offset as usize..];
            let batch =
                read_batch_for(&mut reader, &checkpoint, &context, batch_limit, platform).unwrap();
            let serialized = serde_json::to_string(&batch).unwrap();
            for prohibited in [
                "PRIVATE-CONTENT",
                "/example/",
                "synthetic-compat-installation",
                "session-1",
                "msg-1",
            ] {
                assert!(
                    !serialized.contains(prohibited),
                    "unprojected field in {}",
                    case.name
                );
            }
            assert!(!batch.incomplete && batch.checkpoint.offset > checkpoint.offset);
            // Persist and restore the exact checkpoint projection on every batch.
            checkpoint =
                serde_json::from_str(&serde_json::to_string(&batch.checkpoint).unwrap()).unwrap();
            for event in batch.events {
                all.entry(event.id.clone())
                    .and_modify(|first| {
                        merge_claude(first, &event);
                    })
                    .or_insert(event);
            }
        }
    }
    all.into_values().collect()
}

#[test]
fn claude_10_scenarios_with_streaming_copies_and_child_ownership() {
    let cases: Vec<ClaudeCase> = serde_json::from_str(CLAUDE).unwrap();
    assert_eq!(cases.len(), 10);
    for case in cases {
        for platform in PLATFORMS {
            let label = format!("{} {platform:?}", case.name);
            let events = project_files(&case, platform, 256);
            assert_eq!(events, project_files(&case, platform, 1), "{label}");
            let usage = events
                .iter()
                .fold(Usage::ZERO, |acc, event| acc.saturated_sum(event.usage));
            let sessions: BTreeSet<_> = events
                .iter()
                .filter_map(|e| e.session_id.as_ref())
                .collect();
            let children: BTreeSet<_> = events
                .iter()
                .filter(|e| e.parent_id.is_some())
                .filter_map(|e| e.session_id.as_ref())
                .collect();
            assert_eq!(usage, Usage::from(case.expected.usage), "{label}");
            assert_eq!(events.len(), case.expected.events, "{label}");
            assert_eq!(sessions.len(), case.expected.sessions, "{label}");
            assert_eq!(children.len(), case.expected.children, "{label}");
            if let Some(expected) = &case.expected.projects {
                let projects: BTreeSet<_> = events
                    .iter()
                    .filter_map(|e| e.project_name.clone())
                    .collect();
                assert_eq!(
                    projects.into_iter().collect::<Vec<_>>(),
                    *expected,
                    "{label}"
                );
            }
            if case.name == "copied-history-keeps-earliest-time" {
                let at = "2026-08-31T02:00:00Z".parse::<jiff::Timestamp>().unwrap();
                assert_eq!(events[0].occurred_ms, at.as_millisecond(), "{label}");
            }
        }
    }
}
