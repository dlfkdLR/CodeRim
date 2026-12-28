use super::*;
use coderim_domain::periods::Quality;

fn incomplete(time: &str, amount: i64) -> String {
    json!({"type":"event_msg","timestamp":format!("2026-01-15T{time}Z"), "payload":{
        "type":"token_count", "info":{"total_token_usage":usage(amount,0,0,0)}
    }})
    .to_string()
}

fn fixture(last: i64, coincident: bool) -> [String; 3] {
    let a = token("11:30:00", &usage(100, 0, 0, 0), &usage(100, 0, 0, 0));
    let time = if coincident { "11:32:00" } else { "11:31:00" };
    let b = token(time, &usage(120, 0, 0, 0), &usage(20, 0, 0, 0));
    let c = token(
        "11:32:00",
        &usage(120 + last, 0, 0, 0),
        &usage(last, 0, 0, 0),
    );
    let absent = incomplete("11:32:00", 120 + last);
    let meta = r#"{"type":"session_meta","payload":{"id":"session","model":"gpt-5.5"}}"#;
    [
        format!("{meta}\n{a}\n{b}\n{c}\n"),
        format!("{meta}\n{a}\n{absent}\n"),
        format!("{meta}\n{a}\n{b}\n"),
    ]
}

fn ledger(store: &Store) -> Vec<(String, Usage, Option<bool>)> {
    let mut result = vec![];
    store
        .visit_events(|event| {
            result.push((event.id, event.usage, event.high_context));
            Ok(())
        })
        .unwrap();
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result
}

#[test]
fn optional_last_counter_matches_the_original_id_split_cost_and_cache_in_both_orders() {
    for platform in PLATFORMS {
        for same_time in [false, true] {
            for last in [30, 272_000, 272_001] {
                let [full, sparse, _] = fixture(last, same_time);
                for rows in [1, 1024] {
                    let mut reader = collector(platform);
                    reader.lines_per_batch = rows;
                    for order in [[&full, &sparse], [&sparse, &full]] {
                        let dir = tempfile::tempdir().unwrap();
                        let db = dir.path().join("db");
                        let files = [dir.path().join("a.jsonl"), dir.path().join("b.jsonl")];
                        let mut store = Store::open(&db, Source::Codex).unwrap();
                        for (file, contents) in files.iter().zip(order) {
                            fs::write(file, contents).unwrap();
                            reader.collect(&mut store, file, NOW).unwrap();
                            assert_eq!(
                                store.summary(bounds()).unwrap().totals[3].total(),
                                120 + last,
                                "{platform:?} {rows} {last} {same_time}"
                            );
                        }
                        let mut reference =
                            Store::open(&dir.path().join("ref"), Source::Codex).unwrap();
                        let original = dir.path().join("reference.jsonl");
                        fs::write(&original, &full).unwrap();
                        reader.collect(&mut reference, &original, NOW).unwrap();
                        for action in 0..3 {
                            if action == 1 {
                                drop(store);
                                store = Store::open(&db, Source::Codex).unwrap();
                                store.invalidate_checkpoints().unwrap();
                                for file in files.iter().rev() {
                                    reader.collect(&mut store, file, NOW).unwrap();
                                }
                            } else if action == 2 {
                                reader
                                    .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                                    .unwrap();
                            }
                            assert_eq!(store.event_count().unwrap(), 3);
                            assert_eq!(ledger(&store), ledger(&reference));
                            assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Exact);
                            let detail = store.analyze(&Query::all(NOW)).unwrap();
                            assert!(!detail.partial);
                            assert_eq!(
                                detail.cost,
                                reference.analyze(&Query::all(NOW)).unwrap().cost
                            );
                        }
                    }
                }
            }
        }
    }
}

fn recent(store: &Store, expected: i64, quality: Quality) {
    let summary = store.summary(bounds()).unwrap();
    assert_eq!(summary.totals[3].total(), expected);
    assert_eq!(summary.quality, quality);
    let mut query = Query::all(NOW);
    query.from_ms = NOW - 28 * 60_000;
    let report = store.analyze(&query).unwrap();
    assert_eq!(report.usage, summary.totals[3]);
    assert_eq!(report.partial, quality == Quality::Partial);
    assert_eq!(
        report
            .cost
            .subtotal
            .map(|cost| cost.nanos())
            .unwrap_or_default(),
        i128::from(expected) * 5_000
    );
}

#[test]
fn after_clear_an_unverified_cumulative_never_counts_the_missing_deleted_turn() {
    for platform in PLATFORMS {
        for rows in [1, 1024] {
            for sparse_first in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let db = dir.path().join("db");
                let [full, sparse, prefix] = fixture(30, false);
                let mut reader = collector(platform);
                reader.lines_per_batch = rows;
                let mut store = Store::open(&db, Source::Codex).unwrap();
                let origin = dir
                    .path()
                    .join(if sparse_first { "z.jsonl" } else { "a.jsonl" });
                let second = dir.path().join("b.jsonl");
                fs::write(&origin, &prefix).unwrap();
                reader.collect(&mut store, &origin, NOW).unwrap();
                assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 120);
                store.clear(NOW - 29 * 60_000).unwrap();
                assert_eq!(store.event_count().unwrap(), 0);
                assert_eq!(
                    store
                        .db
                        .query_row(
                            "SELECT count(*) FROM codex_cutoff_proofs WHERE length(proof)=64",
                            [],
                            |r| r.get::<_, u64>(0)
                        )
                        .unwrap(),
                    1
                );
                drop(store);
                fs::write(&second, &sparse).unwrap();
                let files = discover(dir.path()).unwrap();
                for (i, path) in files.iter().enumerate() {
                    let mut store = Store::open(&db, Source::Codex).unwrap();
                    reader.collect(&mut store, path, NOW).unwrap();
                    if sparse_first && i == 0 {
                        recent(&store, 0, Quality::Partial);
                    }
                }
                let mut store = Store::open(&db, Source::Codex).unwrap();
                recent(&store, 30, Quality::Exact);
                for _ in 0..2 {
                    reader
                        .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                        .unwrap();
                    recent(&store, 30, Quality::Exact);
                    assert_eq!(store.event_count().unwrap(), 1);
                }
                fs::write(&second, &full).unwrap();
                reader.collect(&mut store, &second, NOW).unwrap();
                recent(&store, 30, Quality::Exact);
                assert_eq!(store.event_count().unwrap(), 1);
                store.clear(NOW).unwrap();
                reader
                    .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                    .unwrap();
                assert_eq!(store.event_count().unwrap(), 0);
                assert_eq!(
                    store
                        .db
                        .query_row("SELECT count(*) FROM codex_after_clear", [], |r| r
                            .get::<_, i64>(0))
                        .unwrap(),
                    0
                );
            }
        }
    }
}

#[test]
fn absent_original_keeps_the_unproven_amount_out_until_an_authoritative_turn_arrives() {
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let [full, sparse, prefix] = fixture(30, false);
        let reader = collector(platform);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        let origin = dir.path().join("original.jsonl");
        let second = dir.path().join("partial.jsonl");
        fs::write(&origin, &prefix).unwrap();
        reader.collect(&mut store, &origin, NOW).unwrap();
        store.invalidate_checkpoints().unwrap();
        store.clear(NOW - 29 * 60_000).unwrap();
        fs::remove_file(&origin).unwrap();
        fs::write(&second, &sparse).unwrap();
        reader.collect(&mut store, &second, NOW).unwrap();
        recent(&store, 0, Quality::Partial);
        drop(store);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        reader
            .rebuild_with(&mut store, std::slice::from_ref(&second), NOW, |_| Ok(()))
            .unwrap();
        recent(&store, 0, Quality::Partial);
        fs::write(&origin, &full).unwrap();
        reader.collect(&mut store, &origin, NOW).unwrap();
        recent(&store, 30, Quality::Exact);
        assert_eq!(store.event_count().unwrap(), 1);
    }
}

#[test]
fn post_clear_turn_is_a_valid_predecessor_even_after_the_original_is_gone() {
    for platform in PLATFORMS {
        for reversed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let [_, sparse, prefix] = fixture(30, false);
            let mut reader = collector(platform);
            reader.lines_per_batch = 1;
            let mut store = Store::open(&db, Source::Codex).unwrap();
            let origin = dir.path().join("old.jsonl");
            fs::write(&origin, &prefix).unwrap();
            reader.collect(&mut store, &origin, NOW).unwrap();
            store.clear(NOW - 29 * 60_000).unwrap();
            fs::remove_file(&origin).unwrap();
            let a = dir.path().join("a.jsonl");
            let b = dir.path().join("b.jsonl");
            let first = token("11:32:00", &usage(130, 0, 0, 0), &usage(10, 0, 0, 0));
            fs::write(&a, format!("{prefix}{first}\n")).unwrap();
            fs::write(&b, sparse.replace("11:32:00", "11:33:00")).unwrap();
            let files = if reversed { [b, a] } else { [a, b] };
            for f in &files {
                reader.collect(&mut store, f, NOW).unwrap();
            }
            recent(&store, 30, Quality::Exact);
            assert_eq!(store.event_count().unwrap(), 2);
            reader
                .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
                .unwrap();
            recent(&store, 30, Quality::Exact);
            assert_eq!(store.event_count().unwrap(), 2);
        }
    }
}

#[test]
fn matching_rotated_head_without_a_last_repairs_quality_without_guessing_totals() {
    for platform in PLATFORMS {
        for reversed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let [full, sparse, _] = fixture(30, false);
            let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
            let reader = collector(platform);
            let head = dir.path().join("head.jsonl");
            let original = dir.path().join("full.jsonl");
            fs::write(
                &head,
                format!(
                    "{}\n{}\n",
                    sparse.lines().next().unwrap(),
                    sparse.lines().last().unwrap()
                ),
            )
            .unwrap();
            fs::write(&original, full).unwrap();
            let files = if reversed {
                [head, original]
            } else {
                [original, head]
            };
            reader.collect(&mut store, &files[0], NOW).unwrap();
            if reversed {
                assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Partial);
                assert_eq!(store.event_count().unwrap(), 0);
            }
            reader.collect(&mut store, &files[1], NOW).unwrap();
            assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Exact);
            assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 150);
            assert_eq!(store.event_count().unwrap(), 3);
        }
    }
}

#[test]
fn migration_replays_cannot_adopt_an_imported_row_or_change_its_receipt() {
    for platform in PLATFORMS {
        let [full, sparse, _] = fixture(30, false);
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("full.jsonl");
        let copy = dir.path().join("copy.jsonl");
        fs::write(&original, &full).unwrap();
        fs::write(&copy, &sparse).unwrap();
        let reader = collector(platform);
        let mut original_db = Store::open(&dir.path().join("reference"), Source::Codex).unwrap();
        reader.collect(&mut original_db, &original, NOW).unwrap();
        let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let mut tx = store.begin(store.version().unwrap()).unwrap();
        tx.restore_origin(
            platform.name(),
            if platform == Platform::Mac { 18 } else { 2 },
            "synthetic",
            NOW,
            4,
            None,
        )
        .unwrap();
        original_db
            .visit_events(|e| {
                assert!(tx.event(&e)?);
                Ok(())
            })
            .unwrap();
        tx.commit().unwrap();
        let revision = store.history_revision().unwrap();
        let files = [copy, original];
        for path in &files {
            assert_eq!(reader.collect(&mut store, path, NOW).unwrap().changed, 0);
            assert_eq!(revision, store.history_revision().unwrap());
        }
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        assert_eq!(ledger(&store), ledger(&original_db));
        assert_eq!(revision, store.history_revision().unwrap());
        assert_eq!(
            store
                .db
                .query_row("SELECT count(native_source) FROM events", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        store.clear(NOW).unwrap();
        reader
            .rebuild_with(&mut store, &files, NOW, |_| Ok(()))
            .unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
    }
}

#[test]
fn different_ordinals_on_the_same_instant_are_not_interchangeable() {
    for platform in PLATFORMS {
        let [full, sparse, _] = fixture(30, false);
        let dir = tempfile::tempdir().unwrap();
        let reader = collector(platform);
        let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let original = dir.path().join("original.jsonl");
        let copy = dir.path().join("copy.jsonl");
        let mut lines = sparse.lines().collect::<Vec<_>>();
        let mut different: Value = serde_json::from_str(lines.pop().unwrap()).unwrap();
        different["ordinal"] = 42.into();
        fs::write(&original, full).unwrap();
        fs::write(&copy, format!("{}\n{different}\n", lines.join("\n"))).unwrap();
        for path in [original, copy] {
            reader.collect(&mut store, &path, NOW).unwrap();
        }
        assert_eq!(store.event_count().unwrap(), 4);
    }
}

#[test]
fn missing_last_and_turn_context_do_not_make_pricing_depend_on_arrival_order() {
    let [full, sparse, _] = fixture(30, false);
    let body=full.lines().enumerate().map(|(i,row)|if i==2 {
        format!("{{\"type\":\"turn_context\",\"payload\":{{\"model\":\"gpt-5.4\",\"cwd\":\"/tmp/Demo\"}}}}\n{row}")
    } else {row.to_owned()}).collect::<Vec<_>>().join("\n")+"\n";
    for platform in PLATFORMS {
        for rows in [1, 1024] {
            let mut reader = collector(platform);
            reader.lines_per_batch = rows;
            let mut costs = Vec::new();
            for order in [[&body, &sparse], [&sparse, &body]] {
                let dir = tempfile::tempdir().unwrap();
                let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
                for (i, contents) in order.iter().enumerate() {
                    let f = dir.path().join(format!("{i}.jsonl"));
                    fs::write(&f, contents).unwrap();
                    reader.collect(&mut store, &f, NOW).unwrap();
                }
                let query = Query::all(NOW);
                let detail = store.analyze(&query).unwrap();
                let model = detail.groups.iter().find(|g| g.key == "gpt-5.4").unwrap();
                assert_eq!(model.usage.total(), 50);
                assert_eq!(detail.usage.total(), 150);
                assert!(!detail.partial);
                costs.push(detail.cost);
            }
            assert_eq!(costs[0], costs[1]);
        }
    }
}

#[test]
fn mac_rotated_rich_head_cannot_duplicate_the_missing_last_endpoint() {
    let [full, sparse, prefix] = fixture(30, false);
    let head = format!(
        "{}\n{}\n",
        full.lines().next().unwrap(),
        full.lines().last().unwrap()
    );
    let missing_head = format!(
        "{}\n{}\n",
        sparse.lines().next().unwrap(),
        sparse.lines().last().unwrap()
    );
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 1, 0],
        [2, 0, 1],
    ] {
        for rows in [1, 1024] {
            for incomplete in [&sparse, &missing_head] {
                let dir = tempfile::tempdir().unwrap();
                let mut reader = collector(Platform::Mac);
                reader.lines_per_batch = rows;
                let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
                for n in order {
                    let path = dir.path().join(format!("{n}.jsonl"));
                    fs::write(&path, [&head, incomplete, &prefix][n]).unwrap();
                    reader.collect(&mut store, &path, NOW).unwrap();
                }
                assert_eq!(store.event_count().unwrap(), 3, "{order:?} {rows}");
                assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 150);
                assert_eq!(store.summary(bounds()).unwrap().quality, Quality::Exact);
            }
        }
    }
}
