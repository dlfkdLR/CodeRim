//! Exercise the observer and desktop tracker together on real, isolated JSONL files.
use coderim_ingest::{Platform, Source};
use coderim_runtime::activity::{Observer, Phase, Session, Sources, Tracker};
use coderim_storage::Store;
use serde_json::json;
use std::{fs, io::Write, path::PathBuf};

const NOW: i64 = 1_768_478_400_000;
const START: i64 = NOW - 600_000;
const META: &str = "{\"type\":\"session_meta\",\"payload\":{\"id\":\"thread\"}}\n";

fn event(kind: &str, turn: &str, at: i64) -> String {
    format!(
        "{}\n",
        json!({"timestamp":at,"type":"event_msg","payload":{"type":kind,"turn_id":turn}})
    )
}

fn noise(kib: usize) -> String {
    format!(
        "{}\n",
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"x".repeat(kib * 1024)}})
    )
}

struct Monitor {
    _dir: tempfile::TempDir,
    inputs: Sources,
    file: PathBuf,
    observer: Observer,
    tracker: Tracker,
}
impl Monitor {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("sessions/rollout.jsonl");
        fs::create_dir(root.join("sessions")).unwrap();
        Store::open(&root.join("codex.sqlite"), Source::Codex).unwrap();
        fs::write(
            &file,
            format!("{META}{}", event("task_started", "one", START)),
        )
        .unwrap();
        let inputs = Sources {
            platform: Platform::Mac,
            codex: Some(root.to_owned()),
            claude: None,
            opencode: None,
            records: root.to_owned(),
        };
        Self {
            _dir: dir,
            inputs,
            file,
            observer: Observer::default(),
            tracker: Tracker::default(),
        }
    }
    fn append(&self, text: &str) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&self.file)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }
    fn poll(&mut self, at: i64) -> (Vec<Session>, Vec<Phase>) {
        let sessions = self.observer.scan(&self.inputs, at, true).sessions;
        let events = self
            .tracker
            .update(&sessions)
            .iter()
            .map(|s| s.phase)
            .collect();
        assert!(
            self.tracker.update(&sessions).is_empty(),
            "replayed projection"
        );
        (sessions, events)
    }
    fn running(&mut self) {
        let (rows, events) = self.poll(NOW);
        assert!(events.is_empty());
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].phase, rows[0].since_ms), (Phase::Running, START));
    }
}

#[test]
fn long_turn_survives_an_intermediate_scan_then_completes_once() {
    for (kib, count) in [(16, 1), (500, 1), (512, 1), (640, 1), (8, 80)] {
        for scans in [0, 1, 3] {
            let mut watch = Monitor::new();
            watch.running();
            watch.append(&noise(kib).repeat(count));
            for _ in 0..scans {
                watch.running();
            }
            watch.append(&event("task_complete", "one", NOW));
            assert_eq!(
                watch.poll(NOW).1,
                [Phase::Done],
                "{kib} KiB × {count}, {scans} polls"
            );
            assert!(watch.poll(NOW).1.is_empty());
        }
    }
}

#[test]
fn ordered_boundaries_survive_partial_lines_and_oversize_tool_results() {
    let mut watch = Monitor::new();
    watch.running();
    watch.append(&event("task_complete", "different", NOW));
    watch.running();
    watch.append(event("request_user_input", "one", NOW).trim_end());
    watch.running();
    watch.append("\n");
    watch.append(&event("task_complete", "one", NOW));
    watch.append(&event("task_started", "two", NOW));
    watch.append(&event("turn_aborted", "two", NOW));
    watch.append(&event("turn_started", "three", NOW));
    watch.append(&event("turn_completed", "three", NOW));
    watch.append(&noise(640));
    assert_eq!(watch.poll(NOW).1, [Phase::Waiting, Phase::Done]);
    assert!(watch.poll(NOW).1.is_empty());
}

#[test]
fn reset_and_expired_work_never_arm_a_later_completion() {
    for case in [
        "replacement",
        "truncation",
        "missing",
        "rewrite",
        "cutoff",
        "profile",
        "expired",
    ] {
        let mut watch = Monitor::new();
        watch.running();
        let mut at = NOW;
        match case {
            "replacement" => {
                fs::rename(&watch.file, watch.file.with_extension("bak")).unwrap();
                fs::write(&watch.file, META).unwrap();
            }
            "truncation" => fs::write(&watch.file, META).unwrap(),
            "missing" => {
                fs::remove_file(&watch.file).unwrap();
                assert!(watch.poll(NOW).0.is_empty());
                fs::write(&watch.file, META).unwrap();
            }
            "rewrite" => fs::write(&watch.file, format!("{META}{}", noise(1))).unwrap(),
            "cutoff" => {
                Store::open(&watch.inputs.records.join("codex.sqlite"), Source::Codex)
                    .unwrap()
                    .clear(NOW - 1)
                    .unwrap();
            }
            "profile" => {
                let other = watch.inputs.records.join("other");
                fs::create_dir_all(other.join("sessions")).unwrap();
                watch.file = other.join("sessions/rollout.jsonl");
                watch.inputs.codex = Some(other);
                fs::write(&watch.file, META).unwrap();
            }
            "expired" => at = START + 6 * 3_600_000 + 1,
            _ => unreachable!(),
        }
        watch.append(&event("task_complete", "one", at));
        assert!(watch.poll(at).1.is_empty(), "{case}");
    }
}

#[test]
fn multi_pass_output_is_bounded_and_a_cold_observer_catches_up_without_replaying_stops() {
    let mut warm = Monitor::new();
    warm.running();
    warm.append(&noise(3600));
    let mut cold = Observer::default();
    let mut tracker = Tracker::default();
    for i in 0..6 {
        let rows = cold.scan(&warm.inputs, NOW, i == 0).sessions;
        assert!(tracker.update(&rows).is_empty());
        if i == 0 {
            assert!(rows.is_empty());
        }
        if i == 5 {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].since_ms, START);
        }
    }
    warm.append(&event("task_complete", "one", NOW));
    for _ in 0..3 {
        warm.running();
    }
    assert_eq!(warm.poll(NOW).1, [Phase::Done]);
    assert!(warm.poll(NOW).1.is_empty());
    assert_eq!(
        tracker
            .update(&cold.scan(&warm.inputs, NOW, false).sessions)
            .len(),
        1
    );
    assert!(
        tracker
            .update(&Observer::default().scan(&warm.inputs, NOW, true).sessions)
            .is_empty()
    );
}

#[test]
fn changes_and_cancellation_during_scan_do_not_commit_provisional_terminal_events() {
    for cancel in [true, false] {
        let mut watch = Monitor::new();
        watch.running();
        watch.append(&event("task_complete", "one", NOW));
        watch.append(&noise(800));
        let calls = std::cell::Cell::new(0);
        let file = watch.file.clone();
        let interrupted = watch.observer.scan_while(&watch.inputs, NOW, false, || {
            let count = calls.get() + 1;
            calls.set(count);
            if count == 8 && !cancel {
                writeln!(
                    fs::OpenOptions::new().append(true).open(&file).unwrap(),
                    "{{}}"
                )
                .unwrap();
            }
            !cancel || count < 8
        });
        assert!(calls.get() >= 8);
        assert!(watch.tracker.update(&interrupted.sessions).is_empty());
        assert_eq!(watch.poll(NOW).1, [Phase::Done]);
        assert!(watch.poll(NOW).1.is_empty());
    }
}

#[test]
fn chunk_splits_duplicate_boundaries_and_identity_changes() {
    let mut watch = Monitor::new();
    watch.running();
    let mut filler = " ".repeat(64 * 1024 - 26);
    filler.push('\n');
    watch.append(&filler);
    watch.append(&event("task_complete", "one", NOW));
    watch.append(&event("task_started", "one", NOW));
    watch.append(&event("task_complete", "one", NOW));
    assert_eq!(watch.poll(NOW).1, [Phase::Done]);
    for case in ["database", "session", "middle"] {
        let mut watch = Monitor::new();
        watch.running();
        match case {
            "database" => {
                let db = watch.inputs.records.join("codex.sqlite");
                fs::rename(&db, db.with_extension("old")).unwrap();
                Store::open(&db, Source::Codex).unwrap();
            }
            "session" => watch.append(&META.replace("thread", "other")),
            "middle" => {
                watch.append(&noise(90));
                watch.running();
                let old = fs::read_to_string(&watch.file).unwrap();
                fs::write(&watch.file, old.replace("task_started", "task_aborted")).unwrap();
            }
            _ => unreachable!(),
        }
        watch.append(&event("task_complete", "one", NOW));
        assert!(watch.poll(NOW).1.is_empty(), "{case}");
    }
}
