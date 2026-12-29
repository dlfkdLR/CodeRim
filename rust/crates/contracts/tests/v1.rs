use coderim_contracts::{
    Error, Period, Profile, Snapshot, State, Timestamp, Tokens, View, catalog, read_snapshot,
    write_once, write_snapshot,
};
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs};

const MAC: &[u8] = include_bytes!("../../../compat/baseline/macos/snapshot.json");
const WIN: &[u8] = include_bytes!("../../../compat/baseline/windows/snapshot.json");
const MAC_CLI: &[u8] = include_bytes!("../../../compat/baseline/macos/cli.json");
const WIN_CLI: &[u8] = include_bytes!("../../../compat/baseline/windows/usage-today.json");
const CLOCK: &str = "2026-01-15T12:00:00Z";

fn stamp(offset_ms: i64) -> Timestamp {
    Timestamp::from_millisecond(CLOCK.parse::<Timestamp>().unwrap().as_millisecond() + offset_ms)
        .unwrap()
}

fn parse(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn catalog_matches_the_70_native_ids_and_display_names_in_order() {
    let windows: Vec<coderim_contracts::Descriptor> = serde_json::from_str(include_str!(
        "../../../../Windows/src/CodeRim.Core/Resources/providers.json"
    ))
    .unwrap();
    let identity = |row: &coderim_contracts::Descriptor| (row.id.clone(), row.name.clone());
    assert!(
        catalog()
            .iter()
            .map(identity)
            .eq(windows.iter().map(identity))
    );
    assert_eq!(catalog().len(), 70);
    assert_eq!(
        catalog()
            .iter()
            .map(|row| &row.id)
            .collect::<BTreeSet<_>>()
            .len(),
        70
    );
    let mac = include_str!("../../../../Sources/CodeRimShared/CompanionProviderID.swift");
    let (enum_ids, names) = mac.split_once("public var name:").unwrap();
    let ids: Vec<_> = enum_ids
        .lines()
        .filter_map(|line| line.trim().strip_prefix("case "))
        .flat_map(|line| line.split(", "))
        .map(|item| item.rsplit(" = ").next().unwrap().trim_matches('"'))
        .collect();
    let labels: Vec<_> = names
        .split("public var symbol:")
        .next()
        .unwrap()
        .lines()
        .filter_map(|line| {
            line.split_once(": \"")
                .map(|(_, name)| name.trim_end_matches('"'))
        })
        .collect();
    assert_eq!(
        ids,
        catalog()
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        labels,
        catalog()
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn website_preserves_the_desktop_ids_even_when_the_product_label_differs() {
    let assets =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../website/assets/providers");
    let source = include_str!("../../../../website/providers.js");
    let entries: Vec<Value> = serde_json::from_str(
        source
            .split_once("window.CODERIM_PROVIDERS = ")
            .unwrap()
            .1
            .trim()
            .strip_suffix(';')
            .unwrap(),
    )
    .unwrap();
    assert_eq!(entries.len(), catalog().len());
    let mut seen = BTreeSet::new();
    for row in &entries {
        let id = row["id"].as_str().unwrap();
        assert!(seen.insert(id), "duplicate website ID {id}");
        let desktop = coderim_contracts::provider(id).unwrap();
        let name = match id {
            "gemini" => "Antigravity",
            "gemini-cli" => "Gemini CLI",
            "opencode" => "OpenCode Go",
            "opencode-zen" => "OpenCode Zen",
            _ => desktop.name.as_str(),
        };
        assert_eq!(row["name"], name, "{id}");
        if let Some(icon) = row["icon"].as_str() {
            assert!(assets.join(icon).is_file(), "{id} website icon");
        }
    }
}

#[test]
fn golden_v1_reproduces_mac_and_windows_cli_and_omits_private_cache() {
    for (profile, original, cli) in [
        (Profile::Mac, MAC, MAC_CLI),
        (Profile::Windows, WIN, WIN_CLI),
    ] {
        let source = Snapshot::decode(original, profile).unwrap();
        let public = source.encode(profile, false).unwrap();
        let text = std::str::from_utf8(&public).unwrap();
        for private in [
            "accountScope",
            "cachedLimits",
            "fixture-scope",
            "fixture@example.invalid",
            "rate-limit-reset-credits",
        ] {
            assert!(!text.contains(private), "{private}");
        }
        assert_eq!(source, Snapshot::decode(&public, profile).unwrap());
        let aged = source.evaluated(profile, stamp(10 * 86_400_000), &TimeZone::UTC);
        let data = aged
            .cli_json(profile, View::Usage, Period::Today, false)
            .unwrap();
        assert_eq!(parse(&data), parse(cli), "{profile:?}");
    }
}

#[test]
fn command_and_period_narrow_only_windows_json() {
    for (profile, input, scope) in [
        (Profile::Mac, MAC, "this-mac"),
        (Profile::Windows, WIN, "this-pc"),
    ] {
        let snapshot = Snapshot::decode(input, profile).unwrap();
        let query = parse(
            &snapshot
                .cli_json(profile, View::Tokens, Period::Week, false)
                .unwrap(),
        );
        let provider = &query["providers"][0];
        assert_eq!(provider["localUsage"]["scope"], scope);
        let totals = provider["localUsage"]["totals"].as_object().unwrap();
        assert!(totals.contains_key("week"));
        match profile {
            Profile::Mac => {
                assert_eq!(totals.len(), 4);
                assert!(provider["limits"].is_object());
                assert!(query.get("command").is_none());
            }
            Profile::Windows => {
                assert_eq!(totals.len(), 1);
                assert!(provider["limits"].is_null());
                assert_eq!(query["command"], "tokens");
                assert_eq!(query["period"], "week");
            }
        }
    }
}

#[test]
fn stale_source_clocks_preserve_distinct_reset_and_partial_policies() {
    let mut mac = Snapshot::decode(MAC, Profile::Mac).unwrap();
    mac.generated_at = stamp(12345);
    let at = |value: &Snapshot, profile, seconds: i64| {
        value
            .clone()
            .evaluated(profile, stamp(seconds * 1000), &TimeZone::UTC)
            .providers
            .remove(0)
    };
    mac.providers[0].limits.updated_at = Some(stamp(0));
    mac.providers[0].local_usage.as_mut().unwrap().updated_at = Some(stamp(0));
    assert_eq!(at(&mac, Profile::Mac, 300).limits.state, State::Ready);
    assert_eq!(at(&mac, Profile::Mac, 301).limits.state, State::Stale);
    assert_eq!(at(&mac, Profile::Mac, -60).limits.state, State::Ready);
    assert_eq!(at(&mac, Profile::Mac, -61).limits.state, State::Stale);
    assert_eq!(
        at(&mac, Profile::Mac, 301).local_usage.unwrap().state,
        State::Stale
    );
    mac.providers[0].limits.state = State::Partial;
    mac.providers[0].limits.updated_at = None;
    assert_eq!(at(&mac, Profile::Mac, 0).limits.state, State::Partial);
    mac.providers[0].limits.windows[0].resets_at = Some(stamp(0));
    assert_eq!(at(&mac, Profile::Mac, 0).limits.state, State::Stale);
    mac.providers[0].limits.state = State::NeedsAuth;
    assert_eq!(at(&mac, Profile::Mac, 0).limits.state, State::NeedsAuth);

    let mut windows = Snapshot::decode(WIN, Profile::Windows).unwrap();
    let row = &mut windows.providers[0];
    row.limits.updated_at = Some(stamp(0));
    row.limits.windows[0].resets_at = Some(stamp(-1));
    let local = row.local_usage.as_mut().unwrap();
    local.state = State::Partial;
    assert_eq!(
        at(&windows, Profile::Windows, 299).limits.state,
        State::Ready
    );
    assert_eq!(
        at(&windows, Profile::Windows, 300).limits.state,
        State::Stale
    );
    let older = at(&windows, Profile::Windows, 301).local_usage.unwrap();
    assert!(older.stale);
    assert_eq!(older.state, State::Partial);
    windows.providers[0].id = "claude".to_owned();
    assert_eq!(at(&windows, Profile::Windows, 1).limits.state, State::Stale);
    windows.providers[0].limits.windows[0].resets_at = None;
    assert_eq!(
        at(&windows, Profile::Windows, 900).limits.state,
        State::Ready
    );
    assert_eq!(
        at(&windows, Profile::Windows, 901).limits.state,
        State::Stale
    );
}

#[test]
fn mac_history_validates_cost_order_and_local_calendar() {
    let mut value = parse(MAC);
    let history = json!({
        "scope":"this-mac","state":"ready","updatedAt":CLOCK,"timeZoneIdentifier":"UTC",
        "days":[{"date":"2026-01-14T00:00:00Z","tokens":50,"costIsPartial":true},
            {"date":"2026-01-15T00:00:00Z","tokens":100,"estimatedCostUSD":0.30,"costIsPartial":false}],
        "totalTokens":150,"estimatedCostUSD":0.30,"costIsPartial":true,
    });
    value["providers"][0]["history"] = history.clone();
    let decode =
        |value: &Value| Snapshot::decode(&serde_json::to_vec(value).unwrap(), Profile::Mac);
    let snapshot = decode(&value).unwrap();
    assert_eq!(
        parse(&snapshot.encode(Profile::Mac, false).unwrap())["providers"][0]["history"],
        history
    );
    let aged = snapshot.evaluated(
        Profile::Mac,
        stamp(0),
        &TimeZone::get("Asia/Seoul").unwrap(),
    );
    assert_eq!(
        aged.providers[0].history.as_ref().unwrap().state,
        State::Stale
    );
    assert_eq!(
        aged.providers[0].local_usage.as_ref().unwrap().state,
        State::Stale
    );
    assert_eq!(aged.providers[0].limits.state, State::Ready);
    value["providers"][0]["history"]["days"][0]["estimatedCostUSD"] = json!(-1);
    assert_eq!(decode(&value), Err(Error::Invalid));
    value["providers"][0]["history"]["days"][0] = history["days"][1].clone();
    assert_eq!(decode(&value), Err(Error::Invalid));
}

#[test]
fn windows_bom_legacy_inputs_and_invalid_private_data() {
    for mut bytes in [vec![0xef, 0xbb, 0xbf], vec![0xff, 0xfe], vec![0xfe, 0xff]] {
        if bytes.len() == 3 {
            bytes.extend(WIN);
        } else {
            let little = bytes[0] == 0xff;
            for unit in std::str::from_utf8(WIN).unwrap().encode_utf16() {
                bytes.extend(if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
        }
        assert_eq!(
            Snapshot::decode(&bytes, Profile::Windows),
            Snapshot::decode(WIN, Profile::Windows)
        );
    }
    let mut value = parse(WIN);
    value["providers"][0]["cachedLimits"]["id"] = json!("claude");
    assert_eq!(
        Snapshot::decode(&serde_json::to_vec(&value).unwrap(), Profile::Windows),
        Err(Error::Invalid)
    );
    value = parse(WIN);
    value["providers"][0]["limits"]["account"]["region"] = json!("unsupported");
    assert_eq!(
        Snapshot::decode(&serde_json::to_vec(&value).unwrap(), Profile::Windows),
        Err(Error::Invalid)
    );
    value = parse(WIN);
    value["providers"][0]["limits"]["costUsage"] = json!({
        "currency":"USD","historyDays":1,"historyLabel":"Daily",
        "entries":[{"date":"2026-01-15","cost":1.0,"estimatedCost":2.0}]
    });
    assert_eq!(
        Snapshot::decode(&serde_json::to_vec(&value).unwrap(), Profile::Windows),
        Err(Error::Invalid)
    );
}

#[test]
fn derived_totals_are_recomputed_and_oversized_counts_saturate() {
    let tokens = Tokens {
        input_tokens: i64::MAX,
        cached_input_tokens: 1,
        output_tokens: 99,
        cache_write_input_tokens: None,
    };
    assert!(tokens.valid());
    assert_eq!(tokens.total(), i64::MAX);
    let mut value = parse(MAC);
    value["providers"][0]["localUsage"]["totals"]["today"]["totalTokens"] = json!(9);
    let snapshot = Snapshot::decode(&serde_json::to_vec(&value).unwrap(), Profile::Mac).unwrap();
    let restored = parse(&snapshot.encode(Profile::Mac, false).unwrap());
    assert_eq!(
        restored["providers"][0]["localUsage"]["totals"]["today"]["totalTokens"],
        1200
    );
}

#[test]
fn atomic_publish_rejects_invalid_successor_and_keeps_prior_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("private/snapshot.json");
    let mut snapshot = Snapshot::decode(MAC, Profile::Mac).unwrap();
    assert_eq!(read_snapshot(&path, Profile::Mac), Err(Error::Missing));
    write_snapshot(&path, &snapshot, Profile::Mac).unwrap();
    assert!(!write_once(&path, b"replace").unwrap());
    let original = fs::read(&path).unwrap();
    snapshot.providers.push(snapshot.providers[0].clone());
    assert_eq!(
        write_snapshot(&path, &snapshot, Profile::Mac),
        Err(Error::Invalid)
    );
    assert_eq!(original, fs::read(&path).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let link = root.path().join("shortcut");
        symlink(&path, &link).unwrap();
        assert_eq!(read_snapshot(&link, Profile::Mac), Err(Error::Invalid));
        snapshot.providers.pop();
        assert_eq!(
            write_snapshot(&link, &snapshot, Profile::Mac),
            Err(Error::Write)
        );
        let folder = root.path().join("linked-folder");
        symlink(path.parent().unwrap(), &folder).unwrap();
        assert_eq!(
            write_snapshot(&folder.join("snapshot.json"), &snapshot, Profile::Mac),
            Err(Error::Write)
        );
        assert_eq!(original, fs::read(&path).unwrap());
    }
}

#[test]
fn concurrent_replacements_never_expose_partial_json() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("snapshot.json");
    let initial = Snapshot::decode(MAC, Profile::Mac).unwrap();
    write_snapshot(&path, &initial, Profile::Mac).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut candidate = initial.clone();
            for i in 1..=20 {
                candidate.generated_at = stamp(i * 1000);
                candidate.providers[0].name = i.to_string();
                write_snapshot(&path, &candidate, Profile::Mac).unwrap();
            }
        });
        for _ in 0..100 {
            let reading = read_snapshot(&path, Profile::Mac).unwrap();
            if reading != initial {
                let serial = reading.providers[0].name.parse::<i64>().unwrap();
                assert_eq!(reading.generated_at, stamp(serial * 1000));
            }
        }
    });
}

#[test]
fn all_registrations_link_localized_guides_icons_units_and_billing_policy() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut groups = std::collections::BTreeMap::new();
    for row in catalog() {
        *groups.entry(row.group.as_str()).or_insert(0) += 1;
        assert_eq!(
            row.paid,
            matches!(row.id.as_str(), "azureopenai" | "bedrock" | "doubao")
        );
        assert!(!row.guide.trim().is_empty() && !row.guide_ko.trim().is_empty());
        assert!(!row.units.is_empty());
        assert_eq!(
            row.fields.len(),
            row.fields.iter().collect::<BTreeSet<_>>().len()
        );
        for key in &row.fields {
            assert!(key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
        }
        assert!(
            repository
                .join("Windows/src/CodeRim.Windows/Assets/ProviderLogos")
                .join(&row.logo)
                .is_file()
        );
        for root in ["docs/providers", "docs/ko/providers"] {
            assert!(
                repository
                    .join(root)
                    .join(format!("{}.md", row.id))
                    .is_file()
            );
        }
    }
    assert_eq!(
        groups.into_iter().collect::<Vec<_>>(),
        [
            ("A", 2),
            ("B", 9),
            ("C", 22),
            ("D", 12),
            ("E", 21),
            ("F", 4)
        ]
    );
}
