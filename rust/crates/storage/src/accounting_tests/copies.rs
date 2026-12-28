use super::*;

// Input includes the two cache kinds. Totals go 100 -> 120 -> 150.
fn copies(same_time: bool) -> [String; 3] {
    let rows = [
        ("11:30:00", usage(80, 20, 5, 20), usage(80, 20, 5, 20)),
        ("11:31:00", usage(92, 23, 7, 28), usage(12, 3, 2, 8)),
        ("11:32:00", usage(116, 30, 10, 34), usage(24, 7, 3, 6)),
    ];
    let [a, b, c] = rows.map(|(time, totals, last)| {
        token(if same_time { "11:30:00" } else { time }, &totals, &last)
    });
    let meta = r#"{"type":"session_meta","payload":{"id":"session","model":"gpt-5.5"}}"#;
    let middle = r#"{"type":"turn_context","payload":{"model":"gpt-5.4"}}"#;
    let end = r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#;
    [
        format!("{meta}\n{a}\n{middle}\n{b}\n{end}\n{c}\n"),
        format!("{meta}\n{a}\n{c}\n"),
        format!("{meta}\n{a}\n{middle}\n{b}\n"),
    ]
}

fn assert_partition(store: &Store) {
    let summary = store.summary(bounds()).unwrap();
    let result = store.analyze(&Query::all(NOW)).unwrap();
    assert_eq!(summary.totals[3].total(), 150);
    assert_eq!(
        summary.totals[3],
        Usage {
            input: 116,
            cached: 30,
            cache_write: Some(10),
            output: 34
        }
    );
    assert_eq!(result.usage, summary.totals[3]);
    assert_eq!(summary.quality, coderim_domain::periods::Quality::Exact);
    assert!(!result.partial);
    let mut details = vec![];
    store
        .visit_events(|e| {
            details.push(e.usage.total());
            Ok(())
        })
        .unwrap();
    details.sort();
    assert_eq!(details, [20, 30, 100]);
    assert_eq!(result.groups.len(), 2);
    assert_eq!(
        result
            .groups
            .iter()
            .find(|g| g.key == "gpt-5.4")
            .unwrap()
            .usage
            .total(),
        20
    );
    assert_eq!(
        result
            .groups
            .iter()
            .find(|g| g.key == "gpt-5.5")
            .unwrap()
            .usage
            .total(),
        130
    );
}

#[test]
fn complete_and_sparse_copies_keep_identical_usage_in_both_orders() {
    for platform in PLATFORMS {
        for same_time in [false, true] {
            let [full, sparse, _] = copies(same_time);
            for order in [[&full, &sparse], [&sparse, &full]] {
                for rows in [1, 1024] {
                    let dir = tempfile::tempdir().unwrap();
                    let db = dir.path().join("db");
                    let mut reader = collector(platform);
                    reader.lines_per_batch = rows;
                    let mut store = Store::open(&db, Source::Codex).unwrap();
                    for (i, body) in order.iter().enumerate() {
                        let path = dir.path().join(format!("{i}.jsonl"));
                        fs::write(&path, body).unwrap();
                        reader.collect(&mut store, &path, NOW).unwrap();
                        // Populate the running summary before observing the
                        // other copy. A revision must also retire the cache.
                        assert_eq!(
                            store.summary(bounds()).unwrap().totals[3].total(),
                            150,
                            "{platform:?} after {i}"
                        );
                    }
                    assert_partition(&store);
                    drop(store);
                    let mut store = Store::open(&db, Source::Codex).unwrap();
                    store.invalidate_checkpoints().unwrap();
                    for i in [1, 0] {
                        let path = dir.path().join(format!("{i}.jsonl"));
                        assert_eq!(reader.collect(&mut store, &path, NOW).unwrap().changed, 0);
                    }
                    assert_partition(&store);
                    store.clear(NOW).unwrap();
                    for i in [1, 0] {
                        let path = dir.path().join(format!("{i}.jsonl"));
                        assert_eq!(reader.collect(&mut store, &path, NOW).unwrap().changed, 0);
                    }
                    assert_eq!(store.event_count().unwrap(), 0);
                }
            }
        }
    }
}

#[test]
fn richer_cache_split_matches_the_complete_source_in_one_batch() {
    let [full, sparse, _] = copies(false);
    let plain = sparse
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            for key in ["last_token_usage", "total_token_usage"] {
                if let Some(value) = row.pointer_mut(&format!("/payload/info/{key}")) {
                    value
                        .as_object_mut()
                        .unwrap()
                        .remove("cache_write_input_tokens");
                }
            }
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    for platform in PLATFORMS {
        for multiple in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
            let mut reader = collector(platform);
            if multiple {
                reader.lines_per_batch = 1
            }
            for (i, source) in [&plain, &full].into_iter().enumerate() {
                let file = dir.path().join(format!("{i}.jsonl"));
                fs::write(&file, source).unwrap();
                reader.collect(&mut store, &file, NOW).unwrap();
            }
            assert_partition(&store);
        }
    }
}

#[test]
fn high_context_and_cost_are_recomputed_for_the_actual_turn() {
    let meta = r#"{"type":"session_meta","payload":{"id":"session","model":"gpt-5.5"}}"#;
    for platform in PLATFORMS {
        for last in [272_000, 272_001] {
            let total = usage(100, 0, 0, 0);
            let a = token("11:30:00", &total, &total);
            let b = token("11:31:00", &usage(120, 0, 0, 0), &usage(20, 0, 0, 0));
            let c = token(
                "11:32:00",
                &usage(120 + last, 0, 0, 0),
                &usage(last, 0, 0, 0),
            );
            let full = format!("{meta}\n{a}\n{b}\n{c}\n");
            let sparse = format!("{meta}\n{a}\n{c}\n");
            let mut prices = Vec::new();
            for order in [[&full, &sparse], [&sparse, &full]] {
                let dir = tempfile::tempdir().unwrap();
                let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
                for (i, source) in order.iter().enumerate() {
                    let path = dir.path().join(format!("{i}.jsonl"));
                    fs::write(&path, source).unwrap();
                    collector(platform).collect(&mut store, &path, NOW).unwrap();
                }
                let mut query = Query::all(NOW);
                query.from_ms = NOW - 28 * 60_000;
                let details = store.analyze(&query).unwrap();
                assert_eq!(details.usage.total(), last);
                assert!(details.cost.subtotal.is_some());
                prices.push(details.cost);
                let endpoint = events(&store)
                    .into_iter()
                    .max_by_key(|event| event.occurred_ms)
                    .unwrap();
                assert_eq!(endpoint.high_context, Some(last > 272_000));
            }
            assert_eq!(prices[0], prices[1]);
        }
    }
}

#[test]
fn interleaved_partial_copies_cover_all_turns_without_a_full_source() {
    let [_, sparse, prefix] = copies(false);
    let end = token("11:33:00", &usage(140, 30, 10, 40), &usage(24, 0, 0, 6));
    let first = format!("{sparse}{end}\n");
    let model = r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#;
    let second = format!("{prefix}{model}\n{end}\n");
    for platform in PLATFORMS {
        for order in [[&first, &second], [&second, &first]] {
            for lines in [1, 1024] {
                let dir = tempfile::tempdir().unwrap();
                let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
                let mut reader = collector(platform);
                reader.lines_per_batch = lines;
                for (i, source) in order.iter().enumerate() {
                    let file = dir.path().join(format!("{i}.jsonl"));
                    fs::write(&file, source).unwrap();
                    reader.collect(&mut store, &file, NOW).unwrap();
                }
                let mut amounts = events(&store)
                    .into_iter()
                    .map(|e| e.usage.total())
                    .collect::<Vec<_>>();
                amounts.sort();
                assert_eq!(amounts, [20, 30, 30, 100]);
                assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 180);
            }
        }
    }
}

#[test]
fn rotation_completes_a_missing_interval_without_repeating_the_last_sample() {
    let [_, sparse, prefix] = copies(false);
    for platform in PLATFORMS {
        for order in [[&sparse, &prefix], [&prefix, &sparse]] {
            for rows in [1, 1024] {
                let dir = tempfile::tempdir().unwrap();
                let db = dir.path().join("db");
                let file = dir.path().join("rotated.jsonl");
                for source in order {
                    let mut store = Store::open(&db, Source::Codex).unwrap();
                    fs::write(&file, source).unwrap();
                    let mut reader = collector(platform);
                    reader.lines_per_batch = rows;
                    reader.collect(&mut store, &file, NOW).unwrap();
                }
                assert_partition(&Store::read_only(&db, Source::Codex).unwrap());
            }
        }
    }
}

#[test]
fn rotated_mac_head_can_fill_the_missing_middle_without_a_complete_file() {
    let [full, sparse, _] = copies(false);
    let sparse = format!("{sparse}{{\"type\":\"turn_context\",\"payload\":{{}}}}\n");
    let tail = full
        .lines()
        .enumerate()
        .filter(|(n, _)| *n != 1)
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    for order in [[&sparse, &tail], [&tail, &sparse]] {
        for rows in [1, 1024] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let mut reader = collector(Platform::Mac);
            reader.lines_per_batch = rows;
            for (i, source) in order.into_iter().enumerate() {
                let mut store = Store::open(&db, Source::Codex).unwrap();
                let path = dir.path().join(format!("{i}.jsonl"));
                fs::write(&path, source).unwrap();
                reader.collect(&mut store, &path, NOW).unwrap();
            }
            let store = Store::read_only(&db, Source::Codex).unwrap();
            assert_eq!(unresolved(&store), 0);
            assert_partition(&store);
        }
    }
}

#[test]
fn pending_rotated_head_waits_for_its_source_and_drops_a_replaced_predecessor() {
    let [full, sparse, _] = copies(false);
    let tail = full.replacen(full.lines().nth(1).unwrap(), "", 1);
    for replacement in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let right = dir.path().join("right.jsonl");
        let left = dir.path().join("left.jsonl");
        fs::write(&right, &tail).unwrap();
        fs::write(
            &left,
            format!("{sparse}{{\"type\":\"turn_context\",\"payload\":{{}}}}"),
        )
        .unwrap();
        let mut reader = collector(Platform::Mac);
        reader.lines_per_batch = 1;
        let mut store = Store::open(&db, Source::Codex).unwrap();
        reader.collect(&mut store, &right, NOW).unwrap();
        assert!(reader.collect(&mut store, &left, NOW).unwrap().incomplete);
        assert_eq!(unresolved(&store), 1);
        assert_eq!(projections(&store).1, 1);
        drop(store);
        let mut store = Store::open(&db, Source::Codex).unwrap();
        if replacement {
            fs::write(&left, format!("{META}\n")).unwrap();
            assert!(reader.collect(&mut store, &left, NOW).unwrap().replaced);
            assert_eq!(unresolved(&store), 1);
            assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
        } else {
            append(&left, b"\n");
            assert!(!reader.collect(&mut store, &left, NOW).unwrap().incomplete);
            assert_eq!(unresolved(&store), 0);
            assert_partition(&store);
        }
        assert_eq!(projections(&store).1, 0);
    }
}

#[test]
fn replacing_an_unfinished_sparse_file_cannot_confirm_its_old_baseline() {
    let [full, sparse, _] = copies(false);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db");
    let file = dir.path().join("rotated.jsonl");
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let reader = collector(Platform::Mac);
    fs::write(&file, format!("{sparse}unfinished")).unwrap();
    assert!(reader.collect(&mut store, &file, NOW).unwrap().incomplete);
    fs::write(&file, format!("{META}\n")).unwrap();
    assert!(reader.collect(&mut store, &file, NOW).unwrap().replaced);
    let tail = dir.path().join("tail.jsonl");
    fs::write(&tail, full.replacen(full.lines().nth(1).unwrap(), "", 1)).unwrap();
    reader.collect(&mut store, &tail, NOW).unwrap();
    assert_eq!(unresolved(&store), 1);
    assert!(store.analyze(&Query::all(NOW)).unwrap().partial);
    fs::write(&file, full).unwrap();
    reader.collect(&mut store, &file, NOW).unwrap();
    assert_eq!(unresolved(&store), 0);
    assert_partition(&store);
}

#[test]
fn any_pair_covering_all_five_turns_keeps_the_exact_per_turn_amounts() {
    let mut total = 0;
    let amounts = [100, 20, 30, 40, 50];
    let rows = amounts
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            total += n;
            token(
                &format!("11:3{i}:00"),
                &usage(total, 0, 0, 0),
                &usage(n, 0, 0, 0),
            )
        })
        .collect::<Vec<_>>();
    // Each middle row can occur only in the first file, only in the
    // second, or in both. Exercise all 27 combinations and both OS rules.
    for pattern in 0..27 {
        for platform in PLATFORMS {
            for lines in [1, 1024] {
                let mut reader = collector(platform);
                reader.lines_per_batch = lines;
                let dir = tempfile::tempdir().unwrap();
                let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
                for copy in [0, 1] {
                    let mut input = format!("{META}\n{}\n", rows[0]);
                    let mut mask = pattern;
                    for row in &rows[1..4] {
                        if mask % 3 == copy || mask % 3 == 2 {
                            input.push_str(row);
                            input.push('\n');
                        }
                        mask /= 3;
                    }
                    input.push_str(&rows[4]);
                    input.push('\n');
                    let path = dir.path().join(format!("{copy}.jsonl"));
                    fs::write(&path, input).unwrap();
                    reader.collect(&mut store, &path, NOW).unwrap();
                }
                let mut history = events(&store);
                history.sort_by_key(|e| e.occurred_ms);
                let observed = history.iter().map(|e| e.usage.total()).collect::<Vec<_>>();
                assert_eq!(
                    observed, amounts,
                    "pattern {pattern}, {platform:?}, {lines}"
                );
            }
        }
    }
}

#[test]
fn context_only_append_updates_unknown_project_without_creating_ghosts() {
    let total = usage(1000, 400, 0, 200);
    let prefix = format!("{META}\n{}\n", token("11:30:00", &total, &total));
    let later = b"{\"type\":\"turn_context\",\"payload\":{\"cwd\":\"/tmp/Synthetic\"}}\n";
    for platform in PLATFORMS {
        let mut groups = vec![];
        for method in [0, 1, 2, 3] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("source.jsonl");
            let db = dir.path().join("store.sqlite");
            let mut reader = collector(platform);
            let mut store = Store::open(&db, Source::Codex).unwrap();
            fs::write(&file, &prefix).unwrap();
            if method == 1 || method == 3 {
                reader.collect(&mut store, &file, NOW).unwrap();
                if method == 3 {
                    store.invalidate_checkpoints().unwrap();
                }
                drop(store);
                store = Store::open(&db, Source::Codex).unwrap();
            } else if method == 2 {
                reader.lines_per_batch = 1;
            }
            append(&file, later);
            let scan = reader.collect(&mut store, &file, NOW).unwrap();
            if method == 1 {
                assert_eq!(scan.parsed_bytes, later.len() as u64);
            }
            let mut q = Query::all(NOW);
            q.dimension = Dimension::Project;
            let result = store.analyze(&q).unwrap();
            assert_eq!(result.groups[0].label, "Synthetic");
            assert_eq!(result.usage.total(), 1200);
            q.search = "synthetic";
            assert_eq!(store.analyze(&q).unwrap().usage.total(), 1200);
            groups.push(result.groups);
            store.clear(NOW).unwrap();
            reader.collect(&mut store, &file, NOW).unwrap();
            assert_eq!(
                store
                    .db
                    .query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(groups[0], groups[1]);
        assert_eq!(groups[0], groups[2]);
        assert_eq!(groups[0], groups[3]);
    }
}

#[test]
fn context_only_append_preserves_explicit_projects_and_updates_only_the_fallback() {
    let total = usage(100, 20, 0, 0);
    let initial = token("11:30:00", &total, &total);
    let later = token("11:31:00", &usage(120, 20, 0, 0), &usage(20, 0, 0, 0));
    let context = |name: &str| {
        format!(
            "{}\n",
            json!({"type":"turn_context","payload":{"cwd":format!("/tmp/{name}")}})
        )
    };
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("db"), Source::Codex).unwrap();
        let reader = collector(platform);
        let file = dir.path().join("append.jsonl");
        fs::write(
            &file,
            format!("{META}\n{initial}\n{}{later}\n", context("First")),
        )
        .unwrap();
        reader.collect(&mut store, &file, NOW).unwrap();
        let recorded = events(&store);
        let revision = store.history_revision().unwrap();
        append(&file, context("Second").as_bytes());
        assert_eq!(reader.collect(&mut store, &file, NOW).unwrap().changed, 1);
        assert!(store.history_revision().unwrap() > revision);
        assert_eq!(events(&store), recorded);
        let mut q = Query::all(NOW);
        q.dimension = Dimension::Project;
        for (name, amount) in [("First", 20), ("Second", 100)] {
            q.search = name;
            let result = store.analyze(&q).unwrap();
            assert_eq!(result.groups.len(), 1);
            assert_eq!(result.groups[0].label, name);
            assert_eq!(result.usage.total(), amount);
        }
    }
}

fn projections(store: &Store) -> (u64, u64) {
    store
        .db
        .query_row(
            "SELECT (SELECT count(*) FROM codex_gaps),
        (SELECT count(*) FROM codex_anchors)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn events(store: &Store) -> Vec<UsageEvent> {
    let mut rows = Vec::new();
    store
        .visit_events(|e| {
            rows.push(e);
            Ok(())
        })
        .unwrap();
    rows
}

#[test]
fn clear_drops_gap_evidence_and_keeps_omitted_history_out_of_later_usage() {
    let [full, sparse, prefix] = copies(false);
    for platform in PLATFORMS {
        for through in [NOW, NOW - 29 * 60_000, NOW - 30 * 60_000] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let path = dir.path().join("log.jsonl");
            let mut store = Store::open(&db, Source::Codex).unwrap();
            let reader = collector(platform);
            let before = if through == NOW {
                &sparse
            } else if through == NOW - 29 * 60_000 {
                &prefix
            } else {
                &format!("{}\n", full.lines().take(2).collect::<Vec<_>>().join("\n"))
            };
            fs::write(&path, before).unwrap();
            reader.collect(&mut store, &path, NOW).unwrap();
            store.invalidate_checkpoints().unwrap();
            assert_eq!(projections(&store), (u64::from(through == NOW), 1));
            store.clear(through).unwrap();
            assert_eq!(projections(&store), (0, 0));
            drop(store);
            let mut store = Store::open(&db, Source::Codex).unwrap();
            for (i, body) in [&sparse, &full].into_iter().enumerate() {
                let path = dir.path().join(format!("{i}.jsonl"));
                fs::write(&path, body).unwrap();
                reader.collect(&mut store, &path, NOW).unwrap();
                let expected = if through == NOW {
                    0
                } else if through == NOW - 29 * 60_000 {
                    30
                } else {
                    50
                };
                if i == 1 || through != NOW - 30 * 60_000 {
                    assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), expected);
                    assert_eq!(
                        store.analyze(&Query::all(NOW)).unwrap().usage.total(),
                        expected
                    );
                }
            }
        }
    }
}

#[test]
fn split_and_checkpoint_commit_together_even_across_cancellation() {
    let [full, sparse, _] = copies(false);
    for platform in PLATFORMS {
        for interruption in [Progress::Staged, Progress::AfterCommit] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("db");
            let file = dir.path().join("sparse.jsonl");
            let complete = dir.path().join("full.jsonl");
            fs::write(&file, &sparse).unwrap();
            fs::write(&complete, &full).unwrap();
            let mut store = Store::open(&db, Source::Codex).unwrap();
            let mut reader = collector(platform);
            reader.collect(&mut store, &file, NOW).unwrap();
            let before = events(&store);
            let revision = store.history_revision().unwrap();
            assert_eq!(store.summary(bounds()).unwrap().totals[3].total(), 150);
            reader.lines_per_batch = 1;
            let mut count = 0;
            let result = reader.collect_with(&mut store, &complete, NOW, |stage| {
                if stage == interruption {
                    count += 1;
                    if count == 4 {
                        return Err(Error::Cancelled);
                    }
                }
                Ok(())
            });
            assert!(matches!(result, Err(Error::Cancelled)));
            drop(store);
            let mut store = Store::open(&db, Source::Codex).unwrap();
            if interruption == Progress::Staged {
                assert_eq!(events(&store), before);
                assert_eq!(store.history_revision().unwrap(), revision);
                assert_eq!(projections(&store).0, 1);
            } else {
                assert_partition(&store);
                assert!(store.history_revision().unwrap() > revision);
                assert_eq!(projections(&store).0, 0);
            }
            let scan = reader.collect(&mut store, &complete, NOW).unwrap();
            assert_eq!(
                scan.lines,
                if interruption == Progress::Staged {
                    3
                } else {
                    2
                }
            );
            assert_partition(&store);
        }
    }
}

#[test]
fn a_replayed_sparse_copy_never_widens_migrated_events_or_changes_history() {
    let [full, sparse, _] = copies(false);
    for platform in PLATFORMS {
        let dir = tempfile::tempdir().unwrap();
        let mut reference = Store::open(&dir.path().join("before"), Source::Codex).unwrap();
        let file = dir.path().join("full.jsonl");
        let reader = collector(platform);
        fs::write(&file, &full).unwrap();
        reader.collect(&mut reference, &file, NOW).unwrap();
        let before = events(&reference);
        let mut store = Store::open(&dir.path().join("after"), Source::Codex).unwrap();
        let mut tx = store.begin(store.version().unwrap()).unwrap();
        tx.restore_origin(
            platform.name(),
            if platform == Platform::Mac { 18 } else { 2 },
            "synthetic",
            NOW,
            0,
            None,
        )
        .unwrap();
        for event in &before {
            assert!(tx.event(event).unwrap());
        }
        tx.commit().unwrap();
        let revision = store.history_revision().unwrap();
        for (i, body) in [&sparse, &full].into_iter().enumerate() {
            let path = dir.path().join(format!("{i}.jsonl"));
            fs::write(&path, body).unwrap();
            assert_eq!(reader.collect(&mut store, &path, NOW).unwrap().changed, 0);
            assert_eq!(store.history_revision().unwrap(), revision);
            assert_eq!(events(&store), before);
            assert_eq!(projections(&store), (0, 0));
            assert_partition(&store);
        }
    }
}
