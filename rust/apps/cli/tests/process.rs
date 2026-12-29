//! Public CLI acceptance tests. Only this test target links to the collector
//! and database. Each spawned CLI has an isolated preview home.

use coderim_contracts::{
    LocalUsage, Period, Profile, Provider, Snapshot, State, Timestamp, Tokens, write_snapshot,
};
use coderim_domain::periods::{Bounds, Period as LocalPeriod, Quality, Summary, WeekStart};
use coderim_ingest::{Platform, Source};
use coderim_storage::{Collector, Store};
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path, process::Command};
use unicode_width::UnicodeWidthStr;

const BINARY: &str = env!("CARGO_BIN_EXE_coderim-preview");
const CLOCK: i64 = 1_768_478_400_000;

fn command(root: &Path, profile: Profile) -> Command {
    let mut runner = Command::new(BINARY);
    runner
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("LOCALAPPDATA", root.join("local"))
        .env("APPDATA", root.join("roaming"))
        .env("CODEX_HOME", root.join("codex"))
        .env("CLAUDE_CONFIG_DIR", root.join("claude"))
        .env("CODERIM_DATA_DIR", root.join("stable"))
        .env("CODERIM_PREVIEW_DATA_DIR", root)
        .arg("--profile")
        .arg(if profile == Profile::Mac {
            "macos"
        } else {
            "windows"
        });
    runner
}

fn invoke(root: &Path, profile: Profile, args: &[&str], exit: i32) -> String {
    let result = command(root, profile).args(args).output().unwrap();
    assert_eq!(
        result.status.code(),
        Some(exit),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    if exit != 0 {
        assert!(result.stdout.is_empty());
        if profile == Profile::Mac {
            assert!(result.stderr.starts_with(b"coderim: "));
        }
        return String::from_utf8(result.stderr).unwrap();
    }
    assert!(result.stderr.is_empty());
    String::from_utf8(result.stdout).unwrap()
}

fn project(summary: &Summary) -> Snapshot {
    let totals = Period::ALL
        .into_iter()
        .zip(LocalPeriod::ALL)
        .map(|(external, internal)| {
            assert_eq!(external.as_str(), internal.key());
            let usage = summary.usage(internal);
            (
                external,
                Tokens {
                    input_tokens: usage.input,
                    cached_input_tokens: usage.cached,
                    output_tokens: usage.output,
                    cache_write_input_tokens: usage.cache_write,
                },
            )
        })
        .collect();
    let mut row = Provider::new("codex", true).unwrap();
    row.local_usage = Some(LocalUsage {
        state: match summary.quality {
            Quality::Exact => State::Ready,
            Quality::Partial => State::Partial,
            Quality::Unavailable => State::Unavailable,
        },
        periods_as_of: Timestamp::from_millisecond(summary.periods_as_of_ms).unwrap(),
        updated_at: summary
            .updated_ms
            .map(|ms| Timestamp::from_millisecond(ms).unwrap()),
        time_zone_identifier: "UTC".to_owned(),
        totals,
        history_complete: Some(!summary.has_evidence),
        stale: false,
    });
    Snapshot {
        generated_at: Timestamp::from_millisecond(CLOCK).unwrap(),
        providers: vec![row],
    }
}

fn transcript(ordinal: i64, input: i64, output: i64) -> String {
    let initial = ordinal == 1;
    let counts = |i, c, o| json!({"input_tokens":i,"cached_input_tokens":c,"output_tokens":o});
    json!({
        "type":"event_msg","ordinal":ordinal,"timestamp":format!("2026-01-15T11:59:0{ordinal}Z"),
        "payload":{"type":"token_count","info":{
            "total_token_usage":counts(input,400,output),
            "last_token_usage":if initial {counts(input,400,output)} else {counts(100,0,50)},
        }}
    })
    .to_string()
}

#[test]
fn log_sqlite_snapshot_and_offline_cli_preserve_totals_after_replay_and_append() {
    for profile in [Profile::Mac, Profile::Windows] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rollout.jsonl");
        let database = root.path().join("usage.sqlite");
        let snapshot_path = root.path().join("snapshot.json");
        fs::write(
            &path,
            format!(
                "{}\n{}\n",
                json!({"type":"session_meta","payload":{"id":"synthetic","model":"gpt-5.5"}}),
                transcript(1, 1000, 200)
            ),
        )
        .unwrap();
        let collector = Collector {
            lines_per_batch: 1,
            platform: match profile {
                Profile::Mac => Platform::Mac,
                Profile::Windows => Platform::Windows,
            },
            ..Collector::new(b"test-only-installation")
        };
        for (iteration, expected) in [1200, 1200, 1350].into_iter().enumerate() {
            if iteration == 2 {
                writeln!(
                    fs::OpenOptions::new().append(true).open(&path).unwrap(),
                    "{}",
                    transcript(2, 1100, 250)
                )
                .unwrap();
            }
            {
                let mut store = Store::open(&database, Source::Codex).unwrap();
                let scan = collector.collect(&mut store, &path, CLOCK).unwrap();
                assert_eq!(scan.changed, u64::from(iteration != 1));
                if iteration == 1 {
                    assert_eq!(scan.parsed_bytes, 0);
                }
                store.integrity_check().unwrap();
                let summary = store
                    .summary(Bounds::at(CLOCK, TimeZone::UTC, WeekStart::Monday).unwrap())
                    .unwrap();
                assert_eq!(summary.usage(LocalPeriod::Today).total(), expected);
                write_snapshot(&snapshot_path, &project(&summary), profile).unwrap();
            }
            // The process has no open DB connection or collector at this point.
            let saved = fs::read(&snapshot_path).unwrap();
            let data = invoke(
                root.path(),
                profile,
                &["tokens", "--provider", "codex", "--format", "json"],
                0,
            );
            let json: Value = serde_json::from_str(&data).unwrap();
            let tokens = &json["providers"][0]["localUsage"]["totals"]["today"];
            assert_eq!(tokens["totalTokens"], expected);
            assert_eq!(tokens["cachedInputTokens"], 400);
            assert_eq!(fs::read(&snapshot_path).unwrap(), saved);
        }
        fs::remove_file(&path).unwrap();
        fs::remove_file(&database).unwrap();
        assert!(invoke(root.path(), profile, &["tokens"], 0).contains("1,350 tokens"));
    }
}

#[test]
fn unavailable_arguments_aliases_and_override_path_follow_each_v1_contract() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let path = dir.join("snapshot.json");
    for profile in [Profile::Mac, Profile::Windows] {
        let (args, missing) = if profile == Profile::Mac {
            (64, 69)
        } else {
            (1, 1)
        };
        invoke(dir, profile, &["tokens"], missing);
        for flags in [
            ["--watch", "0"],
            ["--watch", "NaN"],
            ["--watch", "3601"],
            ["--period", "year"],
            ["--provider", "invalid"],
        ] {
            invoke(dir, profile, &flags, args);
        }
        assert_eq!(Path::new(invoke(dir, profile, &["path"], 0).trim()), path);
        fs::write(&path, b"invalid").unwrap();
        invoke(dir, profile, &["usage"], missing);
        fs::remove_file(&path).unwrap();
    }
    invoke(dir, Profile::Windows, &["providers"], 1);
    invoke(dir, Profile::Windows, &["--provider", "both"], 1);
    invoke(dir, Profile::Windows, &["--watch", "1.5"], 1);
    invoke(dir, Profile::Windows, &["version"], 0);
    invoke(dir, Profile::Mac, &["version"], 64);
    invoke(dir, Profile::Mac, &["--version"], 0);
    let mut row = Provider::new("gemini", false).unwrap();
    row.name = "Antigravity".to_owned();
    let snapshot = Snapshot {
        generated_at: Timestamp::now(),
        providers: vec![row],
    };
    write_snapshot(&path, &snapshot, Profile::Mac).unwrap();
    assert!(invoke(dir, Profile::Mac, &["--provider", "antigravity"], 0).contains("Antigravity"));
    invoke(dir, Profile::Mac, &[], 69);
    write_snapshot(&path, &snapshot, Profile::Windows).unwrap();
    invoke(dir, Profile::Windows, &["--provider", "gemini"], 1);
}

#[test]
fn doctor_classifies_without_interpolating_source_metadata_or_paths() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("snapshot.json");
    for profile in [Profile::Mac, Profile::Windows] {
        let check = |expected: &str| {
            let output = invoke(root.path(), profile, &["doctor", "--json"], 0);
            let report: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(report["status"], expected);
            assert!(!report["action"].as_str().unwrap().is_empty());
            let text = invoke(root.path(), profile, &["doctor"], 0);
            for private in [
                root.path().to_str().unwrap(),
                "private-title",
                "private-mail@example.invalid",
                "private-value",
                "codex",
            ] {
                assert!(!output.contains(private) && !text.contains(private));
            }
        };
        check("missing");
        fs::write(&file, br#"{"schemaVersion":99}"#).unwrap();
        check("incompatible");
        fs::write(&file, b"{broken").unwrap();
        check("invalid");
        let mut row = Provider::new("codex", true).unwrap();
        row.name = "private-title".to_owned();
        row.plan = Some("private-mail@example.invalid".into());
        row.limits.state = State::Ready;
        row.limits.message = Some("private-value".into());
        row.limits.updated_at = Some(Timestamp::now());
        let mut snapshot = Snapshot {
            generated_at: Timestamp::now(),
            providers: vec![row],
        };
        write_snapshot(&file, &snapshot, profile).unwrap();
        check("ok");
        snapshot.providers[0].limits.updated_at = Some(Timestamp::UNIX_EPOCH);
        write_snapshot(&file, &snapshot, profile).unwrap();
        check("stale");
        snapshot.providers[0].enabled = false;
        write_snapshot(&file, &snapshot, profile).unwrap();
        check("disabled");
        fs::remove_file(&file).unwrap();
    }
}

#[test]
fn absolute_quota_units_are_preserved_next_to_percentages_without_estimating_a_cap() {
    use coderim_contracts::Window;
    let now = Timestamp::now();
    let mut row = Provider::new("elevenlabs", true).unwrap();
    row.limits.state = State::Ready;
    row.limits.updated_at = Some(now);
    row.limits.windows = vec![
        Window {
            id: "characters".into(),
            name: "Subscription credits".into(),
            unit: Some("credits".into()),
            used_percent: Some(30.),
            used_count: Some(3000),
            remaining_count: Some(7000),
            ..Window::default()
        },
        Window {
            id: "requests".into(),
            name: "Requests".into(),
            unit: Some("requests".into()),
            used_count: Some(1),
            remaining_count: Some(0),
            display_value: Some("1 / 1 requests".into()),
            ..Window::default()
        },
        Window {
            id: "tokens".into(),
            name: "Local".into(),
            unit: Some("tokens".into()),
            used_count: Some(i64::MAX),
            ..Window::default()
        },
        Window {
            id: "balance".into(),
            name: "Balance".into(),
            unit: Some("EUR".into()),
            display_value: Some("12.3400 EUR".into()),
            used_percent: Some(12.5),
            ..Window::default()
        },
    ];
    let snapshot = Snapshot {
        generated_at: now,
        providers: vec![row],
    };
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        write_snapshot(&dir.path().join("snapshot.json"), &snapshot, profile).unwrap();
        let json = invoke(dir.path(), profile, &["limits", "--format", "json"], 0);
        let rows =
            &serde_json::from_str::<Value>(&json).unwrap()["providers"][0]["limits"]["windows"];
        assert_eq!(rows[0]["remainingCount"], 7000);
        assert_eq!(rows[0]["usedCount"], 3000);
        assert_eq!(rows[0]["usedPercent"], 30);
        assert_eq!(rows[2]["usedCount"], i64::MAX);
        assert_eq!(rows[3]["displayValue"], "12.3400 EUR");
        for width in [40, 60, 76, 96, 160] {
            let mut args = vec!["limits"];
            let size = width.to_string();
            if profile == Profile::Mac {
                args.extend(["--width", &size, "--no-color"]);
            }
            let text = invoke(dir.path(), profile, &args, 0);
            let unwrapped = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for caption in [
                "7,000 credits left",
                "3,000 credits used",
                "0 requests left",
                "1 request used",
                "Limit 1 request",
                "9,223,372,036,854,775,807 tokens used",
                "12.3400 EUR",
            ] {
                assert!(unwrapped.contains(caption), "{text}");
            }
            assert!(!text.contains("10,000"));
            if profile == Profile::Windows {
                assert!(text.contains("30% used · 70% left"));
                break;
            }
            assert!(text.lines().all(|line| line.width() <= width), "{text}");
            assert!(text.contains("70.0% left"));
        }
    }
}

#[test]
fn mac_width_unicode_history_and_untrusted_terminal_controls() {
    let root = tempfile::tempdir().unwrap();
    let now = Timestamp::now();
    let mut provider = Provider::new("codex", true).unwrap();
    provider.name = "코드림 🧪\x1b[31m".repeat(8);
    provider.limits.windows.push(coderim_contracts::Window {
        id: "balance".into(),
        name: "남은 금액".into(),
        display_value: Some("한도 🧪 日本語 € 30,000 ".repeat(5)),
        ..Default::default()
    });
    provider.history = Some(coderim_contracts::History {
        updated_at: now,
        state: State::Ready,
        total_tokens: 120,
        cost_is_partial: true,
        estimated_cost_usd: Some(2.5),
        time_zone_identifier: "UTC".into(),
        days: vec![coderim_contracts::HistoryDay {
            date: now,
            tokens: 120,
            ..Default::default()
        }],
    });
    let snapshot = Snapshot {
        generated_at: now,
        providers: vec![provider],
    };
    write_snapshot(&root.path().join("snapshot.json"), &snapshot, Profile::Mac).unwrap();
    for width in [40, 60, 76, 96, 160] {
        let text = invoke(
            root.path(),
            Profile::Mac,
            &["--width", &width.to_string(), "--no-color"],
            0,
        );
        assert!(text.lines().all(|line| line.width() <= width), "{text}");
        assert!(!text.contains('\x1b'));
        assert!(text.contains("█") && text.contains("$2.50"));
    }
    let styled = invoke(root.path(), Profile::Mac, &["--color", "always"], 0);
    assert!(!styled.contains("\x1b[31m"));
}
