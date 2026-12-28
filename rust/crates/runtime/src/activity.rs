//! Ephemeral activity projections. Timestamps on a file select candidates,
//! never imply a running turn. No prompt or response text survives parsing.
use coderim_ingest::{Platform, Source, session_key};
use coderim_presentation::focus::SessionOwner;
use coderim_storage::{SessionTotal, Store, Version};
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const HORIZON: i64 = 6 * 3_600_000;
const LINGER: i64 = 90_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Running,
    Waiting,
    Compacting,
    Done,
    Stopped,
    #[default]
    Unknown,
}
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Session {
    pub provider: &'static str,
    pub id: String,
    pub key: String,
    pub title: String,
    pub phase: Phase,
    pub since_ms: i64,
    pub parent: Option<String>,
    /// Kept in this in-memory session only. No PID is persisted in usage data.
    pub owner: Option<SessionOwner>,
    pub tokens: Option<i64>,
    pub children: usize,
    pub effort: Option<String>,
    pub fast: Option<bool>,
    /// Only the transitions verified on this pass, never log contents.
    pub turn_changes: Option<TurnChanges>,
}
// Source IDs, titles, folders and process information belong only to the
// explicit display and focus paths, never to worker diagnostics.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("provider", &self.provider)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl Session {
    fn visible(&self, now: i64) -> bool {
        let age = now.saturating_sub(self.since_ms);
        (-60_000..=HORIZON).contains(&age)
            && (age <= LINGER || !matches!(self.phase, Phase::Done | Phase::Stopped))
    }
    pub fn target(&self) -> Option<String> {
        let id = &self.id;
        (self.provider == "codex"
            && id.len() == 36
            && id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            }))
        .then(|| format!("codex://threads/{id}"))
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct TurnChanges {
    serial: u64,
    stops: std::sync::Arc<[(Phase, i64)]>,
}

#[derive(Clone, Copy)]
struct Tracked {
    phase: Phase,
    since: i64,
    serial: u64,
    owner: Option<SessionOwner>,
}

#[derive(Default)]
pub struct Tracker {
    last: BTreeMap<(&'static str, String), Tracked>,
}
impl Tracker {
    pub fn update(&mut self, items: &[Session]) -> Vec<Session> {
        let mut events = Vec::new();
        let mut current = BTreeMap::new();
        for item in items {
            let key = (item.provider, item.key.clone());
            let previous = self.last.get(&key).filter(|p| p.owner == item.owner);
            let mut state = Tracked {
                phase: item.phase,
                since: item.since_ms,
                serial: 0,
                owner: item.owner,
            };
            // The incremental reader sees all boundaries, including a stop
            // and a new start between two scans. It also knows when the file
            // has been replaced and cannot be joined to an older observation.
            if let Some(changes) = &item.turn_changes {
                let last = previous.map_or(0, |old| old.serial);
                if changes.serial > last {
                    for &(phase, since_ms) in changes.stops.iter() {
                        events.push(Session {
                            phase,
                            since_ms,
                            turn_changes: None,
                            ..item.clone()
                        });
                    }
                }
                state.serial = last.max(changes.serial);
                current.insert(key, state);
                continue;
            }
            if let Some(previous) = previous {
                if previous.since > item.since_ms {
                    current.insert(key, *previous);
                    continue;
                }
                // A question followed by an idle record is still one stop.
                // Only new evidence of work can arm another completion.
                if matches!(previous.phase, Phase::Running | Phase::Compacting)
                    && matches!(item.phase, Phase::Done | Phase::Waiting)
                {
                    events.push(item.clone());
                }
            }
            current.insert(key, state);
        }
        self.last = current;
        events
    }
}

fn timestamp_ms(value: &Value) -> Option<i64> {
    if let Some(iso) = value.as_str() {
        return iso.parse::<Timestamp>().ok().map(|t| t.as_millisecond());
    }
    let count = value.as_i64()?;
    if count > 10_000_000_000 {
        Some(count)
    } else {
        count.checked_mul(1000)
    }
}
fn safe(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect::<String>()
        .trim()
        .to_owned()
}
fn identifier(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 160
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}
fn file_time_ms(path: &Path) -> Option<i64> {
    let m = fs::symlink_metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    m.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}
fn codex_session(path: Option<&Path>, metadata: &[u8], platform: Platform) -> Option<Session> {
    let mut session = Session {
        provider: "codex",
        ..Session::default()
    };
    if let Ok(meta) = serde_json::from_slice::<Value>(metadata)
        && meta["type"] == "session_meta"
    {
        let p = &meta["payload"];
        session.id = p["id"]
            .as_str()
            .filter(|s| identifier(s))
            .unwrap_or_default()
            .to_owned();
        session.title = p["cwd"]
            .as_str()
            .and_then(|v| v.rsplit(['/', '\\']).next())
            .map(safe)
            .unwrap_or_default();
        // The embedded spawn relation may be the only evidence before the
        // first local usage event has reached the statistics database.
        let decoded = p["source"]
            .as_str()
            .filter(|value| value.trim_start().starts_with('{'))
            .and_then(|value| serde_json::from_str::<Value>(value).ok());
        let source = decoded.as_ref().unwrap_or(&p["source"]);
        session.parent = [
            p.get("parent_thread_id"),
            source.pointer("/subagent/thread_spawn/parent_thread_id"),
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|id| identifier(id) && *id != session.id)
        .map(|id| session_key(Source::Codex, id, platform));
    }
    if session.id.is_empty() {
        let stem = path?.file_stem()?.to_str()?;
        let id = stem.get(stem.len().checked_sub(36)?..)?;
        if !identifier(id) {
            return None;
        }
        session.id = id.to_owned();
    }
    session.key = session_key(Source::Codex, &session.id, platform);
    if session.parent.as_ref() == Some(&session.key) {
        session.parent = None;
    }
    Some(session)
}

mod codex;
use codex::RecentTurn;

mod claude;
mod input;

#[cfg(test)]
fn claude(root: &Path, platform: Platform, now: i64) -> Vec<Session> {
    claude::Monitor::default().scan(root, platform, now, None, &|| true)
}

fn open_database(path: &Path) -> rusqlite::Result<Connection> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(rusqlite::Error::InvalidPath(path.into()));
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA busy_timeout=150;")?;
    Ok(db)
}

fn opencode(path: &Path, now: i64) -> rusqlite::Result<Vec<Session>> {
    let db = open_database(path)?;
    let mut stmt=db.prepare(
        "SELECT s.id,substr(s.title,1,160),coalesce(s.time_compacting,0),
        (SELECT data FROM message m WHERE m.session_id=s.id ORDER BY time_created DESC,id DESC LIMIT 1),
        (SELECT time_created FROM message m WHERE m.session_id=s.id AND json_valid(data) AND json_extract(data,'$.role')='user' ORDER BY time_created DESC LIMIT 1)
        FROM session s WHERE time_archived IS NULL AND parent_id IS NULL AND time_updated>?1 ORDER BY time_updated DESC LIMIT 32")?;
    let mut rows = stmt.query([now - HORIZON])?;
    let mut sessions = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let Some(data) = row.get::<_, Option<String>>(3)? else {
            continue;
        };
        let Ok(data) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        let Some(user) = row.get::<_, Option<i64>>(4)? else {
            continue;
        };
        let done = data["time"]["completed"].as_i64().filter(|v| *v >= user);
        let (phase, since_ms) = if row.get::<_, i64>(2)? > 0 {
            (Phase::Compacting, user)
        } else if data["role"] == "assistant"
            && let Some(at) = done
        {
            (Phase::Done, at)
        } else {
            (Phase::Running, user)
        };
        let s = Session {
            provider: "opencode",
            key: id.clone(),
            id,
            title: safe(&row.get::<_, String>(1)?),
            phase,
            since_ms,
            ..Session::default()
        };
        if s.visible(now) {
            sessions.push(s);
        }
    }
    Ok(sessions)
}

#[derive(Default, Clone)]
pub struct IndexItem {
    pub id: String,
    pub key: String,
    pub title: String,
    pub project: String,
    pub source: String,
    pub archived: bool,
    pub tokens: Option<i64>,
    pub at: i64,
    pub effort: Option<String>,
    pub fast: Option<bool>,
    pub index_only: bool,
}
impl std::fmt::Debug for IndexItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexItem")
            .field("archived", &self.archived)
            .field("index_only", &self.index_only)
            .finish_non_exhaustive()
    }
}
mod catalog;
mod remote;
pub(crate) use catalog::DateSearch;
pub use catalog::{
    ChatPage, CodexNames, chat_page, codex_labels_matching, codex_names, codex_names_matching,
    matching_chats, matching_visible_chats,
};
pub use remote::RemoteTask;

/// One parent chain per child with a cycle guard. A nested agent contributes
/// its own usage exactly once to each ancestor.
pub fn with_children(items: &BTreeMap<String, SessionTotal>) -> BTreeMap<String, (i64, usize)> {
    let mut result = BTreeMap::<String, (i64, usize)>::new();
    for (id, total) in items {
        let mut current = Some(id);
        let mut visited = BTreeSet::new();
        while let Some(key) = current {
            if !visited.insert(key) || visited.len() > 128 {
                break;
            }
            let sum = result.entry(key.clone()).or_default();
            sum.0 = sum.0.saturating_add(total.tokens);
            sum.1 += usize::from(id != key);
            current = items.get(key).and_then(|item| item.parent.as_ref());
        }
    }
    result
}

#[derive(Clone, Eq, PartialEq)]
pub struct Sources {
    pub platform: Platform,
    pub codex: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub opencode: Option<PathBuf>,
    pub records: PathBuf,
}
#[derive(Default)]
struct Counts {
    instance: Option<[u8; 16]>,
    version: Option<Version>,
    totals: BTreeMap<String, SessionTotal>,
    summed: BTreeMap<String, (i64, usize)>,
}
#[derive(Default)]
pub struct Observer {
    sources: BTreeMap<&'static str, Counts>,
    previous: Option<Sources>,
    files: BTreeMap<PathBuf, RecentTurn>,
    claude: claude::Monitor,
    hide_names: bool,
    next_discovery: i64,
    catalog: catalog::Catalog,
    remote: std::sync::Arc<Vec<RemoteTask>>,
}
#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub catalog: std::sync::Arc<Vec<IndexItem>>,
    pub remote: std::sync::Arc<Vec<RemoteTask>>,
}

impl Observer {
    /// Changing visibility retires both cached labels and read positions.
    pub fn hide_names(&mut self, hide: bool) {
        if self.hide_names != hide {
            *self = Self {
                hide_names: hide,
                ..Self::default()
            };
        }
    }

    pub fn scan(&mut self, inputs: &Sources, now: i64, discover: bool) -> Snapshot {
        self.scan_while(inputs, now, discover, || true)
    }

    pub fn scan_while(
        &mut self,
        inputs: &Sources,
        now: i64,
        discover: bool,
        keep_running: impl Fn() -> bool,
    ) -> Snapshot {
        let mut output = Snapshot::default();
        if self.previous.as_ref() != Some(inputs) {
            *self = Self {
                previous: Some(inputs.clone()),
                hide_names: self.hide_names,
                ..Self::default()
            };
        }
        let periodic =
            now >= self.next_discovery || now < self.next_discovery.saturating_sub(60_000);
        let renew = discover || periodic;
        if periodic {
            self.next_discovery = now.saturating_add(60_000);
        }
        for (source, folder) in [
            (Source::Codex, &inputs.codex),
            (Source::Claude, &inputs.claude),
        ] {
            if !keep_running() {
                return Snapshot::default();
            }
            let Some(folder) = folder else {
                continue;
            };
            let id = source.as_str();
            let counts = self.sources.entry(id).or_default();
            let database = inputs.records.join(format!("{id}.sqlite"));
            let Ok(store) = Store::read_only(&database, source) else {
                continue;
            };
            let Ok(version) = store.version() else {
                continue;
            };
            let Ok(instance) = store.instance_id() else {
                continue;
            };
            let cutoff = version.cutoff_ms;
            let replaced = counts.instance != instance;
            let changed = replaced || counts.version != Some(version);
            if replaced
                || counts
                    .version
                    .is_some_and(|v| v.epoch != version.epoch || v.cutoff_ms != version.cutoff_ms)
            {
                match source {
                    Source::Codex => self.files.clear(),
                    Source::Claude => self.claude = claude::Monitor::default(),
                }
            }
            if changed || periodic {
                let Ok(map) = store.session_totals(now) else {
                    continue;
                };
                counts.summed = with_children(&map);
                counts.totals = map;
                counts.version = Some(version);
                counts.instance = instance;
            }
            let mut sessions = if source == Source::Codex {
                if renew || changed {
                    let (rollouts, paths) =
                        catalog::Rollouts::discover_while(folder, inputs.platform, &keep_running);
                    if !keep_running() {
                        return Snapshot::default();
                    }
                    let mut files = paths
                        .into_iter()
                        .filter_map(|p| Some((file_time_ms(&p)?, p)))
                        .filter(|(stamp, _)| *stamp >= now - HORIZON)
                        .collect::<Vec<_>>();
                    files.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
                    let mut cache = std::mem::take(&mut self.files);
                    self.files = files
                        .into_iter()
                        .take(64)
                        .map(|(_, p)| {
                            let prior = cache.remove(&p).unwrap_or_default();
                            (p, prior)
                        })
                        .collect();
                    if !self.hide_names {
                        self.remote = remote::read(folder, cutoff, now).unwrap_or_default().into();
                        self.catalog = catalog::Catalog::load(
                            folder,
                            inputs.platform,
                            cutoff,
                            now,
                            &counts.totals,
                            &rollouts,
                        );
                    }
                }
                output.catalog = self.catalog.items.clone();
                output.remote = self.remote.clone();
                self.files
                    .iter_mut()
                    .filter_map(|(p, cached)| {
                        cached.read(p, inputs.platform, now, cutoff, &keep_running)
                    })
                    .collect()
            } else {
                self.claude.hide_names = self.hide_names;
                self.claude
                    .scan(folder, inputs.platform, now, cutoff, &keep_running)
            };
            sessions.retain(|s| cutoff.is_none_or(|t| s.since_ms > t));
            for mut session in sessions {
                if let Some((value, n)) = counts.summed.get(&session.key) {
                    session.tokens = Some(*value);
                    session.children = *n;
                }
                if session.parent.is_none()
                    && let Some(total) = counts.totals.get(&session.key)
                    && total.parent.is_some()
                    && total.parent.as_ref() != Some(&session.key)
                {
                    session.parent = total.parent.clone();
                }
                if source == Source::Codex
                    && let Some(entry) = self.catalog.get(&session.key)
                {
                    if !entry.title.is_empty() {
                        session.title.clone_from(&entry.title);
                    }
                    session.effort.clone_from(&entry.effort);
                    session.fast = entry.fast;
                }
                output.sessions.push(session);
            }
        }
        if let Some(path) = &inputs.opencode
            && inputs.platform == Platform::Mac
        {
            output
                .sessions
                .extend(opencode(path, now).unwrap_or_default());
        }
        if self.hide_names {
            for session in &mut output.sessions {
                session.title.clear();
                session.owner = None;
            }
        }
        output
            .sessions
            .sort_by_key(|s| std::cmp::Reverse(s.since_ms));
        let mut keys = BTreeSet::new();
        output
            .sessions
            .retain(|s| keys.insert((s.provider, s.key.clone())));
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn codex_turn(path: &Path, platform: Platform, now: i64) -> Option<Session> {
        RecentTurn::default().read(path, platform, now, None, &|| true)
    }
    #[test]
    fn file_writes_are_not_proof_of_work_and_abort_is_not_completion() {
        let temp = tempfile::tempdir().unwrap();
        let log = temp.path().join("log.jsonl");
        let meta = json!({"type":"session_meta","payload":{"id":"aa99e22e-0041-4087-b156-cf3c319e3dce","cwd":"/user/project"}});
        fs::write(&log, format!("{meta}\n")).unwrap();
        assert!(codex_turn(&log, Platform::Mac, 1_768_435_210_000).is_none());
        let mut reader = RecentTurn::default();
        let mut tracker = Tracker::default();
        let mut at = 0;
        for (kind, phase, notify) in [
            ("task_started", Phase::Running, false),
            ("turn_aborted", Phase::Stopped, false),
            ("task_started", Phase::Running, false),
            ("approval_requested", Phase::Waiting, true),
            ("task_complete", Phase::Done, false),
            ("turn_started", Phase::Running, false),
            ("task_complete", Phase::Done, true),
            ("task_complete", Phase::Done, false),
        ] {
            at += 1;
            let event = json!({"type":"event_msg","payload":{"type":kind},"timestamp":format!("2026-01-15T00:00:0{at}Z")});
            use std::io::Write;
            writeln!(
                fs::OpenOptions::new().append(true).open(&log).unwrap(),
                "{event}"
            )
            .unwrap();
            let session = reader
                .read(&log, Platform::Mac, 1_768_435_210_000, None, &|| true)
                .unwrap();
            assert_eq!(session.phase, phase);
            assert!(session.target().unwrap().starts_with("codex://threads/"));
            assert_eq!(!tracker.update(&[session]).is_empty(), notify);
        }
    }
    #[test]
    fn a_nested_child_contributes_once_and_handles_cycles() {
        let mut totals = BTreeMap::new();
        for (id, parent, tokens) in [
            ("root", None, 100),
            ("child", Some("root"), 20),
            ("nested", Some("child"), 3),
        ] {
            totals.insert(
                id.into(),
                SessionTotal {
                    tokens,
                    parent: parent.map(str::to_owned),
                },
            );
        }
        let stats = with_children(&totals);
        assert_eq!(stats["root"], (123, 2));
        assert_eq!(stats["child"], (23, 1));
        totals.get_mut("root").unwrap().parent = Some("nested".into());
        assert_eq!(with_children(&totals)["root"], (123, 2));
    }
    #[test]
    fn nested_spawn_is_visible_even_before_the_first_usage_event() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.jsonl");
        for platform in [Platform::Mac, Platform::Windows] {
            for parent in ["root", "child"] {
                let spawn = json!({"subagent":{"thread_spawn":{"parent_thread_id":parent}}});
                for source in [spawn.clone(), Value::String(spawn.to_string())] {
                    let meta =
                        json!({"type":"session_meta","payload":{"id":"child","source":source}});
                    let turn =
                        json!({"type":"event_msg","payload":{"type":"task_started"},"timestamp":1});
                    fs::write(&file, format!("{meta}\n{turn}\n")).unwrap();
                    assert_eq!(
                        codex_turn(&file, platform, 1000).unwrap().parent,
                        (parent == "root").then(|| session_key(Source::Codex, "root", platform))
                    );
                }
            }
        }
    }
    #[test]
    fn claude_needs_a_live_pid_and_wait_is_explicit() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("sessions");
        let now = Timestamp::now().as_millisecond();
        fs::create_dir(&folder).unwrap();
        let path = folder.join("registered.json");
        let make = |pid: u32| json!({"pid":pid,"sessionId":"abc","cwd":"/test/project","status":"busy","tempo":"blocked","updatedAt":now});
        fs::write(&path, make(std::process::id()).to_string()).unwrap();
        let rows = claude(dir.path(), Platform::Mac, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].phase, Phase::Waiting);
        let observed = rows[0].owner.expect("registered test process has a parent");
        assert_eq!(observed.pid, std::process::id());
        assert_ne!(observed.started, 0);
        assert_ne!(observed.pid, observed.parent);
        let mut stale = make(std::process::id());
        stale["updatedAt"] = json!(observed.started.saturating_sub(5));
        fs::write(&path, stale.to_string()).unwrap();
        assert!(
            claude(dir.path(), Platform::Mac, now)
                .iter()
                .all(|item| item.owner.is_none())
        );
        let mut recycled = make(std::process::id());
        recycled["startedAt"] = json!(observed.started.saturating_sub(300));
        fs::write(&path, recycled.to_string()).unwrap();
        assert!(claude(dir.path(), Platform::Windows, now).is_empty());
        fs::write(&path, make(0).to_string()).unwrap();
        assert!(claude(dir.path(), Platform::Mac, now).is_empty());
        let line = |kind: &str| {
            json!({"type":"assistant","timestamp":now,"message":{"stop_reason":"end_turn","content":[{"type":kind}]}}).to_string()
        };
        for (kind, expected) in [("thinking", Phase::Running), ("text", Phase::Done)] {
            let record = serde_json::from_str(&line(kind)).unwrap();
            assert_eq!(claude::phase(&record), Some(expected));
        }
    }

    #[test]
    fn opencode_reports_compaction_and_completion_but_no_usage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE session(id TEXT,title TEXT,time_compacting INTEGER,time_updated INTEGER,time_archived INTEGER,parent_id TEXT);
            CREATE TABLE message(id INTEGER,session_id TEXT,time_created INTEGER,data TEXT);
            INSERT INTO session VALUES ('id','example',NULL,1500,NULL,NULL);
            INSERT INTO message VALUES (1,'id',1000,'{\"role\":\"user\"}');").unwrap();
        assert_eq!(opencode(&path, 2000).unwrap()[0].phase, Phase::Running);
        db.execute(
            "INSERT INTO message VALUES (2,'id',1200,?1)",
            [json!({"role":"assistant","time":{"completed":1500}}).to_string()],
        )
        .unwrap();
        let result = opencode(&path, 2000).unwrap();
        assert_eq!(result[0].phase, Phase::Done);
        assert_eq!(result[0].tokens, None);
        db.execute("UPDATE session SET time_compacting=10", [])
            .unwrap();
        assert_eq!(opencode(&path, 2000).unwrap()[0].phase, Phase::Compacting);
    }
    #[test]
    fn index_only_threads_exclude_deleted_history_and_preserve_origins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state_5.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,source TEXT,updated_at_ms INTEGER,tokens_used INTEGER,archived INTEGER);
            INSERT INTO threads VALUES ('x','Synthetic','remote',10,9999,1);").unwrap();
        let load = |cutoff| {
            catalog::Catalog::load(
                dir.path(),
                Platform::Mac,
                cutoff,
                10,
                &BTreeMap::new(),
                &catalog::Rollouts::default(),
            )
            .items
        };
        let rows = load(None);
        assert!(rows[0].archived && rows[0].index_only);
        assert_eq!(rows[0].source, "Remote");
        assert_eq!(rows[0].tokens, Some(9999));
        assert!(load(Some(10)).is_empty());
    }
}

#[cfg(test)]
mod claude_regression;
