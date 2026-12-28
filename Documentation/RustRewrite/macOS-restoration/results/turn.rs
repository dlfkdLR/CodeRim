use coderim_ingest::{Platform, Source};
use coderim_runtime::activity::{Observer, Sources, Tracker};
use coderim_storage::Store;
use std::{fs, io::Write, path::PathBuf, time::Instant};

// Standalone probe for a temporary copy of either runtime.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().unwrap());
    let epoch = args.next().unwrap().parse::<i64>()? * 1000;
    if epoch == 0 {
        use coderim_contracts::{Profile, read_snapshot};
        use jiff::{Timestamp, tz::TimeZone};
        let mut data = read_snapshot(&base.join("new-2.json"), Profile::Mac)?;
        let get = |s: &coderim_contracts::Snapshot| {
            s.providers
                .iter()
                .find(|p| p.id == "codex")
                .unwrap()
                .local_usage
                .as_ref()
                .unwrap()
                .clone()
        };
        let check = get(&data).updated_at.unwrap().as_millisecond();
        for age in [299, 300, 301] {
            let now = Timestamp::from_millisecond(check + age * 1000)?;
            data.generated_at = now;
            let row = get(&data
                .clone()
                .evaluated(Profile::Mac, now, &TimeZone::system()));
            println!("{age} {:?}", row.state);
        }
        return Ok(());
    }
    let records = base.join("records");
    fs::create_dir_all(&records)?;
    Store::open(&records.join("codex.sqlite"), Source::Codex)?;
    let mut cases: Vec<_> = fs::read_dir(&base)?
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .filter(|task| task.starts_with("p-"))
        .collect();
    cases.sort();
    for task in cases {
        let root = base.join(&task);
        let sources = Sources {
            platform: Platform::Mac,
            codex: Some(root.clone()),
            claude: None,
            opencode: None,
            records: records.clone(),
        };
        let mut observer = Observer::default();
        let mut tracker = Tracker::default();
        let file = root.join("sessions/log.jsonl");
        for step in 0..4 {
            if step < 3 {
                let bytes = fs::read(root.join(format!("{step}.part")))?;
                if step == 0 {
                    fs::write(&file, bytes)?;
                } else {
                    fs::OpenOptions::new()
                        .append(true)
                        .open(&file)?
                        .write_all(&bytes)?;
                }
            }
            if step == 1 && task.ends_with("-skip") {
                continue;
            }
            let now = epoch + 4000 * step;
            let start = Instant::now();
            let read = observer.scan(&sources, now, step == 0);
            let events = tracker.update(&read.sessions);
            let ns = start.elapsed().as_nanos();
            let phase = read
                .sessions
                .first()
                .map(|s| format!("{:?}", s.phase))
                .unwrap_or("missing".into());
            println!("{task} {step} {phase} {} {ns}", events.len());
        }
    }
    Ok(())
}
