use super::{Error, Result, Stage, project_label, verify::Transfer};
use coderim_domain::{Usage, UsageEvent, periods::Period};
use coderim_ingest::{Checkpoint, NormalizationState, Source};
use coderim_storage::{Cursor, Session};
use rusqlite::{Connection, OptionalExtension, Row};
use std::collections::BTreeMap;

const REFERENCE: f64 = 978_307_200.;

// The old parser added the fraction to Apple's 2001 reference epoch before
// SQLite stored a Double relative to 1970. Multiplying that Double by 1e9
// loses precision. Split off whole seconds first. Recover a microsecond only
// when it reproduces the exact stored Double, including both epoch roundings.
fn instant(seconds: f64) -> Result<(i64, u32)> {
    if !seconds.is_finite() || seconds.abs() >= (i64::MAX / 1000) as f64 {
        return Err(Error::Invalid);
    }
    let whole = seconds.floor();
    let fraction = seconds - whole;
    let micros = (fraction * 1e6).round();
    let ns = if whole + micros / 1e6 == seconds
        || (whole - REFERENCE + micros / 1e6) + REFERENCE == seconds
    {
        micros as u32 * 1000
    } else {
        (fraction * 1e9).round() as u32
    };
    let ms = (whole as i64)
        .checked_mul(1000)
        .and_then(|v| v.checked_add(i64::from(ns / 1_000_000)))
        .ok_or(Error::Invalid)?;
    Ok((ms, ns % 1_000_000))
}

fn ms(seconds: f64) -> Result<i64> {
    instant(seconds).map(|t| t.0)
}

fn usage(row: &Row<'_>, first: usize, partial_counter: bool) -> Result<Usage> {
    let u = Usage {
        input: row.get(first)?,
        cached: row.get(first + 1)?,
        cache_write: row.get(first + 2)?,
        output: row.get(first + 3)?,
    };
    // A partial high-water mark contains component-wise maxima from several
    // observations. Its cache parts can sum above the input. It may seed the
    // next delta, but must never be charged or treated as an exact split.
    if !u.is_valid()
        && !(partial_counter
            && u.output >= 0
            && (0..=u.input).contains(&u.cached)
            && u.cache_write.is_none_or(|n| (0..=u.input).contains(&n)))
    {
        return Err(Error::Invalid);
    }
    Ok(u)
}

const EVENT_COLUMNS: &str = "e.event_key,e.occurred_at,e.session_id,s.parent_session_id,e.model,
    e.project_path,s.project_name,e.input_tokens,e.cached_input_tokens,e.cache_write_input_tokens,
    e.output_tokens,e.high_context_pricing,e.source_position";

fn project(r: &Row<'_>, source: Source) -> Result<UsageEvent> {
    let project_id: Option<String> = r.get(5)?;
    if project_id
        .as_deref()
        .is_some_and(|s| s.contains(['/', '\\']))
    {
        return Err(Error::Invalid);
    }
    let (occurred_ms, sub_ms_ns) = instant(r.get(1)?)?;
    Ok(UsageEvent {
        id: r.get(0)?,
        provider: source.as_str().into(),
        occurred_ms,
        sub_ms_ns,
        session_id: r.get(2)?,
        parent_id: r.get(3)?,
        model: r.get(4)?,
        project_id,
        project_name: project_label(r.get(6)?),
        usage: usage(r, 7, false)?,
        high_context: r.get(11)?,
        position: r.get(12)?,
    })
}

#[derive(Default)]
struct Quality {
    undated: bool,
    through: Option<i64>,
    pending: bool,
}

impl Quality {
    fn partial(&mut self, time: Option<i64>) {
        self.undated |= time.is_none();
        self.through = self.through.max(time);
    }
}
fn metadata(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT value FROM app_metadata WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

pub(super) fn read(
    db: &Connection,
    t: &mut Transfer<'_>,
    digest: &str,
    signal: &mut impl FnMut(Stage) -> Result<()>,
) -> Result<()> {
    let epoch = metadata(db, "data_epoch")?
        .unwrap_or_else(|| "0".into())
        .parse()
        .map_err(|_| Error::Invalid)?;
    let cutoff = metadata(db, "import_cutoff")?
        .map(|n| instant(n.parse().map_err(|_| Error::Invalid)?))
        .transpose()?;
    t.writer.restore_origin(
        "macos",
        18,
        digest,
        t.bounds.now_ms,
        epoch,
        cutoff.map(|v| v.0),
    )?;
    if let Some((_, ns)) = cutoff {
        t.restore_cutoff_fraction(ns)?;
    }
    if db.table_exists(None, "claude_message_exclusions")? {
        let mut stmt = db.prepare("SELECT event_key FROM claude_message_exclusions")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            t.exclude(&r.get::<_, String>(0)?)?;
        }
    }

    let mut stmt=db.prepare("SELECT session_id,parent_session_id,project_id,project_name,started_at,image_attachment_count FROM session_metadata")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        t.session(Session {
            id: r.get(0)?,
            parent_id: r.get(1)?,
            project_id: r.get(2)?,
            project_name: project_label(r.get(3)?),
            started_ms: r.get::<_, Option<f64>>(4)?.map(ms).transpose()?,
            legacy_image_count: r.get(5)?,
        })?;
    }
    let mut stmt = db.prepare("SELECT source,position,observed_at FROM partial_evidence")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        t.evidence_at(
            &r.get::<_, String>(0)?,
            r.get(1)?,
            instant(r.get(2)?)?,
            "legacy incomplete log",
        )?;
    }
    let quality = restore_checkpoints(db, t)?;
    let mut stmt = db.prepare(&format!(
        "SELECT {EVENT_COLUMNS},p.source_path IS NULL
        FROM usage_events e LEFT JOIN session_metadata s ON e.session_id=s.session_id
        LEFT JOIN parsing_state p ON e.source_path=p.source_path ORDER BY e.event_key"
    ))?;
    let mut rows = stmt.query([])?;
    let mut count = 0_u64;
    // Independent raw-seconds comparison against the legacy period predicates.
    // A shared conversion defect must not make both report columns agree.
    let mut original = [Usage::ZERO; 4];
    let starts = Period::ALL.map(|p| t.bounds.start(p) as f64 / 1000.);
    let now = t.bounds.now_ms as f64 / 1000.;
    // A millisecond boundary can have two equivalent encodings, depending
    // on whether it came from the Unix clock or the Swift JSONL parser.
    // Accept exact equality with either representation, with no epsilon.
    let swift_now = (t.bounds.now_ms.div_euclid(1000) as f64 - REFERENCE
        + t.bounds.now_ms.rem_euclid(1000) as f64 / 1000.)
        + REFERENCE;
    while let Some(r) = rows.next()? {
        if count.is_multiple_of(512) {
            signal(Stage::Convert)?
        }
        count += 1;
        let raw: f64 = r.get(1)?;
        let event = project(r, t.source)?;
        if raw <= now || raw == swift_now {
            for (total, start) in original.iter_mut().zip(starts) {
                if raw >= start {
                    *total = total.saturated_sum(event.usage);
                }
            }
        }
        t.event(event)?;
        if r.get::<_, bool>(13)? {
            t.orphaned += 1
        }
    }
    t.check_apple_history(original, quality.undated, quality.through, quality.pending)
}

fn restore_checkpoints(db: &Connection, t: &mut Transfer<'_>) -> Result<Quality> {
    let mut quality = Quality {
        undated: db.query_row(
            "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key GLOB 'partial_source_quality:*')",
            [],
            |row| row.get(0),
        )?,
        ..Quality::default()
    };
    if metadata(db, "legacy_partial_quality")?.as_deref() == Some("1") {
        let through = metadata(db, "legacy_partial_quality_through")?
            .map(|value| ms(value.parse().map_err(|_| Error::Invalid)?))
            .transpose()?;
        quality.partial(through);
    }
    let mut counters = BTreeMap::new();
    let mut stmt = db.prepare(
        "SELECT session_id,input_tokens,cached_input_tokens,cache_write_input_tokens,
        output_tokens,last_observed_at,quality FROM session_counters",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let observed = r.get::<_, Option<f64>>(5)?.map(instant).transpose()?;
        let partial = r.get::<_, String>(6)? != "exact";
        let state = NormalizationState {
            high_water: Some(usage(r, 1, partial)?),
            last_observed_ms: observed.map(|v| v.0),
            last_sub_ms_ns: observed.map_or(0, |v| v.1),
            partial,
        };
        if partial {
            quality.partial(state.last_observed_ms);
        }
        t.writer.legacy_counter(&id, &state)?;
        counters.insert(id, state);
    }
    // The UNIQUE source/generation/position index makes this a single seek
    // per checkpoint, even when a session spans many historical files.
    let mut previous = db.prepare(&format!(
        "SELECT {EVENT_COLUMNS}
        FROM usage_events e LEFT JOIN session_metadata s ON s.session_id=e.session_id
        WHERE e.source_path=?1 AND e.source_generation=?2 AND e.source_position<?3
        ORDER BY e.source_position DESC LIMIT 1"
    ))?;
    let mut stmt=db.prepare("SELECT p.source_path,file_identity,generation,committed_offset,session_id,
        inherits_history,model,project_path,skipping_oversized_line,observed_size,modification_time_ns,
        content_fingerprint,has_pending_import,session_started_at,inherited_history_end_ordinal,
        history_replay_complete,parent_session_id,project_name,image_attachment_count,
        b.source_path IS NOT NULL FROM parsing_state p LEFT JOIN analytics_backfill_sources b
        ON p.source_path=b.source_path")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let session_id: Option<String> = r.get(4)?;
        let normalization = session_id
            .as_ref()
            .and_then(|key| counters.get(key))
            .copied()
            .unwrap_or_default();
        let generation: u64 = r.get(2)?;
        let offset: u64 = r.get(3)?;
        let backfill: bool = r.get(19)?;
        quality.pending |= backfill;
        let last_event =
            if t.source == Source::Codex && !backfill && normalization.high_water.is_some() {
                let mut candidate = previous.query(rusqlite::params![id, generation, offset])?;
                candidate
                    .next()?
                    .map(|row| project(row, t.source))
                    .transpose()?
                    .filter(|e| {
                        e.session_id == session_id
                            && (e.usage.cache_write.is_none() || e.high_context.is_none())
                    })
            } else {
                None
            };
        let cursor = Cursor {
            // The native stamp intentionally cannot match this sentinel.
            // The first read authenticates the complete prefix before reuse.
            stamp: format!("legacy:{}", r.get::<_, String>(1)?),
            generation,
            fingerprint: r.get(11)?,
            checkpoint: Checkpoint {
                offset,
                session_id,
                normalization,
                saw_metadata: true,
                inherits_history: r.get(5)?,
                model: r.get(6)?,
                project_id: r.get(7)?,
                skipping_oversized: r.get(8)?,
                session_started_ms: r.get::<_, Option<f64>>(13)?.map(ms).transpose()?,
                history_end_ordinal: r.get(14)?,
                replay_complete: r.get(15)?,
                parent_id: r.get(16)?,
                project_name: project_label(r.get(17)?),
                image_count: r.get(18)?,
                last_event,
            },
        };
        t.writer.save_cursor(&id, &cursor)?;
        t.writer
            .legacy_source(&id, r.get(9)?, r.get(10)?, r.get(12)?, backfill)?;
        t.checkpoints += 1;
    }
    // Some old sources no longer have a parsing state. Preserve their
    // pending status until that exact source is actually available again.
    let mut missing = db.prepare(
        "SELECT b.source_path FROM analytics_backfill_sources b
        LEFT JOIN parsing_state p ON p.source_path=b.source_path WHERE p.source_path IS NULL",
    )?;
    let mut rows = missing.query([])?;
    while let Some(row) = rows.next()? {
        quality.pending = true;
        t.writer
            .legacy_source(&row.get::<_, String>(0)?, 0, 0, false, true)?;
    }
    Ok(quality)
}
