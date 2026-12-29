use super::*;
use coderim_domain::periods::Quality;

fn one(session: &str, amount: i64) -> String {
    let meta = json!({"type":"session_meta","payload":{"id":session,"model":"gpt-5.5"}});
    let totals = usage(amount, 10, 5, 0);
    format!("{meta}\n{}\n", token("11:30:00", &totals, &totals))
}

fn exact(store: &Store, amount: i64, count: u64) {
    let summary = store.summary(bounds()).unwrap();
    assert_eq!(summary.totals[3].total(), amount);
    assert_eq!(summary.quality, Quality::Exact);
    assert_eq!(store.event_count().unwrap(), count);
    let detail = store.analyze(&Query::all(NOW)).unwrap();
    assert_eq!(detail.usage, summary.totals[3]);
    assert_eq!(detail.partial, store.version().unwrap().cutoff_ms.is_some());
}

#[test]
fn explicit_rebuild_replaces_corrected_usage_cost_quality_images_and_projects() {
    for platform in PLATFORMS {
        for replay in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let source = dir.path().join("corrected.jsonl");
            let image = json!({"type":"response_item","timestamp":"2026-01-15T11:30:00Z",
                "payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"synthetic"}]}});
            let old = one("corrected", 1200)
                .replace("\"model\":", "\"cwd\":\"/tmp/Original\",\"model\":");
            fs::write(&source, format!("{old}{image}\n{{malformed\n")).unwrap();
            let mut store = Store::open(&db, Source::Codex).unwrap();
            let mut reader = collector(platform);
            reader.lines_per_batch = 1;
            reader.collect(&mut store, &source, NOW).unwrap();
            assert_eq!(store.statistics().unwrap().images, 1);
            assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 1200);
            assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
            fs::write(&source, one("corrected", 700)).unwrap();
            if replay {
                reader.collect(&mut store, &source, NOW).unwrap();
                store.invalidate_checkpoints().unwrap();
                drop(store);
                store = Store::open(&db, Source::Codex).unwrap();
            }
            let mut reference = Store::open(&dir.path().join("reference"), Source::Codex).unwrap();
            reader.collect(&mut reference, &source, NOW).unwrap();
            let baseline = reference.analyze(&Query::all(NOW)).unwrap();
            for _ in 0..2 {
                let report = reader
                    .rebuild_with(&mut store, std::slice::from_ref(&source), NOW, |_| Ok(()))
                    .unwrap();
                assert_eq!(report.lines, 2);
                assert_eq!(store.statistics().unwrap().images, 0);
                exact(&store, 700, 1);
                assert_eq!(store.analyze(&Query::all(NOW)).unwrap().cost, baseline.cost);
                let mut projects = Query::all(NOW);
                projects.dimension = Dimension::Project;
                assert_eq!(store.analyze(&projects).unwrap().groups[0].key, "unknown");
                assert_eq!(
                    reader
                        .collect(&mut store, &source, NOW)
                        .unwrap()
                        .parsed_bytes,
                    0
                );
            }
            store.integrity_check().unwrap();
            drop(store);
            exact(&Store::read_only(&db, Source::Codex).unwrap(), 700, 1);
        }
    }
}

#[test]
fn correction_preserves_sources_that_are_absent_replaced_or_imported() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let mut tx = store.begin(store.version().unwrap()).unwrap();
        tx.restore_origin(
            platform.name(),
            2,
            "synthetic",
            NOW,
            7,
            Some(NOW - 3_600_000),
        )
        .unwrap();
        let historical = sample("legacy", NOW - 20_000, Some("gpt-5.5"), Some(5));
        tx.event(&historical).unwrap();
        tx.commit().unwrap();
        let reader = collector(platform);
        let corrected = dir.path().join("corrected.jsonl");
        let rotated = dir.path().join("rotated.jsonl");
        let missing = dir.path().join("missing.jsonl");
        for (path, text) in [
            (&corrected, one("corrected", 1200)),
            (&rotated, one("old", 250)),
            (&missing, one("missing", 75)),
        ] {
            fs::write(path, text).unwrap();
            reader.collect(&mut store, path, NOW).unwrap();
        }
        fs::remove_file(missing).unwrap();
        fs::write(&rotated, one("different", 100)).unwrap();
        fs::write(&corrected, one("corrected", 700)).unwrap();
        let files = [corrected, rotated];
        for _ in 0..2 {
            reader
                .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                .unwrap();
            exact(&store, 120 + 250 + 75 + 100 + 700, 5);
            assert_eq!(store.version().unwrap().cutoff_ms, Some(NOW - 3_600_000));
            assert_eq!(store.version().unwrap().epoch, 7);
        }
    }
}

#[test]
fn failed_cancelled_and_changed_rebuilds_expose_only_the_previous_snapshot() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let before = Store::read_only(&db, Source::Codex).unwrap();
        let mut reader = collector(platform);
        reader.lines_per_batch = 1;
        let files = [dir.path().join("a.jsonl"), dir.path().join("b.jsonl")];
        for (i, file) in files.iter().enumerate() {
            fs::write(file, one(&i.to_string(), 1200)).unwrap();
            reader.collect(&mut store, file, NOW).unwrap();
            fs::write(file, one(&i.to_string(), 700)).unwrap();
        }
        let version = store.version().unwrap();
        for stage in [
            Progress::BeforeCommit,
            Progress::Staged,
            Progress::AfterCommit,
        ] {
            let result = reader.rebuild_with(&mut store, &files, NOW, |point| {
                if point == stage {
                    exact(&before, 2400, 2);
                    return Err(Error::Cancelled);
                }
                Ok(())
            });
            assert!(matches!(result, Err(Error::Cancelled)));
            assert_eq!(store.version().unwrap(), version);
            exact(&store, 2400, 2);
        }
        let mut written = false;
        let result = reader.rebuild_with(&mut store, &files, NOW, |point| {
            if point == Progress::AfterCommit && !written {
                append(&files[0], b"truncated");
                written = true;
            }
            Ok(())
        });
        assert!(matches!(result, Err(Error::SourceChanged)));
        assert_eq!(store.version().unwrap(), version);
        exact(&store, 2400, 2);
        for invalid in ["truncated", "{damage\n"] {
            fs::write(&files[0], format!("{}{invalid}", one("0", 700))).unwrap();
            assert!(
                reader
                    .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                    .is_err()
            );
            exact(&store, 2400, 2);
            assert_eq!(store.version().unwrap(), version);
        }
        fs::write(&files[0], one("0", 700)).unwrap();
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        exact(&store, 1400, 2);
        exact(&before, 1400, 2);
    }
}

#[test]
fn forced_exit_after_inner_commits_exposes_only_old_or_fully_committed_values() {
    const NAME: &str = "accounting_tests::rebuild::forced_exit_after_inner_commits_exposes_only_old_or_fully_committed_values";
    if let Some(directory) = std::env::var_os("CODERIM_REBUILD_WORKER_DIRECTORY") {
        let root = Path::new(&directory);
        let mut store = Store::open(&root.join("db"), Source::Codex).unwrap();
        let files = discover(root).unwrap();
        let platform = if std::env::var("CODERIM_REBUILD_PLATFORM").unwrap() == "macos" {
            Platform::Mac
        } else {
            Platform::Windows
        };
        let mut reader = collector(platform);
        reader.lines_per_batch = 1;
        let stop = std::env::var("CODERIM_REBUILD_STOP")
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut count = 0;
        reader
            .rebuild_with(&mut store, &files, NOW, |stage| {
                if stage == Progress::AfterCommit {
                    count += 1;
                    if count == stop {
                        std::process::exit(73);
                    }
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(stop, 0);
        std::process::exit(74);
    }
    for platform in PLATFORMS {
        for stop in [2, 4, 0] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let mut store = Store::open(&db, Source::Codex).unwrap();
            let reader = collector(platform);
            for session in ["a", "b"] {
                let file = dir.path().join(format!("{session}.jsonl"));
                fs::write(&file, one(session, 1200)).unwrap();
                reader.collect(&mut store, &file, NOW).unwrap();
                fs::write(&file, one(session, 700)).unwrap();
            }
            let version = store.version().unwrap();
            drop(store);
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME])
                .env("CODERIM_REBUILD_WORKER_DIRECTORY", dir.path())
                .env("CODERIM_REBUILD_PLATFORM", platform.name())
                .env("CODERIM_REBUILD_STOP", stop.to_string())
                .output()
                .unwrap();
            assert_eq!(
                child.status.code(),
                Some(if stop == 0 { 74 } else { 73 }),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            let mut store = Store::open(&db, Source::Codex).unwrap();
            store.integrity_check().unwrap();
            if stop != 0 {
                assert_eq!(store.version().unwrap(), version);
                exact(&store, 2400, 2);
                let files = discover(dir.path()).unwrap();
                reader
                    .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                    .unwrap();
            }
            exact(&store, 1400, 2);
        }
    }
}

#[test]
fn claude_stream_corrections_can_decrease_without_reviving_excluded_messages() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let mut store = Store::open(&db, Source::Claude).unwrap();
        let reader = collector(platform);
        let mut past = claude_stream("11:31:00", "past");
        let mut fresh = claude_stream("11:33:00", "fresh");
        let file = dir.path().join("stream.jsonl");
        fs::write(&file, format!("{past}\n")).unwrap();
        reader.collect(&mut store, &file, NOW).unwrap();
        store.clear(NOW - 28 * 60_000).unwrap();
        past["timestamp"] = "2026-01-15T11:33:00Z".into();
        fresh["message"]["usage"]["input_tokens"] = 1200.into();
        fs::write(&file, format!("{past}\n{fresh}\n")).unwrap();
        reader.collect(&mut store, &file, NOW).unwrap();
        exact(&store, 1216, 1);
        fresh["message"]["usage"]["input_tokens"] = 700.into();
        fs::write(&file, format!("{past}\n{fresh}\n")).unwrap();
        let files = discover(dir.path()).unwrap();
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        exact(&store, 716, 1);
        assert_eq!(store.import_counts().unwrap().1, 1);
    }
}

#[test]
fn all_present_copies_must_be_replaced_together_and_newer_deletion_wins() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let mut second = Store::open(&db, Source::Codex).unwrap();
        let reader = collector(platform);
        let files = [dir.path().join("a.jsonl"), dir.path().join("b.jsonl")];
        for f in &files {
            fs::write(f, one("copy", 1200)).unwrap();
            reader.collect(&mut store, f, NOW).unwrap();
            fs::write(f, one("copy", 700)).unwrap();
        }
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        exact(&store, 700, 1);
        let mut cleared = false;
        let result = reader.rebuild_with(&mut store, &files, NOW, |_| {
            if !cleared {
                second.clear(NOW)?;
                cleared = true;
            }
            Ok(())
        });
        assert!(matches!(result, Err(Error::Conflict)));
        assert_eq!(store.event_count().unwrap(), 0);
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 0);
    }
}

#[test]
fn empty_rotation_does_not_clear_history_but_a_valid_zero_correction_does() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let file = dir.path().join("sample.jsonl");
        let files = std::slice::from_ref(&file);
        let reader = collector(platform);
        fs::write(&file, one("session", 1200)).unwrap();
        reader.collect(&mut store, &file, NOW).unwrap();
        for empty in ["", &format!("{META}\n")] {
            fs::write(&file, empty).unwrap();
            reader
                .rebuild_with(&mut store, files, NOW, |_| Ok(()))
                .unwrap();
            exact(&store, 1200, 1);
        }
        let zero = usage(0, 0, 0, 0);
        fs::write(
            &file,
            format!("{META}\n{}\n", token("11:30:00", &zero, &zero)),
        )
        .unwrap();
        reader
            .rebuild_with(&mut store, files, NOW, |_| Ok(()))
            .unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
        assert_eq!(
            store.summary(bounds()).unwrap().quality,
            Quality::Unavailable
        );
    }
}
