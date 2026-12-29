//! Read the active transcript in bounded passes. Reread an unfinished line at
//! its original offset so no partial prompt needs to survive the poll.
use super::{Phase, Registration, safe, timestamp_ms, turn};
use crate::activity::input::{FileVersion, Sample, bytes};
use serde_json::Value;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const CHUNK: u64 = 64 * 1024;
const RECORD: usize = 1024 * 1024;
const PASS: u64 = 2 * RECORD as u64;

pub(in crate::activity) fn phase(row: &Value) -> Option<Phase> {
    if row["isSidechain"] == true {
        return None;
    }
    let message = &row["message"];
    let content = &message["content"];
    Some(match row["type"].as_str()? {
        "continued-in" => Phase::Stopped,
        "system" if row["subtype"] == "turn_duration" => Phase::Done,
        "user" => {
            let interrupted = |s: &str| s.starts_with("[Request interrupted by user");
            if content.as_str().is_some_and(interrupted)
                || content.as_array().is_some_and(|blocks| {
                    blocks
                        .iter()
                        .filter_map(|block| block["text"].as_str())
                        .any(interrupted)
                })
            {
                Phase::Stopped
            } else {
                Phase::Running
            }
        }
        "assistant" => {
            let last = content
                .as_array()
                .and_then(|blocks| blocks.last())
                .and_then(|b| b["type"].as_str());
            if matches!(
                message["stop_reason"].as_str(),
                Some("end_turn" | "stop_sequence" | "max_tokens")
            ) && !matches!(last, Some("thinking" | "redacted_thinking" | "tool_use"))
            {
                Phase::Done
            } else {
                Phase::Running
            }
        }
        _ => return None,
    })
}

#[derive(Clone)]
pub(super) struct Event {
    pub phase: Phase,
    pub at: Option<i64>,
    pub turn: Option<String>,
    pub restarted_after: Option<i64>,
}

#[derive(Clone, Default)]
struct Label {
    offset: u64,
    text: String,
}

#[derive(Clone)]
pub(super) struct Cursor {
    pub path: PathBuf,
    pub latest: Option<Event>,
    pub fast: Option<bool>,
    custom: Label,
    generated: Label,
    version: FileVersion,
    head: Sample,
    anchor: Sample,
    offset: u64,
    discarding: bool,
    earlier: Option<u64>,
    pending: bool,
}

pub(super) struct Reading {
    pub cursor: Cursor,
    pub continued: bool,
    pub events: Vec<Event>,
}

impl Cursor {
    pub(super) fn title(&self) -> Option<&str> {
        [&self.custom, &self.generated]
            .into_iter()
            .map(|l| l.text.as_str())
            .find(|s| !s.is_empty())
    }

    pub(super) fn read(
        saved: Option<&Cursor>,
        path: &Path,
        reg: &Registration,
        now: i64,
        cutoff: Option<i64>,
        hide_names: bool,
        keep_running: &impl Fn() -> bool,
    ) -> io::Result<Reading> {
        let version = FileVersion::inspect(path)?;
        let mut saved = saved.filter(|c| {
            c.path == path
                && c.version.identity == version.identity
                && (version == c.version || version.len > c.version.len)
        });
        if let Some(old) = saved
            && version == old.version
            && !old.pending
            && old.earlier.is_none()
        {
            return Ok(Reading {
                cursor: old.clone(),
                continued: true,
                events: Vec::new(),
            });
        }
        let mut file = coderim_storage::open_input(path).map_err(io::Error::other)?;
        if FileVersion::from(file.metadata()?)? != version {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some(old) = saved
            && (!old.head.matches(&mut file)? || !old.anchor.matches(&mut file)?)
        {
            saved = None;
        }
        let mut cursor = if let Some(old) = saved {
            old.clone()
        } else {
            let head = Sample::of(0, &bytes(&mut file, 0, version.len.min(256) as usize)?);
            Self {
                path: path.to_owned(),
                latest: None,
                fast: None,
                custom: Label::default(),
                generated: Label::default(),
                version,
                anchor: head.clone(),
                head,
                offset: 0,
                discarding: false,
                earlier: None,
                pending: false,
            }
        };
        let mut events = Vec::new();
        let mut view = Pass {
            reg,
            now,
            cutoff,
            hide_names,
            keep_running,
            events: &mut events,
        };
        cursor.version = version;
        let mut continued = saved.is_some();
        if saved.is_none() {
            cursor.search(&mut file, version.len, &mut view)?;
        } else if saved.is_some_and(|old| version.len > old.version.len) || cursor.pending {
            let end = version.len.min(cursor.offset.saturating_add(PASS));
            cursor.consume(&mut file, end, &mut view, false)?;
        } else if let Some(end) = cursor.earlier {
            // Historical title search cannot replace a newer event or emit a stop.
            let (offset, discarding) = (cursor.offset, cursor.discarding);
            let latest = cursor.latest.take();
            let fast = cursor.fast.take();
            cursor.search(&mut file, end, &mut view)?;
            // Backfilling a previously unseen historical stop is still cold
            // discovery. Only an append can deliver a new turn boundary.
            continued = latest.is_some() || cursor.latest.is_none();
            cursor.latest = latest.or(cursor.latest);
            cursor.fast = fast.or(cursor.fast);
            cursor.offset = offset;
            cursor.discarding = discarding;
            cursor.pending = false;
            events.clear();
        }
        cursor.anchor = Sample::at_end(&mut file, cursor.offset)?;
        if !keep_running()
            || FileVersion::from(file.metadata()?)? != version
            || FileVersion::inspect(path)? != version
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(Reading {
            cursor,
            continued,
            events,
        })
    }

    fn search(&mut self, file: &mut File, end: u64, pass: &mut Pass<'_>) -> io::Result<()> {
        let start = end.saturating_sub(PASS);
        self.offset = start;
        self.discarding = start > 0 && bytes(file, start - 1, 1)? != b"\n";
        // Up to one record may straddle the boundary.
        self.earlier = (start != 0).then_some(start + RECORD as u64 + 1);
        self.consume(file, end, pass, true)?;
        if self.latest.is_some()
            && (pass.hide_names || self.custom.offset != 0 && self.generated.offset != 0)
        {
            self.earlier = None;
        }
        Ok(())
    }

    fn consume(
        &mut self,
        file: &mut File,
        end: u64,
        pass: &mut Pass<'_>,
        cold: bool,
    ) -> io::Result<()> {
        let mut pos = self.offset;
        file.seek(SeekFrom::Start(pos))?;
        let mut buf = vec![0u8; CHUNK as usize];
        let mut line = Vec::new();
        'outer: while pos < end {
            if !(pass.keep_running)() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = (end - pos).min(CHUNK) as usize;
            file.read_exact(&mut buf[..n])?;
            for part in buf[..n].split_inclusive(|c| *c == b'\n') {
                pos += part.len() as u64;
                let complete = part.ends_with(b"\n");
                let piece = part.strip_suffix(b"\n").unwrap_or(part);
                if self.discarding || line.len() + piece.len() > RECORD {
                    self.discarding = !complete;
                    self.offset = pos;
                    line.clear();
                    continue;
                }
                line.extend_from_slice(piece);
                if complete {
                    self.offset = pos;
                    if let Ok(row) = serde_json::from_slice(&line) {
                        self.observe(&row, pass);
                    }
                    line.clear();
                    if !cold && pass.events.len() >= 128 {
                        break 'outer;
                    }
                }
            }
        }
        self.pending = pos < self.version.len;
        Ok(())
    }

    fn observe(&mut self, row: &Value, pass: &mut Pass<'_>) {
        if row["isSidechain"] == true
            || row["sessionId"]
                .as_str()
                .is_some_and(|id| id != pass.reg.session.id)
        {
            return;
        }
        let stamp = timestamp_ms(&row["timestamp"]);
        if stamp.is_some_and(|at| at > pass.now.saturating_add(60_000))
            || pass
                .cutoff
                .is_some_and(|end| stamp.is_none_or(|at| at <= end))
        {
            return;
        }
        let kind = row["type"].as_str();
        if !pass.hide_names {
            let field = match kind {
                Some("custom-title") => Some((&mut self.custom, "customTitle")),
                Some("ai-title") => Some((&mut self.generated, "aiTitle")),
                _ => None,
            };
            if let Some((label, key)) = field {
                if self.offset > label.offset
                    && let Some(value) = row.get(key)
                    && (value.is_string() || value.is_null())
                {
                    label.text = value.as_str().map(safe).unwrap_or_default();
                    label.offset = self.offset;
                }
                return;
            }
        }
        let Some(phase) = phase(row) else {
            return;
        };
        if phase != Phase::Running && stamp.is_none() {
            return;
        }
        let mut turn = turn(row);
        if turn.is_none()
            && row
                .get("turnId")
                .or_else(|| row.get("turn_id"))
                .is_some_and(|value| !value.is_null())
        {
            return;
        }
        let registered =
            stamp.is_some_and(|at| at >= pass.reg.session.since_ms) && pass.reg.turn.is_some();
        if registered {
            if turn.is_some() && turn != pass.reg.turn {
                return;
            }
            turn.clone_from(&pass.reg.turn);
        }
        let mut restarted_after = None;
        if let Some(old) = &self.latest {
            if old
                .at
                .zip(stamp)
                .is_some_and(|(before, after)| before > after)
                || stamp.is_none() && old.at.is_some()
            {
                return;
            }
            if phase != Phase::Running {
                if !registered
                    && old
                        .turn
                        .as_ref()
                        .zip(turn.as_ref())
                        .is_some_and(|(a, b)| a != b)
                    || old.phase == Phase::Stopped
                        && phase == Phase::Done
                        && (!matches!(pass.reg.session.phase, Phase::Running | Phase::Waiting)
                            || old.at.is_some_and(|at| pass.reg.session.since_ms < at))
                {
                    return;
                }
                turn = turn.or_else(|| old.turn.clone());
            } else if matches!(old.phase, Phase::Done | Phase::Stopped) {
                if kind != Some("user") || old.at == stamp {
                    return;
                }
                restarted_after = old.at;
            } else {
                restarted_after = old.restarted_after;
                if kind != Some("user") {
                    turn = turn.or_else(|| old.turn.clone());
                }
            }
        }
        if kind == Some("assistant")
            && let Some(speed) = row["message"]["usage"]["speed"].as_str()
        {
            self.fast = Some(speed == "fast");
        }
        let event = Event {
            phase,
            at: stamp,
            turn,
            restarted_after,
        };
        // Preserve every transition while bounding long streams of tool output.
        if pass
            .events
            .last()
            .is_some_and(|last| last.phase == event.phase)
        {
            pass.events.pop();
        }
        pass.events.push(event.clone());
        self.latest = Some(event);
    }
}

struct Pass<'a> {
    reg: &'a Registration,
    now: i64,
    cutoff: Option<i64>,
    hide_names: bool,
    keep_running: &'a dyn Fn() -> bool,
    events: &'a mut Vec<Event>,
}
