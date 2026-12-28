//! End-to-end collector benchmark. Inputs are created by the shared fixture
//! generator, never taken from a user's actual log directory.
#![forbid(unsafe_code)]
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_storage::{Collector, Store};
use jiff::tz::TimeZone;
use serde_json::{Map, Value};
use std::{fs, io::Write, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let output = PathBuf::from(args.next().ok_or("missing benchmark destination")?);
    let root = output.parent().ok_or("missing benchmark input")?;
    let count: i64 = args
        .next()
        .and_then(|s| s.to_str()?.parse().ok())
        .ok_or("missing count")?;
    fs::create_dir(&output)?;
    let log = output.join("stress.jsonl");
    fs::copy(root.join("codex/stress.jsonl"), &log)?;
    let mut db = Store::open(&output.join("usage.sqlite"), Source::Codex)?;
    let bounds = Bounds::at(1_768_478_400_000, TimeZone::UTC, WeekStart::Monday)?;
    let key: Vec<u8> = (0..32).collect();
    let collector = Collector::new(&key);
    let mut metrics = Map::<String, Value>::new();
    for step in ["initial", "replay", "append"] {
        if step == "append" {
            fs::OpenOptions::new()
                .append(true)
                .open(&log)?
                .write_all(&fs::read(root.join("append"))?)?;
        }
        let timer = Instant::now();
        let scan = collector.collect(&mut db, &log, bounds.now_ms)?;
        let summary = db.summary(bounds)?;
        metrics.insert(
            format!("{step}_seconds"),
            timer.elapsed().as_secs_f64().into(),
        );
        let n = count + i64::from(step == "append");
        for usage in summary.totals {
            assert_eq!((usage.input, usage.cached, usage.output), (n, n / 2, n / 4));
        }
        assert_eq!(db.event_count()?, n as u64);
        if step != "initial" {
            metrics.insert(format!("{step}_processed_bytes"), scan.parsed_bytes.into());
            metrics.insert(
                format!("{step}_fingerprint_bytes"),
                scan.verified_bytes.into(),
            );
        }
        if step == "replay" {
            assert_eq!((scan.parsed_bytes, scan.verified_bytes), (0, 0))
        }
    }
    println!("{}", Value::Object(metrics));
    Ok(())
}
