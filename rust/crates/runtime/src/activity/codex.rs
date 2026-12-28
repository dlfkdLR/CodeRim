//! Small per-rollout cursors for the live task observer. There is no persistent
//! activity log. In particular even the samples used to validate an append are
//! digests, not pieces of a transcript.
use super::input::{FileVersion, Sample, bytes};
use super::{Phase, Session, TurnChanges, codex_session, identifier, timestamp_ms};
use coderim_ingest::Platform;
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const CHUNK: usize = 64 * 1024;
const MAX_RECORD: usize = 256 * 1024;
const PASS_BYTES: u64 = 1024 * 1024;
const PASS_STOPS: usize = 64;
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct Cursor {
    version: FileVersion,
    checked_at: i64,
    session: Session,
    platform: Platform,
    turn_id: Option<String>,
    // Points to a line start unless advancing through an oversized line.
    offset: u64,
    skipping: bool,
    pending: bool,
    // A cold search can move further back on subsequent bounded polls.
    earlier: Option<u64>,
    head: Sample,
    anchor: Sample,
    boundary: Option<Sample>,
}

fn boundary(line: &[u8]) -> Option<(Phase, i64, Option<String>)> {
    if !std::str::from_utf8(line).ok()?.contains("\"event_msg\"") {
        return None;
    }
    let record = serde_json::from_slice::<Value>(line).ok()?;
    if record["type"] != "event_msg" {
        return None;
    }
    let payload = &record["payload"];
    let phase = match payload["type"].as_str()? {
        "task_started" | "turn_started" => Phase::Running,
        "task_complete" | "turn_completed" => Phase::Done,
        "turn_aborted" | "task_aborted" => Phase::Stopped,
        "request_user_input" | "approval_requested" => Phase::Waiting,
        _ => return None,
    };
    let id = payload
        .get("turn_id")
        .or_else(|| record.get("turn_id"))
        .or_else(|| payload.get("task_id"));
    let turn = match id {
        Some(id) if !id.is_null() => Some(id.as_str().filter(|s| identifier(s))?.to_owned()),
        _ => None,
    };
    Some((phase, timestamp_ms(&record["timestamp"])?, turn))
}

impl Cursor {
    fn matches(&self, file: &mut File) -> io::Result<bool> {
        Ok(self.head.matches(file)?
            && self.anchor.matches(file)?
            && match &self.boundary {
                Some(sample) => sample.matches(file)?,
                None => true,
            })
    }
    fn observe(
        &mut self,
        line: &[u8],
        now: i64,
        cutoff: Option<i64>,
        stops: Option<&mut Vec<(Phase, i64)>>,
    ) {
        let Some((phase, at, turn)) = boundary(line) else {
            // Some tools concatenate rollouts. A later session header must
            // not let this file's previous start arm a different session.
            if std::str::from_utf8(line).is_ok_and(|s| s.contains("\"session_meta\""))
                && let Some(session) = codex_session(None, line, self.platform)
                && session.id != self.session.id
            {
                self.session = session;
                self.boundary = None;
                self.turn_id = None;
                self.earlier = None;
                if let Some(stops) = stops {
                    stops.clear();
                }
            }
            return;
        };
        if cutoff.is_some_and(|end| at <= end)
            || at > now.saturating_add(60_000)
            || (self.boundary.is_some() && at < self.session.since_ms)
        {
            return;
        }
        if phase != Phase::Running {
            if self
                .turn_id
                .as_ref()
                .zip(turn.as_ref())
                .is_some_and(|(a, b)| a != b)
            {
                return;
            }
            if self.session.phase == Phase::Running
                && self.session.visible(now)
                && matches!(phase, Phase::Done | Phase::Waiting)
                && (phase == Phase::Waiting || now.saturating_sub(at) <= super::LINGER)
                && let Some(stops) = stops
            {
                stops.push((phase, at));
            }
        } else if turn.is_some()
            && turn == self.turn_id
            && (self.session.phase == Phase::Running
                || (matches!(self.session.phase, Phase::Stopped | Phase::Done)
                    && self.session.since_ms == at))
        {
            // Two start markers for a single turn do not reset its age.
            return;
        }
        if phase == Phase::Running || turn.is_some() {
            self.turn_id = turn;
        }
        self.session.phase = phase;
        self.session.since_ms = at;
        self.boundary = Some(Sample::of(self.offset - line.len() as u64, line));
        self.earlier = None;
    }

    fn consume(
        &mut self,
        file: &mut File,
        end: u64,
        cutoff: Option<i64>,
        keep_running: &impl Fn() -> bool,
        mut stops: Option<&mut Vec<(Phase, i64)>>,
    ) -> io::Result<()> {
        let mut pos = self.offset;
        file.seek(SeekFrom::Start(pos))?;
        let mut buf = vec![0; CHUNK];
        let mut line = Vec::new();
        'read: while pos < end {
            if !keep_running() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let len = (end - pos).min(CHUNK as u64) as usize;
            file.read_exact(&mut buf[..len])?;
            for part in buf[..len].split_inclusive(|b| *b == b'\n') {
                pos += part.len() as u64;
                let complete = part.ends_with(b"\n");
                if self.skipping || line.len() + part.len() > MAX_RECORD {
                    self.skipping = !complete;
                    self.offset = pos;
                    line.clear();
                    continue;
                }
                line.extend_from_slice(part);
                if complete {
                    self.offset = pos;
                    self.observe(&line, self.checked_at, cutoff, stops.as_deref_mut());
                    line.clear();
                    if stops.as_ref().is_some_and(|s| s.len() >= PASS_STOPS) {
                        break 'read;
                    }
                }
            }
        }
        // An unfinished normal record is deliberately reread after it grows.
        self.pending = pos < self.version.len;
        Ok(())
    }

    fn search(
        &mut self,
        file: &mut File,
        end: u64,
        cutoff: Option<i64>,
        keep_running: &impl Fn() -> bool,
    ) -> io::Result<()> {
        let start = end.saturating_sub(PASS_BYTES);
        self.offset = start;
        self.skipping = start != 0 && bytes(file, start - 1, 1)? != b"\n";
        // Overlap the next window by at most one decodable record, in case
        // this window started in the middle of the last real boundary.
        self.earlier = (start != 0).then_some(start + MAX_RECORD as u64);
        self.consume(file, end, cutoff, keep_running, None)
    }
}

#[derive(Default)]
pub(super) struct RecentTurn(Option<Cursor>);

impl RecentTurn {
    fn current(&self, now: i64, changes: TurnChanges) -> Option<Session> {
        let cached = &self.0.as_ref()?.session;
        (cached.phase != Phase::Unknown && cached.visible(now)).then(|| Session {
            turn_changes: Some(changes),
            ..cached.clone()
        })
    }

    pub(super) fn read(
        &mut self,
        path: &Path,
        platform: Platform,
        now: i64,
        cutoff: Option<i64>,
        keep_running: &impl Fn() -> bool,
    ) -> Option<Session> {
        if !keep_running() {
            return None;
        }
        let version = match FileVersion::inspect(path) {
            Ok(version) => version,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
                ) =>
            {
                self.0 = None;
                return None;
            }
            Err(_) => return self.current(now, TurnChanges::default()),
        };
        if let Some(old) = &self.0 {
            if old.version.identity != version.identity
                || version.len < old.version.len
                || (version.len == old.version.len && version != old.version)
            {
                self.0 = None;
            } else if version == old.version
                && !old.pending
                && old.earlier.is_none()
                && (0..60_000).contains(&now.saturating_sub(old.checked_at))
            {
                return self.current(now, TurnChanges::default());
            }
        }
        // Commit only after the handle and the entry still match the version
        // at open. A concurrent append, a short read or cancellation retries
        // from the original offset on the next poll.
        let changes = self
            .read_stable(path, platform, now, cutoff, version, keep_running)
            .unwrap_or_default();
        self.current(now, changes)
    }

    fn read_stable(
        &mut self,
        path: &Path,
        platform: Platform,
        now: i64,
        cutoff: Option<i64>,
        version: FileVersion,
        keep_running: &impl Fn() -> bool,
    ) -> io::Result<TurnChanges> {
        let mut file = coderim_storage::open_input(path).map_err(io::Error::other)?;
        if FileVersion::from(file.metadata()?)? != version {
            return Ok(TurnChanges::default());
        }
        if let Some(saved) = &self.0
            && !saved.matches(&mut file)?
        {
            self.0 = None;
        }
        let mut stops = Vec::new();
        let mut next = if let Some(saved) = &self.0 {
            let mut next = saved.clone();
            next.version = version;
            next.checked_at = now;
            if version.len > saved.version.len || saved.pending {
                let end = version.len.min(saved.offset.saturating_add(PASS_BYTES));
                next.consume(&mut file, end, cutoff, keep_running, Some(&mut stops))?;
            } else if let Some(end) = saved.earlier {
                next.search(&mut file, end, cutoff, keep_running)?;
                next.offset = saved.offset;
                next.skipping = saved.skipping;
                next.pending = false;
            }
            next
        } else {
            let header = bytes(&mut file, 0, version.len.min(CHUNK as u64) as usize)?;
            let line = header.split(|b| *b == b'\n').next().unwrap_or_default();
            let Some(session) = codex_session(Some(path), line, platform) else {
                return Ok(TurnChanges::default());
            };
            let head = Sample::of(0, line);
            let mut next = Cursor {
                version,
                checked_at: now,
                session,
                platform,
                turn_id: None,
                offset: 0,
                skipping: false,
                pending: false,
                earlier: None,
                anchor: head.clone(),
                head,
                boundary: None,
            };
            next.search(&mut file, version.len, cutoff, keep_running)?;
            next
        };
        next.anchor = Sample::at_end(&mut file, next.offset)?;
        if !keep_running()
            || FileVersion::from(file.metadata()?)? != version
            || FileVersion::inspect(path)? != version
        {
            return Ok(TurnChanges::default());
        }
        self.0 = Some(next);
        if stops.is_empty() {
            return Ok(TurnChanges::default());
        }
        Ok(TurnChanges {
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            stops: stops.into(),
        })
    }
}
