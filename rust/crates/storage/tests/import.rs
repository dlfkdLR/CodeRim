use coderim_domain::{
    Usage,
    periods::{Bounds, Quality, WeekStart},
};
use coderim_ingest::{MAX_LINE_BYTES, Platform, Source};
use coderim_storage::{
    Collector, Dimension, Error, Progress, Query, Store, discover, discover_while, has_session_log,
};
use jiff::tz::TimeZone;
use std::{fs, io::Write, path::Path, process::Command};

const NOW: i64 = 1_768_478_400_000;
const METADATA: &str = "{\"type\":\"session_meta\",\"payload\":{\"id\":\"id1\",\"model\":\"gpt-5.5\",\"cwd\":\"/private/Orion\"}}\n";
const FIRST: &str = "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-15T11:00:00Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"output_tokens\":200},\"total_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"output_tokens\":200}}}}\n";
const NEXT: &str = "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-15T11:30:00Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":100,\"cached_input_tokens\":0,\"output_tokens\":50},\"total_token_usage\":{\"input_tokens\":1100,\"cached_input_tokens\":400,\"output_tokens\":250}}}}\n";
const COLLECT: Collector<'static> = Collector {
    project_key: b"test",
    platform: Platform::Mac,
    lines_per_batch: 2,
};
fn bounds() -> Bounds {
    Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap()
}
fn append(file: &Path, bytes: &[u8]) {
    fs::OpenOptions::new()
        .append(true)
        .open(file)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}
fn usage(db: &Store) -> Usage {
    db.summary(bounds()).unwrap().totals[3]
}
fn db(folder: &Path) -> Store {
    Store::open(&folder.join("usage.db"), Source::Codex).unwrap()
}

#[test]
fn replay_append_partial_and_fresh_process() {
    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("session.jsonl");
    let mut store = db(temp.path());
    fs::write(&log, format!("{METADATA}{FIRST}")).unwrap();
    assert_eq!(COLLECT.collect(&mut store, &log, NOW).unwrap().changed, 1);
    assert_eq!(
        usage(&store),
        Usage {
            input: 1000,
            cached: 400,
            cache_write: None,
            output: 200
        }
    );
    assert_eq!(usage(&store).total(), 1200);
    let replay = COLLECT.collect(&mut store, &log, NOW).unwrap();
    assert_eq!(
        (replay.changed, replay.parsed_bytes, replay.verified_bytes),
        (0, 0, 0)
    );
    append(&log, &NEXT.as_bytes()[..99]);
    assert!(COLLECT.collect(&mut store, &log, NOW).unwrap().incomplete);
    assert_eq!(usage(&store).total(), 1200);
    drop(store);
    append(&log, &NEXT.as_bytes()[99..]);
    let mut store = db(temp.path());
    let added = COLLECT.collect(&mut store, &log, NOW).unwrap();
    assert_eq!(added.parsed_bytes, NEXT.len() as u64);
    assert_eq!(
        store.summary(bounds()).unwrap().totals.map(Usage::total),
        [1350; 4]
    );
    let copy = temp.path().join("copy.jsonl");
    fs::copy(&log, &copy).unwrap();
    assert_eq!(COLLECT.collect(&mut store, &copy, NOW).unwrap().changed, 0);
    fs::write(&log, METADATA).unwrap();
    assert!(COLLECT.collect(&mut store, &log, NOW).unwrap().replaced);
    assert_eq!(usage(&store).total(), 1350);
    assert_eq!(store.event_count().unwrap(), 2);
    drop(store);
    let raw = fs::read(temp.path().join("usage.db")).unwrap();
    for content in ["session.jsonl", "/private/Orion", "last_token_usage"] {
        assert!(!raw.windows(content.len()).any(|b| b == content.as_bytes()));
    }
}

#[test]
fn changed_during_commit_rolls_back_then_accepts_same_inode_rewrite() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.jsonl");
    let mut store = db(temp.path());
    fs::write(&path, format!("{METADATA}{FIRST}")).unwrap();
    let result = COLLECT.collect_with(&mut store, &path, NOW, |phase| {
        if phase == Progress::Staged {
            append(&path, NEXT.as_bytes())
        }
        Ok(())
    });
    assert!(matches!(result, Err(Error::SourceChanged)));
    assert_eq!(store.event_count().unwrap(), 0);
    assert_eq!(store.version().unwrap().revision, 0);
    COLLECT.collect(&mut store, &path, NOW).unwrap();
    let mut new = format!("{METADATA}{FIRST}{NEXT}")
        .replace("11:00", "10:00")
        .replace("1000", "2000");
    new.push_str(&" ".repeat(5000));
    fs::write(&path, &new).unwrap();
    let result = COLLECT.collect(&mut store, &path, NOW).unwrap();
    assert!(result.replaced);
    assert_eq!(store.event_count().unwrap(), 3);
    assert_eq!(usage(&store).total(), 3550);
}

#[test]
fn deletion_excludes_stale_batches_and_removed_records() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.jsonl");
    let mut store = db(temp.path());
    let mut other = db(temp.path());
    fs::write(&path, format!("{METADATA}{FIRST}{NEXT}")).unwrap();
    let result = COLLECT.collect_with(&mut store, &path, NOW, |phase| {
        if phase == Progress::BeforeCommit {
            other.clear(NOW - 2_000_000)?;
        }
        Ok(())
    });
    assert!(matches!(result, Err(Error::Conflict)));
    COLLECT.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(usage(&store).total(), 150);
    let prior = store.analyze(&Query::all(NOW)).unwrap();
    let version = store.clear(NOW).unwrap();
    assert_ne!(prior.version, version);
    store.invalidate_checkpoints().unwrap();
    let copy = temp.path().join("renamed.jsonl");
    fs::copy(&path, &copy).unwrap();
    COLLECT.collect(&mut store, &copy, NOW).unwrap();
    assert!(store.analyze(&Query::all(NOW)).unwrap().groups.is_empty());
    assert!(path.exists());
}

#[test]
fn abrupt_exit_reopens_before_and_after_commit() {
    // Invoke the same test executable as a crash worker. exit() bypasses
    // Rust destructors, so the SQLite transaction is not explicitly unwound.
    if let Some(directory) = std::env::var_os("CODERIM_CRASH_TEST_DIRECTORY") {
        let root = Path::new(&directory);
        let mut store = db(root);
        let after = std::env::var("CODERIM_CRASH_POINT").unwrap() == "after";
        COLLECT
            .collect_with(&mut store, &root.join("input.jsonl"), NOW, |stage| {
                if (after && stage == Progress::AfterCommit)
                    || (!after && stage == Progress::Staged)
                {
                    std::process::exit(73)
                }
                Ok(())
            })
            .unwrap();
        panic!("worker missed stop point");
    }
    for step in ["before", "after"] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("input.jsonl");
        fs::write(&path, format!("{METADATA}{FIRST}{NEXT}")).unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "abrupt_exit_reopens_before_and_after_commit"])
            .env("CODERIM_CRASH_TEST_DIRECTORY", temp.path())
            .env("CODERIM_CRASH_POINT", step)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(73),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let mut store = db(temp.path());
        store.integrity_check().unwrap();
        assert_eq!(store.event_count().unwrap(), u64::from(step == "after"));
        let recovery = COLLECT.collect(&mut store, &path, NOW).unwrap();
        assert_eq!(recovery.changed, if step == "after" { 1 } else { 2 });
        assert_eq!(usage(&store).total(), 1350);
    }
}

#[test]
fn oversized_content_cannot_turn_its_tail_into_an_event() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.jsonl");
    fs::write(&path, vec![b'a'; MAX_LINE_BYTES + 1]).unwrap();
    let mut store = db(temp.path());
    let scan = COLLECT.collect(&mut store, &path, NOW).unwrap();
    assert!(scan.incomplete);
    assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Partial);
    append(&path, FIRST.as_bytes());
    COLLECT.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(store.event_count().unwrap(), 0);
    append(&path, format!("{METADATA}{FIRST}").as_bytes());
    COLLECT.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(usage(&store).total(), 1200);
}

#[test]
fn swift_reference_both_sources_and_analytics() {
    for (source, expected) in [
        (Source::Codex, [1200, 1255, 1365, 1577]),
        (Source::Claude, [189, 324, 324, 324]),
    ] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../compat/baseline/macos/inputs")
            .join(source.as_str());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("data.sqlite");
        let mut store = Store::open(&path, source).unwrap();
        store.clear(1_766_188_800_000).unwrap();
        let key: Vec<u8> = (0..32).collect();
        let collector = Collector {
            project_key: &key,
            platform: Platform::Mac,
            lines_per_batch: 1,
        };
        let files = discover(&root).unwrap();
        for file in files.iter().rev() {
            collector.collect(&mut store, file, NOW).unwrap();
        }
        assert_eq!(
            store.summary(bounds()).unwrap().totals.map(Usage::total),
            expected
        );
        drop(store);
        let reader = Store::read_only(&path, source).unwrap();
        assert!(
            Store::open(
                &path,
                if source == Source::Codex {
                    Source::Claude
                } else {
                    Source::Codex
                }
            )
            .is_err()
        );
        let all = reader.analyze(&Query::all(NOW)).unwrap();
        if source == Source::Codex {
            assert_eq!(all.images, 1);
            assert_eq!(all.cost.excluded_tokens, 212);
            let orion = reader
                .analyze(&Query {
                    dimension: Dimension::Project,
                    search: "ORiOn",
                    ..Query::all(NOW)
                })
                .unwrap();
            assert_eq!(orion.usage.total(), 1365);
            assert_eq!(orion.groups[0].label, "Orion");
            assert!(orion.cost.excluded_models.is_empty());
        } else {
            assert_eq!(all.usage.cache_write, Some(45));
            assert_eq!(reader.event_count().unwrap(), 2);
            let mut children = 0;
            reader
                .visit_events(|e| {
                    children += i32::from(e.parent_id.is_some());
                    Ok(())
                })
                .unwrap();
            assert_eq!(children, 1);
        }
    }
}

#[cfg(unix)]
#[test]
fn skips_symbolic_links() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real.jsonl");
    let link = root.path().join("link.jsonl");
    fs::write(&real, FIRST).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    std::os::unix::fs::symlink(root.path(), root.path().join("loop")).unwrap();
    assert_eq!(
        discover(root.path()).unwrap(),
        [real.canonicalize().unwrap()]
    );
    assert!(matches!(
        COLLECT.collect(&mut db(root.path()), &link, NOW),
        Err(Error::UnsafePath)
    ));
}

#[test]
fn publication_cache_respects_midnight_future_rows_and_foreign_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = db(dir.path());
    let file = dir.path().join("sample.jsonl");
    fs::write(&file, format!("{METADATA}{FIRST}{NEXT}")).unwrap();
    COLLECT.collect(&mut store, &file, NOW).unwrap();
    let before = Bounds::at(NOW - 2_000_000, TimeZone::UTC, WeekStart::Monday).unwrap();
    assert_eq!(store.summary(before).unwrap().totals[0].total(), 1200);
    assert_eq!(store.summary(bounds()).unwrap().totals[0].total(), 1350);
    assert_eq!(store.summary(before).unwrap().totals[0].total(), 1200);
    let tomorrow = Bounds::at(NOW + 86_400_000, TimeZone::UTC, WeekStart::Monday).unwrap();
    let new_day = store.summary(tomorrow).unwrap();
    assert_eq!(new_day.totals[0].total(), 0);
    assert_eq!(new_day.totals[3].total(), 1350);
    db(dir.path()).clear(NOW).unwrap();
    assert_eq!(store.summary(tomorrow).unwrap().totals[3].total(), 0);
}

#[test]
fn mac_discovery_accepts_hidden_roots_but_ignores_backups_packages_and_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join(".chosen");
    let visible = root.join("active/session.jsonl");
    for name in [
        "active",
        ".backup",
        "Copy.app/Contents",
        "active/.hidden",
        "Document.rtfd",
    ] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("session.jsonl"), FIRST).unwrap();
    }
    fs::write(root.join(".backup.jsonl"), FIRST).unwrap();
    #[cfg(unix)]
    {
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("session.jsonl"), FIRST).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("alias")).unwrap();
        std::os::unix::fs::symlink(outside.join("session.jsonl"), root.join("link.jsonl")).unwrap();
        assert!(matches!(
            has_session_log(&root.join("alias"), Platform::Mac, || true),
            Err(Error::UnsafePath)
        ));
    }
    assert!(has_session_log(&root, Platform::Mac, || true).unwrap());
    fs::write(&visible, []).unwrap();
    fs::write(root.join("case.JSONL"), FIRST).unwrap();
    assert!(!has_session_log(&root, Platform::Mac, || true).unwrap());
    for strict in [true, false] {
        let (items, failed) = discover_while(&root, Platform::Mac, strict, || true).unwrap();
        assert_eq!(items, [visible.canonicalize().unwrap()]);
        assert_eq!(failed, 0);
    }
    assert!(matches!(
        discover_while(&root, Platform::Mac, false, || false),
        Err(Error::Cancelled)
    ));
}

#[test]
fn session_probe_finds_nested_archives_with_many_unrelated_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("archived_sessions");
    let archive = root.join("2026/12/30/backup/imported/sessions/2025/11/01/rollouts");
    fs::create_dir_all(&archive).unwrap();
    for i in 0..257 {
        fs::write(root.join(format!("{i}.txt")), b"unrelated").unwrap();
    }
    let log = archive.join("rollout.jsonl");
    fs::write(&log, FIRST).unwrap();
    assert!(has_session_log(&root, Platform::Mac, || true).unwrap());
    for strict in [true, false] {
        let (items, failed) = discover_while(&root, Platform::Mac, strict, || true).unwrap();
        assert_eq!(items, [log.canonicalize().unwrap()]);
        assert_eq!(failed, 0);
    }
}

#[test]
fn session_probe_stops_on_the_first_match_and_distinguishes_cancellation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let checks = std::cell::Cell::new(0);
    let budget = || {
        checks.set(checks.get() + 1);
        checks.get() <= 8
    };
    for i in 0..32 {
        let project = root.join(format!("project-{i}"));
        fs::create_dir(&project).unwrap();
        fs::write(project.join("session.jsonl"), FIRST).unwrap();
    }
    assert!(has_session_log(root, Platform::Mac, budget).unwrap());
    let items = discover(root).unwrap();
    assert_eq!(items.len(), 32);
    assert!(items.is_sorted());
    for item in items {
        fs::write(item, []).unwrap();
    }
    checks.set(0);
    assert!(matches!(
        has_session_log(root, Platform::Mac, budget),
        Err(Error::Cancelled)
    ));
    assert!(!has_session_log(root, Platform::Mac, || true).unwrap());
}

#[cfg(unix)]
#[test]
fn inaccessible_subtree_is_counted_during_refresh_and_fails_strict_discovery() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let blocked = root.join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("session.jsonl"), FIRST).unwrap();
    let original = fs::metadata(&blocked).unwrap().permissions();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
    // A privileged test process may still be able to read this directory.
    if fs::read_dir(&blocked).is_err() {
        assert!(!has_session_log(root, Platform::Mac, || true).unwrap());
        let log = root.join("visible.jsonl");
        fs::write(&log, FIRST).unwrap();
        assert!(has_session_log(root, Platform::Mac, || true).unwrap());
        let (items, failed) = discover_while(root, Platform::Mac, false, || true).unwrap();
        assert_eq!(items, [log.canonicalize().unwrap()]);
        assert_eq!(failed, 1);
        assert!(matches!(
            discover_while(root, Platform::Mac, true, || true),
            Err(Error::Io(_))
        ));
    }
    fs::set_permissions(&blocked, original).unwrap();
}
