//! Controlled writer after staging, before the commit becomes visible.
#![forbid(unsafe_code)]
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::{Platform, Source};
use coderim_storage::{Collector, Error, Progress, Store};
use jiff::tz::TimeZone;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

const MB: u64 = 1 << 20;
const READER: Collector<'static> = Collector {
    platform: Platform::Mac,
    project_key: b"synthetic",
    lines_per_batch: 4096,
};
fn fixture(path: &Path, bytes: u64) {
    let mut file = fs::File::create(path).unwrap();
    write!(file, "{METADATA}{FIRST}").unwrap();
    let mut left = bytes as usize - FIRST.len() - METADATA.len();
    let mut block = vec![b' '; 1024 * 1024 - 64];
    block[..2].copy_from_slice(b"{}");
    while left > 0 {
        let n = left.min(block.len());
        file.write_all(&block[..n - 1]).unwrap();
        file.write_all(b"\n").unwrap();
        left -= n;
    }
    assert_eq!(file.metadata().unwrap().len(), bytes);
}

fn append(path: &Path, text: &str) {
    OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn growing(size: u64, round: u32) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("growing.jsonl");
    let db = root.path().join("usage.sqlite");
    fixture(&path, size);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    for n in 1..=4 {
        let mut staged = false;
        let mut verified = 0;
        let now = Instant::now();
        let value = READER.collect_with(&mut store, &path, NOW, |step| {
            if step == Progress::Staged && n < 4 && !staged {
                append(&path, if n == 1 { NEXT } else { "{}\n" });
                staged = true;
            }
            if staged && step == Progress::Verifying {
                verified += 1;
            }
            Ok(())
        });
        let ns = now.elapsed().as_nanos();
        let status = match value {
            Ok(scan) if n < 4 && scan.incomplete => "prefix",
            Ok(_) if n == 4 => "complete",
            Err(Error::SourceChanged) if n < 4 => "retry",
            _ => panic!("unhandled {value:?}"),
        };
        let events = store.event_count().unwrap();
        let usage = store
            .summary(Bounds::at(NOW, TimeZone::UTC, WeekStart::Monday).unwrap())
            .unwrap();
        let total = usage.totals[3].total();
        if n == 4 {
            assert_eq!((events, total), (2, 1350));
        }
        if status == "prefix" {
            assert_eq!((events, total), if n == 1 { (1, 1200) } else { (2, 1350) });
        }
        println!("{size},{round},{n},{status},{ns},{events},{total},{verified}");
        drop(store);
        store = Store::open(&db, Source::Codex).unwrap();
    }
    let repeat = READER.collect(&mut store, &path, NOW).unwrap();
    assert_eq!(
        (repeat.changed, repeat.parsed_bytes, repeat.verified_bytes),
        (0, 0, 0)
    );
}

fn fault(action: &str) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("original.jsonl");
    let db = root.path().join("usage.sqlite");
    fixture(&path, 66 * MB);
    let mut store = Store::open(&db, Source::Codex).unwrap();
    let mut staged = false;
    let value = READER.collect_with(&mut store, &path, NOW, |step| {
        if step == Progress::BeforeCommit && action == "clear" {
            Store::open(&db, Source::Codex)?.clear(NOW)?;
        }
        if step == Progress::Staged && !staged {
            staged = true;
            match action {
                "edit" => {
                    let mut f = OpenOptions::new().write(true).open(&path)?;
                    f.seek(SeekFrom::Start(32 * MB))?;
                    f.write_all(b"X")?;
                    append(&path, NEXT);
                }
                "shrink" => fs::write(&path, b"{}\n")?,
                "replace" => {
                    let next = root.path().join("second.jsonl");
                    fs::copy(&path, &next)?;
                    append(&next, NEXT);
                    fs::rename(next, &path)?;
                }
                "delete" => fs::remove_file(&path)?,
                "cancel" => return Err(Error::Cancelled),
                "no-space" => return Err(Error::Io(std::io::ErrorKind::StorageFull.into())),
                other => panic!("{other}"),
            }
        }
        Ok(())
    });
    assert!(value.is_err(), "{action}: {value:?}");
    assert_eq!(store.event_count().unwrap(), 0, "{action}");
    if action == "clear" {
        assert!(matches!(value, Err(Error::Conflict)));
        READER.collect(&mut store, &path, NOW).unwrap();
        assert_eq!(store.event_count().unwrap(), 0);
    }
    eprintln!("rollback verified for {action}");
}

fn main() {
    println!("bytes,run,attempt,status,nanoseconds,events,tokens,post_stage_chunks");
    for (i, size) in [64 * MB - 1, 64 * MB, 64 * MB + 1, 66 * MB]
        .into_iter()
        .enumerate()
    {
        for round in 1..=if i == 3 { 6 } else { 1 } {
            growing(size, round);
        }
    }
    for action in [
        "edit", "shrink", "replace", "delete", "cancel", "clear", "no-space",
    ] {
        fault(action);
    }
}
const NOW: i64 = 1_768_478_400_000;
const METADATA: &str = "{\"type\":\"session_meta\",\"payload\":{\"id\":\"id1\",\"model\":\"gpt-5.5\",\"cwd\":\"/private/Orion\"}}\n";
const FIRST: &str = "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-15T11:00:00Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"output_tokens\":200},\"total_token_usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"output_tokens\":200}}}}\n";
const NEXT: &str = "{\"type\":\"event_msg\",\"timestamp\":\"2026-01-15T11:30:00Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"input_tokens\":100,\"cached_input_tokens\":0,\"output_tokens\":50},\"total_token_usage\":{\"input_tokens\":1100,\"cached_input_tokens\":400,\"output_tokens\":250}}}}\n";
