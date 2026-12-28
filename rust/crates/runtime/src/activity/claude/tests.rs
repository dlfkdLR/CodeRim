use super::*;
use crate::activity::Tracker;
use serde_json::json;
use std::io::Write;

const NOW: i64 = 2_000_000_000_000;

#[cfg(target_os = "macos")]
#[test]
fn swift_monitor_common_state_at_240_polls() {
    // ef7b4adc Scripts/rust_migration/claude-monitor-poll. The 125 registry
    // permutations are generated here. The other inputs and expected common
    // fields were projected from the isolated Swift run, with large padding
    // compacted. Unknown activity is idle for the ring, never a completion.
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        time::{Duration, UNIX_EPOCH},
    };
    let mut steps = include_str!("fixtures/polls.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let mut combinations = Vec::new();
    for (i, tempo) in [
        None,
        Some("blocked"),
        Some("active"),
        Some("idle"),
        Some("other"),
    ]
    .into_iter()
    .enumerate()
    {
        for (j, status) in [
            None,
            Some("idle"),
            Some("waiting"),
            Some("busy"),
            Some("other"),
        ]
        .into_iter()
        .enumerate()
        {
            let phases = match i {
                1 => ["waiting"; 5],
                2 => ["busy", "busy", "waiting", "busy", "busy"],
                _ => ["idle", "idle", "waiting", "busy", "idle"],
            };
            for entry in [
                None,
                Some("local-agent"),
                Some("claude-desktop"),
                Some("claude-desktop-3p"),
                Some("claude-vscode"),
            ] {
                let meta = json!({"pid":std::process::id(),"cwd":"/fixture/é","statusUpdatedAt":NOW,
                    "waitingFor":"first","needs":"second","tempo":tempo,"status":status,"entrypoint":entry});
                combinations.push(json!({"action":"replace","path":"sessions/fixture.json","text":meta.to_string(),"state":phases[j],"title":"é"}));
            }
        }
    }
    steps.splice(63..63, combinations);
    assert_eq!(steps.len(), 240);
    let root = tempfile::tempdir().unwrap();
    let mut monitor = Monitor::default();
    let now = jiff::Timestamp::now().as_second();
    let date = |n| {
        jiff::Timestamp::from_second(n)
            .unwrap()
            .strftime("%a %b %e %H:%M:%S %Y")
            .to_string()
    };
    for (index, step) in steps.iter().enumerate() {
        let path = root.path().join(step["path"].as_str().unwrap_or("unused"));
        let mut data = step["text"]
            .as_str()
            .unwrap_or("")
            .replace("__PID__", &std::process::id().to_string())
            .replace("__PROCESS_START__", &date(now))
            .replace("__RECYCLED_START__", &date(now - 310));
        for n in [65525, 1048531, 1048532] {
            let key = format!("__PAD{n}__");
            if data.contains(&key) {
                data = data.replace(&key, &" ".repeat(n));
            }
        }
        for n in [4096, 4097] {
            let key = format!("__LONG{n}__");
            if data.contains(&key) {
                data = data.replace(&key, &"x".repeat(n));
            }
        }
        let action = step["action"].as_str().unwrap();
        let offset = step["offset_ms"].as_i64().unwrap_or(0);
        match action {
            "write" | "replace" => {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                if action == "replace" {
                    coderim_contracts::write_atomic(&path, data.as_bytes()).unwrap();
                } else {
                    fs::write(&path, data.as_bytes()).unwrap();
                }
            }
            "append" => fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(data.as_bytes())
                .unwrap(),
            "remove" if path.is_dir() && !path.is_symlink() => fs::remove_dir(&path).unwrap(),
            "remove" => fs::remove_file(&path).unwrap(),
            "directory" => fs::create_dir(&path).unwrap(),
            "deny" => fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap(),
            "restore" => fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap(),
            "link" => symlink(root.path().join(data), &path).unwrap(),
            "restart" => monitor = Monitor::default(),
            "poll" | "age" => (),
            _ => panic!("unknown operation"),
        }
        if let Some(stamp) = step["stamp"]
            .as_u64()
            .or_else(|| (action == "age").then_some(0))
        {
            let at = UNIX_EPOCH
                + Duration::from_millis((NOW - offset) as u64)
                + Duration::from_nanos(stamp);
            fs::File::open(&path).unwrap().set_modified(at).unwrap();
        }
        // The reference's child freshness clock is independent of the injected
        // parent linger clock. Age steps move the child mtime only.
        let check = NOW + if action == "age" { 0 } else { offset };
        let result = monitor.scan(root.path(), Platform::Mac, check, None, &|| true);
        assert_eq!(
            result.len(),
            usize::from(step["state"].is_string()) + usize::from(step["child"].is_string()),
            "step {index}"
        );
        if let Some(parent) = result.first() {
            let state = match parent.phase {
                Phase::Running => "busy",
                Phase::Waiting => "waiting",
                _ => "idle",
            };
            assert_eq!(state, step["state"], "step {index}");
            assert_eq!(parent.fast, step["fast"].as_bool(), "step {index}");
            // Keep the five deliberate display differences explicit. A root
            // path is hidden, blank names fall back to the folder, and
            // oversized labels are capped at 160 characters.
            let title = step["displayTitle"]
                .as_str()
                .or_else(|| step["title"].as_str())
                .unwrap();
            assert_eq!(parent.title, title, "step {index}");
            if let Some(child) = result.get(1) {
                assert_eq!(child.parent.as_deref(), Some(parent.key.as_str()));
                assert_eq!(child.title, step["child"], "step {index}");
            }
        }
    }
}

#[test]
fn newest_live_process_wins_over_latest_old_status_and_recycled_ids() {
    let mut items = BTreeMap::new();
    for (pid, started, observed) in [(91, 120, 250), (90, 100, 280), (88, 80, 300)] {
        let process = Process {
            pid,
            parent: 5,
            started,
        };
        let reg = json!({"sessionId":"same","cwd":"/project","status":"busy","updatedAt":observed});
        choose(
            &mut items,
            Registration::new(&reg, process, Platform::Mac).unwrap(),
        );
    }
    assert_eq!(items.len(), 1);
    assert_eq!(items.values().next().unwrap().process.pid, 91);
}

struct Probe {
    root: tempfile::TempDir,
    log: PathBuf,
    monitor: Monitor,
    tracker: Tracker,
}
impl Probe {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let log = root.path().join("projects/-fixture/chat.jsonl");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::create_dir_all(root.path().join("sessions")).unwrap();
        fs::write(&log, "").unwrap();
        let p = Self {
            root,
            log,
            monitor: Monitor::default(),
            tracker: Tracker::default(),
        };
        p.register(Some("busy"), -3_000);
        p
    }
    fn register(&self, status: Option<&str>, offset: i64) {
        let meta = json!({"pid":std::process::id(),"sessionId":"chat","status":status,
            "name":"qa-3d","statusUpdatedAt":NOW+offset,"cwd":"/fixture"});
        fs::write(
            self.root.path().join("sessions/self.json"),
            meta.to_string(),
        )
        .unwrap();
    }
    fn append(&self, value: &str) {
        fs::OpenOptions::new()
            .append(true)
            .open(&self.log)
            .unwrap()
            .write_all(value.as_bytes())
            .unwrap();
    }
    fn poll(&mut self, at: i64, phase: Phase, stops: &[Phase]) -> Vec<Session> {
        let rows = self
            .monitor
            .scan(self.root.path(), Platform::Mac, NOW + at, None, &|| true);
        assert_eq!(rows[0].phase, phase, "poll {at}");
        let events = self.tracker.update(&rows);
        assert_eq!(
            events.iter().map(|item| item.phase).collect::<Vec<_>>(),
            stops,
            "stops at {at}"
        );
        assert!(self.tracker.update(&rows).is_empty());
        rows
    }
}

fn end(offset: i64) -> String {
    format!(
        "{}\n",
        json!({"type":"system","subtype":"turn_duration","timestamp":NOW+offset})
    )
}

fn start(offset: i64) -> String {
    format!(
        "{}\n",
        json!({"type":"user","timestamp":NOW+offset,"message":{"content":"work"}})
    )
}

#[test]
fn pending_records_rotation_stops_restarts_and_waiting_are_not_replayed() {
    use Phase::*;
    let mut p = Probe::new();
    p.poll(0, Running, &[]);
    p.append(&end(-3000));
    p.append("{\"type\":\"system\",\"subtype\":\"turn_duration\"}\n");
    p.append("{\"type\":\"continued-in\",\"isSidechain\":true,\"timestamp\":2000000000000}\n");
    p.append("{\"type\":\"continued-in\",\"sessionId\":\"other\",\"timestamp\":2000000000000}\n");
    p.append(
        "{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"timestamp\":2000000000000}\n",
    );
    for kind in ["tool_use", "thinking", "redacted_thinking"] {
        p.append(&format!("{}\n",json!({"type":"assistant","timestamp":NOW,"message":{"stop_reason":"end_turn","content":[{"type":kind}]}})));
    }
    p.append(end(1).trim_end());
    p.poll(1, Running, &[]);
    p.append("\n");
    p.poll(2, Done, &[Done]);
    p.append(&end(1));
    p.poll(3, Done, &[]);
    p.append(&start(4));
    p.poll(4, Running, &[]);
    p.append(&(end(5) + &start(6)));
    p.poll(6, Running, &[Done]);
    p.register(Some("waiting"), 7);
    p.poll(7, Waiting, &[Waiting]);
    p.append(&end(8));
    p.poll(8, Done, &[]);
    p.register(Some("busy"), 9);
    p.poll(9, Running, &[]);
    p.append(&format!(
        "{}\n",
        json!({"type":"continued-in","timestamp":NOW+10})
    ));
    p.poll(10, Stopped, &[]);
    p.append(&end(11));
    p.poll(11, Stopped, &[]);
    p.register(Some("busy"), 12);
    p.poll(12, Running, &[]);
    coderim_contracts::write_atomic(&p.log, end(13).as_bytes()).unwrap();
    p.poll(13, Done, &[]);
    fs::write(&p.log, "").unwrap();
    p.poll(14, Running, &[]);
    fs::remove_file(&p.log).unwrap();
    p.poll(15, Running, &[]);
    fs::write(&p.log, end(13)).unwrap();
    p.poll(16, Done, &[]);
    p.monitor = Monitor::default();
    p.poll(17, Done, &[]);
}

#[test]
fn title_changes_and_live_children_stay_with_their_running_parent_only() {
    use Phase::*;
    let mut p = Probe::new();
    p.append("{\"type\":\"ai-title\",\"aiTitle\":\"Auto\"}\n");
    p.append("{\"type\":\"custom-title\",\"customTitle\":\"Mine\"}\n");
    let root = p.log.with_extension("").join("subagents");
    fs::create_dir_all(&root).unwrap();
    let write = |id: &str, done: bool| {
        let log = root.join(format!("agent-{id}.jsonl"));
        fs::write(&log, "{}\n").unwrap();
        fs::File::open(log)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(NOW as u64))
            .unwrap();
        fs::write(
            root.join(format!("agent-{id}.meta.json")),
            json!({"description":id,"finished":done,"startedAt":NOW}).to_string(),
        )
        .unwrap();
    };
    write("one", false);
    write("two", false);
    let first = p.poll(0, Running, &[]);
    assert_eq!(first.len(), 3);
    assert_eq!(first[0].title, "Mine");
    assert!(
        first[1..]
            .iter()
            .all(|s| s.parent.as_ref() == Some(&first[0].key)
                && s.owner.is_none()
                && s.id.is_empty())
    );
    assert_eq!(first, p.poll(1, Running, &[]));
    write("one", true);
    assert_eq!(p.poll(2, Running, &[]).len(), 2);
    write("one", false);
    assert_eq!(p.poll(3, Running, &[]), first);
    p.append("{\"type\":\"custom-title\",\"customTitle\":null}\n");
    assert_eq!(p.poll(4, Running, &[])[0].title, "Auto");
    p.register(Some("waiting"), 5);
    assert_eq!(p.poll(5, Waiting, &[Waiting]).len(), 1);
    p.register(Some("busy"), 6);
    assert_eq!(p.poll(6, Running, &[]).len(), 3);
    p.append(&end(7));
    assert_eq!(p.poll(7, Done, &[Done]).len(), 1);
    p.monitor.hide_names = true;
    p.register(Some("busy"), 8);
    assert!(p.poll(8, Running, &[]).iter().all(|s| s.title.is_empty()));
}

#[test]
fn a_new_registration_cannot_hide_a_prior_turn_end_or_inherit_an_unrelated_stop() {
    use Phase::*;
    let mut p = Probe::new();
    let register = |p: &Probe, at: i64, turn: &str| {
        let meta = json!({"pid":std::process::id(),"sessionId":"chat","status":"busy",
            "turnId":turn,"statusUpdatedAt":NOW+at,"cwd":"/fixture"});
        fs::write(p.root.path().join("sessions/self.json"), meta.to_string()).unwrap();
    };
    register(&p, 0, "one");
    p.poll(0, Running, &[]);
    let finish = |at: i64, turn: &str| {
        format!(
            "{}\n",
            json!({"type":"system","subtype":"turn_duration","timestamp":NOW+at,"turnId":turn})
        )
    };
    p.append(&finish(1, "one"));
    p.append(&start(2));
    register(&p, 2, "two");
    p.poll(2, Running, &[Done]);
    p.append(&finish(3, "other"));
    p.poll(3, Running, &[]);
    p.append(&start(4));
    p.append(&finish(5, "two"));
    p.poll(5, Done, &[Done]);
    p.poll(6, Done, &[]);
}

#[test]
fn a_cold_backward_title_pass_and_foreign_turn_do_not_rearm_a_stop() {
    let mut p = Probe::new();
    p.append("{\"type\":\"custom-title\",\"customTitle\":\"First title\"}\n");
    p.append(&end(-1));
    p.append(&"\n".repeat(2 * 1024 * 1024 + 16));
    p.poll(0, Phase::Running, &[]);
    assert_eq!(p.poll(1, Phase::Done, &[])[0].title, "First title");
    p.poll(2, Phase::Done, &[]);
    let meta = json!({"pid":std::process::id(),"sessionId":"chat","status":"busy",
        "turnId":"current","statusUpdatedAt":NOW+3,"cwd":"/fixture"});
    fs::write(p.root.path().join("sessions/self.json"), meta.to_string()).unwrap();
    p.poll(3, Phase::Running, &[]);
    for (t, token) in [(4, "other"), (5, "bad/turn"), (6, "current")] {
        p.append(&format!(
            "{}\n",
            json!({"type":"system","subtype":"turn_duration","timestamp":NOW+t,"turnId":token})
        ));
        if token == "current" {
            p.poll(t, Phase::Done, &[Phase::Done]);
        } else {
            p.poll(t, Phase::Running, &[]);
        }
    }
}
