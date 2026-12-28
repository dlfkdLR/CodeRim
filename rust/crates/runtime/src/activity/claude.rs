//! A parent must belong to a live registration. All cursors are transient
//! and scoped to a single Observer, profile and process generation.
mod transcript;
use super::{LINGER, Phase, Session, SessionOwner, TurnChanges, file_time_ms, safe, timestamp_ms};
use coderim_contracts::read_bounded;
use coderim_ingest::{Platform, Source, claude_agent_key, session_key};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
#[cfg(test)]
pub(super) use transcript::phase;
use transcript::{Cursor, Event};

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);
const CHILD_RECENT: i64 = 120_000;

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn component(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && !matches!(id, "." | "..")
        && !id.contains(['/', '\\', ':'])
        && !id.contains(char::is_control)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Process {
    pid: u32,
    parent: u32,
    started: u64,
}

struct Registration {
    process: Process,
    registered: Option<i64>,
    cwd: String,
    session: Session,
    status: Option<i64>,
    turn: Option<String>,
}

fn turn(value: &Value) -> Option<String> {
    value
        .get("turnId")
        .or_else(|| value.get("turn_id"))?
        .as_str()
        .filter(|s| component(s))
        .map(String::from)
}

fn process_time(text: &str) -> Option<i64> {
    let clean = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
    let date = jiff::civil::DateTime::strptime("%a %b %d %H:%M:%S %Y", clean).ok()?;
    Some(
        date.to_zoned(jiff::tz::TimeZone::UTC)
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

impl Registration {
    fn new(meta: &Value, process: Process, platform: Platform) -> Option<Self> {
        let cwd = meta["cwd"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0'))?;
        let registered = timestamp_ms(&meta["startedAt"])
            .or_else(|| meta["procStart"].as_str().and_then(process_time));
        if registered.is_some_and(|at| process.started.abs_diff((at.max(0) / 1000) as u64) > 120) {
            return None;
        }
        let status =
            timestamp_ms(&meta["statusUpdatedAt"]).or_else(|| timestamp_ms(&meta["updatedAt"]));
        let at = status.or(registered);
        let Process {
            pid,
            parent,
            started,
        } = process;
        let current = at.is_some_and(|at| (at.max(0) / 1000) as u64 >= started);
        let owner = (current && started > 0 && pid > 1 && parent > 1 && parent != pid).then_some(
            SessionOwner {
                pid,
                parent,
                started,
            },
        );
        let phase = match (meta["tempo"].as_str(), meta["status"].as_str()) {
            (Some("blocked"), _) | (_, Some("waiting")) => Phase::Waiting,
            (Some("active"), _) | (_, Some("busy")) => Phase::Running,
            (Some("idle"), _) | (_, Some("idle")) => Phase::Done,
            _ => Phase::Unknown,
        };
        // Never use a generated identity to locate a transcript.
        let id = match meta.get("sessionId") {
            None | Some(Value::Null) => "",
            Some(value) => value.as_str().filter(|s| component(s))?,
        };
        let key = if id.is_empty() {
            session_key(
                Source::Claude,
                &format!("process/{pid}/{started}"),
                platform,
            )
        } else {
            session_key(Source::Claude, id, platform)
        };
        let title = meta["name"]
            .as_str()
            .map(safe)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                safe(
                    cwd.trim_end_matches(['/', '\\'])
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or_default(),
                )
            });
        Some(Self {
            process,
            registered,
            cwd: cwd.into(),
            status,
            turn: turn(meta),
            session: Session {
                provider: "claude",
                owner,
                id: id.into(),
                key,
                title,
                phase,
                since_ms: at.unwrap_or_else(|| (started as i64).saturating_mul(1000)),
                ..Default::default()
            },
        })
    }

    fn rank(&self) -> (u64, Option<i64>, Option<i64>, u32) {
        (
            self.process.started,
            self.registered,
            self.status,
            self.process.pid,
        )
    }

    fn resolve(&self, log: Option<&Event>) -> (Phase, i64) {
        let state = (self.session.phase, self.session.since_ms);
        let Some(event) = log else { return state };
        if state.0 == Phase::Unknown {
            return (event.phase, event.at.unwrap_or(state.1));
        }
        // Equality or an absent ordering witness favors the registration.
        let later = event
            .at
            .zip(self.status.or(self.registered))
            .is_some_and(|(a, b)| a > b);
        if matches!(state.0, Phase::Running | Phase::Waiting)
            && later
            && (matches!(event.phase, Phase::Done | Phase::Stopped)
                || event.restarted_after.is_some_and(|at| at > state.1))
            && !self
                .turn
                .as_ref()
                .zip(event.turn.as_ref())
                .is_some_and(|(a, b)| a != b)
        {
            (event.phase, event.at.unwrap_or(state.1))
        } else {
            state
        }
    }
}

fn live_registrations(
    root: &Path,
    platform: Platform,
    keep_running: &impl Fn() -> bool,
) -> BTreeMap<String, Registration> {
    let mut live = BTreeMap::new();
    let folder = root.join("sessions");
    if !directory(root) || !directory(&folder) {
        return live;
    }
    let Ok(files) = fs::read_dir(folder) else {
        return live;
    };
    let mut candidates = Vec::new();
    for path in files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .take(512)
    {
        if !keep_running() {
            return live;
        }
        let Some(meta) = read_bounded(&path, 65536)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            continue;
        };
        let Some(pid) = meta["pid"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .filter(|p| (1..=i32::MAX as u32).contains(p))
        else {
            continue;
        };
        candidates.push((Pid::from_u32(pid), meta));
    }
    if candidates.is_empty() {
        return live;
    }
    let mut system = System::new();
    let ids = candidates.iter().map(|(pid, _)| *pid).collect::<Vec<_>>();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&ids),
        true,
        ProcessRefreshKind::nothing(),
    );
    for (pid, meta) in candidates {
        let Some(process) = system.process(pid) else {
            continue;
        };
        let identity = Process {
            pid: pid.as_u32(),
            parent: process.parent().map_or(0, Pid::as_u32),
            started: process.start_time(),
        };
        if let Some(candidate) = Registration::new(&meta, identity, platform) {
            choose(&mut live, candidate);
        }
    }
    live
}

fn choose(live: &mut BTreeMap<String, Registration>, candidate: Registration) {
    let key = &candidate.session.key;
    if live
        .get(key)
        .is_none_or(|held| candidate.rank() > held.rank())
    {
        live.insert(key.clone(), candidate);
    }
}

struct Entry {
    process: Process,
    prior: (Phase, i64),
    prior_turn: Option<String>,
    ordered: bool,
    checked: i64,
    cursor: Option<Cursor>,
}

#[derive(Default)]
pub(super) struct Monitor {
    entries: BTreeMap<String, Entry>,
    pub(super) hide_names: bool,
}

impl Monitor {
    pub(super) fn scan(
        &mut self,
        root: &Path,
        platform: Platform,
        now: i64,
        cutoff: Option<i64>,
        keep_running: &impl Fn() -> bool,
    ) -> Vec<Session> {
        let mut sessions = Vec::new();
        let projects = root.join("projects");
        let mut fallback = None;
        let mut current = BTreeMap::new();
        for (key, reg) in live_registrations(root, platform, keep_running) {
            if !keep_running() {
                return Vec::new();
            }
            let old = self
                .entries
                .remove(&key)
                .filter(|e| e.process == reg.process);
            let mut entry = old.unwrap_or(Entry {
                process: reg.process,
                prior: (Phase::Unknown, 0),
                prior_turn: None,
                ordered: false,
                checked: 0,
                cursor: None,
            });
            let path = locate(
                &projects,
                &reg,
                entry.cursor.as_ref(),
                &mut fallback,
                keep_running,
            );
            let mut result = entry.poll(
                reg,
                path.as_deref(),
                now,
                cutoff,
                self.hide_names,
                keep_running,
            );
            if result.visible(now)
                && cutoff.is_none_or(|at| result.since_ms > at)
                && (!matches!(result.phase, Phase::Done | Phase::Stopped)
                    || now.saturating_sub(result.since_ms) < LINGER)
            {
                if self.hide_names {
                    result.title.clear();
                }
                let children = if result.phase == Phase::Running
                    && let Some(path) = path
                {
                    children(&path, &result, platform, now, self.hide_names, keep_running)
                } else {
                    Vec::new()
                };
                sessions.push(result);
                sessions.extend(children);
            }
            current.insert(key, entry);
        }
        self.entries = current;
        sessions
    }
}

impl Entry {
    fn poll(
        &mut self,
        reg: Registration,
        path: Option<&Path>,
        now: i64,
        cutoff: Option<i64>,
        hide_names: bool,
        keep_running: &impl Fn() -> bool,
    ) -> Session {
        let mut last = self.prior;
        let mut stops = Vec::new();
        let mut advance = |state: (Phase, i64)| {
            if state.1 > last.1
                && last.0 == Phase::Running
                && matches!(state.0, Phase::Done | Phase::Waiting)
                && (state.0 == Phase::Waiting || now.saturating_sub(state.1) < LINGER)
                && now.saturating_sub(last.1) <= super::HORIZON
            {
                stops.push(state);
            }
            last = state;
        };
        let earlier = self.cursor.as_ref().and_then(|c| c.latest.clone());
        let read = path.and_then(|p| {
            Cursor::read(
                self.cursor.as_ref(),
                p,
                &reg,
                now,
                cutoff,
                hide_names,
                keep_running,
            )
            .ok()
        });
        let mut changes = TurnChanges::default();
        let mut prior_registry = reg.session.phase != Phase::Unknown;
        if let Some(read) = read {
            if read.continued || self.cursor.is_none() && self.checked != 0 {
                for event in &read.events {
                    if !read.continued && event.at.is_none_or(|at| at <= self.checked) {
                        continue;
                    }
                    // A second turn may already have registered when we poll.
                    // Resolve earlier evidence against the previously observed
                    // turn, never against the new registration's identity.
                    if prior_registry
                        && self.ordered
                        && let Some(at) = event.at
                        && at > self.prior.1
                        && at < reg.session.since_ms
                    {
                        if !self
                            .prior_turn
                            .as_ref()
                            .zip(event.turn.as_ref())
                            .is_some_and(|(a, b)| a != b)
                        {
                            advance((event.phase, at));
                        }
                        continue;
                    }
                    if prior_registry && event.at.is_some_and(|at| at >= reg.session.since_ms) {
                        advance(reg.resolve(earlier.as_ref()));
                        prior_registry = false;
                    }
                    advance(reg.resolve(Some(event)));
                }
                let resolved = reg.resolve(read.cursor.latest.as_ref());
                if read.continued || resolved.1 > self.checked {
                    advance(resolved);
                }
            }
            self.cursor = Some(read.cursor);
        } else if path.is_none() {
            if self.cursor.is_none() {
                advance(reg.resolve(None));
            }
            self.cursor = None;
        } else {
            advance(reg.resolve(earlier.as_ref()));
        }
        let latest = self
            .cursor
            .as_ref()
            .and_then(|cursor| cursor.latest.as_ref());
        self.prior = reg.resolve(latest);
        self.ordered = if reg.session.phase == Phase::Unknown {
            latest.is_some_and(|event| event.at.is_some())
        } else {
            reg.status.or(reg.registered).is_some()
        };
        self.prior_turn = reg.turn.or_else(|| {
            latest
                .filter(|event| event.at.is_some_and(|at| at >= self.prior.1))
                .and_then(|event| event.turn.clone())
        });
        self.checked = now;
        let mut session = reg.session;
        (session.phase, session.since_ms) = self.prior;
        if let Some(cursor) = &self.cursor {
            if let Some(title) = cursor.title() {
                session.title = title.to_owned();
            }
            session.fast = cursor.fast;
        }
        if !stops.is_empty() {
            changes.serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
            changes.stops = stops.into();
        }
        session.turn_changes = Some(changes);
        session
    }
}

/// Prefer the current project, then the prior verified location, then a
/// unique match one directory below projects. Never walk unrelated logs.
fn locate(
    projects: &Path,
    reg: &Registration,
    saved: Option<&Cursor>,
    fallback: &mut Option<Vec<PathBuf>>,
    keep_running: &impl Fn() -> bool,
) -> Option<PathBuf> {
    if reg.session.id.is_empty() || !directory(projects) {
        return None;
    }
    let name = format!("{}.jsonl", reg.session.id);
    let slug = reg.cwd.replace(['/', '.', '\\', ':'], "-");
    let candidate = |dir: &Path| {
        let path = dir.join(&name);
        (directory(dir) && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())).then_some(path)
    };
    if let Some(path) = candidate(&projects.join(slug)) {
        return Some(path);
    }
    if let Some(saved) = saved
        && let Some(path) = candidate(saved.path.parent()?)
    {
        return Some(path);
    }
    let dirs = fallback.get_or_insert_with(|| {
        fs::read_dir(projects)
            .into_iter()
            .flatten()
            .flatten()
            .take_while(|_| keep_running())
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect()
    });
    let mut found = dirs
        .iter()
        .take_while(|_| keep_running())
        .filter_map(|dir| candidate(dir));
    let path = found.next()?;
    found.next().is_none().then_some(path)
}

fn children(
    log: &Path,
    parent: &Session,
    platform: Platform,
    now: i64,
    hide_names: bool,
    keep_running: &impl Fn() -> bool,
) -> Vec<Session> {
    let root = log.with_extension("");
    let dir = root.join("subagents");
    if !directory(&root) || !directory(&dir) {
        return Vec::new();
    }
    let mut result = Vec::new();
    let Ok(files) = fs::read_dir(&dir) else {
        return result;
    };
    for file in files.flatten().take_while(|_| keep_running()) {
        let name = file.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".meta.json"))
            .filter(|id| id.starts_with("agent-") && component(id))
        else {
            continue;
        };
        let log = dir.join(format!("{id}.jsonl"));
        let Some(modified) = file_time_ms(&log) else {
            continue;
        };
        if !(-60_000..CHILD_RECENT).contains(&now.saturating_sub(modified)) {
            continue;
        }
        let path = file.path();
        let Ok(stamp) = super::input::FileVersion::inspect(&path) else {
            continue;
        };
        let Some(meta) = read_bounded(&path, 1_048_576)
            .ok()
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
            .filter(|v| v.is_object())
        else {
            continue;
        };
        if meta["finished"] == true
            || meta["finished"] == 1
            || super::input::FileVersion::inspect(&path).ok() != Some(stamp)
            || file_time_ms(&log) != Some(modified)
        {
            continue;
        }
        let title = if hide_names {
            String::new()
        } else {
            [&meta["description"], &meta["agentType"]]
                .into_iter()
                .filter_map(Value::as_str)
                .map(safe)
                .find(|name| !name.is_empty())
                .unwrap_or_else(|| "Sub-agent".into())
        };
        let started = timestamp_ms(&meta["startedAt"])
            .filter(|at| *at <= now)
            .unwrap_or_else(|| {
                fs::symlink_metadata(&path)
                    .and_then(|s| s.created())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|d| i64::try_from(d.as_millis()).ok())
                    .filter(|at| *at >= parent.since_ms && *at <= now)
                    .unwrap_or(modified.min(now))
            });
        result.push(Session {
            provider: "claude",
            key: claude_agent_key(&parent.id, id, platform),
            title,
            phase: Phase::Running,
            since_ms: started,
            parent: Some(parent.key.clone()),
            turn_changes: Some(TurnChanges::default()),
            ..Default::default()
        });
    }
    result.sort_by(|a, b| (a.since_ms, &a.key).cmp(&(b.since_ms, &b.key)));
    result
}

#[cfg(test)]
mod tests;
