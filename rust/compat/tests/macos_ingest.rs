//! The Swift reference captured these source IDs before Rust was built.
//! Reimport must produce the same primary keys, including exclusion IDs.

use coderim_compat::REFERENCE_TIME;
use coderim_ingest::{Checkpoint, Context, Platform, Source, read_batch_for};
use std::collections::BTreeSet;

#[test]
fn swift_v18_replay_preserves_event_and_project_ids() {
    for (source, sql, paths, image_count, issues) in [
        (
            Source::Codex,
            include_str!("../baseline/macos/codex.sql"),
            [
                (
                    "current.jsonl",
                    include_bytes!("../baseline/macos/inputs/codex/current.jsonl").as_slice(),
                ),
                (
                    "history.jsonl",
                    include_bytes!("../baseline/macos/inputs/codex/history.jsonl").as_slice(),
                ),
            ],
            1,
            1,
        ),
        (
            Source::Claude,
            include_str!("../baseline/macos/claude.sql"),
            [
                (
                    "parent.jsonl",
                    include_bytes!("../baseline/macos/inputs/claude/parent.jsonl").as_slice(),
                ),
                (
                    "agent-test.jsonl",
                    include_bytes!("../baseline/macos/inputs/claude/agent-test.jsonl").as_slice(),
                ),
            ],
            0,
            0,
        ),
    ] {
        let mut observed = BTreeSet::new();
        let mut images = 0;
        let mut evidence = 0;
        let mut exclusions = BTreeSet::new();
        for (filename, mut reader) in paths {
            let context = Context {
                source,
                filename,
                project_key: &(0..32).collect::<Vec<u8>>(),
                cutoff_ms: Some(1_766_188_800_000),
                now_ms: REFERENCE_TIME
                    .parse::<jiff::Timestamp>()
                    .unwrap()
                    .as_millisecond(),
            };
            let batch = read_batch_for(
                &mut reader,
                &Checkpoint::default(),
                &context,
                256,
                Platform::Mac,
            )
            .unwrap();
            assert!(reader.is_empty() && !batch.incomplete);
            for event in batch.events {
                let line = sql
                    .lines()
                    .find(|line| {
                        line.starts_with("INSERT INTO usage_events ") && line.contains(&event.id)
                    })
                    .expect("event key changed");
                assert!(line.contains(event.session_id.as_ref().unwrap()));
                assert!(line.contains(event.project_id.as_ref().unwrap()));
                assert!(line.contains(&format!(
                    ", {}, {}, {}, ",
                    event.usage.input, event.usage.cached, event.usage.output
                )));
                observed.insert(event.id);
            }
            images += batch.images.iter().map(|image| image.count).sum::<i64>();
            evidence += batch.evidence.len();
            exclusions.extend(batch.excluded_ids);
        }
        assert_eq!(
            observed.len(),
            sql.matches("INSERT INTO usage_events ").count()
        );
        assert_eq!(images, image_count);
        assert_eq!(evidence, issues);
        assert_eq!(
            exclusions.len(),
            sql.matches("INSERT INTO claude_message_exclusions ")
                .count()
        );
        for id in exclusions {
            assert!(sql.contains(&id));
        }
    }
}
