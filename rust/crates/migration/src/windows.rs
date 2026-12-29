use super::{Error, Result, Stage, project_label, verify::Transfer};
use coderim_domain::{Usage, UsageEvent};
use coderim_ingest::ImageEvent;
use coderim_storage::Session;
use rusqlite::{Connection, OptionalExtension};

pub(super) fn read(
    db: &Connection,
    t: &mut Transfer<'_>,
    digest: &str,
    signal: &mut impl FnMut(Stage) -> Result<()>,
) -> Result<()> {
    let id = t.source.as_str();
    let cutoff: Option<i64> = db
        .query_row("SELECT time FROM cutoffs WHERE provider=?1", [id], |r| {
            r.get(0)
        })
        .optional()?;
    t.writer
        .restore_origin("windows", 2, digest, t.bounds.now_ms, 0, cutoff)?;
    let mut stmt = db.prepare("SELECT id FROM exclusions WHERE provider=?1")?;
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        t.exclude(&row.get::<_, String>(0)?)?;
    }

    let mut stmt=db.prepare("WITH keys AS (
        SELECT id FROM session_links WHERE provider=?1 UNION SELECT id FROM session_metadata WHERE provider=?1
        ) SELECT keys.id,l.parentId,m.started,m.project FROM keys
        LEFT JOIN session_links l ON l.id=keys.id AND l.provider=?1
        LEFT JOIN session_metadata m ON m.id=keys.id AND m.provider=?1")?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        t.session(Session {
            id: r.get(0)?,
            parent_id: r.get(1)?,
            started_ms: r.get(2)?,
            project_name: project_label(r.get(3)?),
            ..Session::default()
        })?;
    }

    let mut stmt = db.prepare("SELECT id,session,time,count FROM attachments WHERE provider=?1")?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        t.image(ImageEvent {
            id: r.get(0)?,
            session_id: r.get(1)?,
            occurred_ms: r.get(2)?,
            sub_ms_ns: 0,
            count: r.get(3)?,
            position: 0,
        })?;
    }

    let mut stmt = db.prepare("SELECT id,time FROM repaired_events WHERE provider=?1")?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        t.evidence(&r.get::<_, String>(0)?, 0, r.get(1)?, "legacy repair")?;
    }

    let mut stmt=db.prepare("SELECT e.id,e.time,e.session,l.parentId,e.model,e.projectId,e.project,
        e.input,e.cached,e.written,e.output,e.highContext FROM events e
        LEFT JOIN session_links l ON e.provider=l.provider AND e.session=l.id WHERE e.provider=?1 ORDER BY e.id")?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        if t.orphaned.is_multiple_of(512) {
            signal(Stage::Convert)?
        }
        let plain: i64 = r.get(7)?;
        let cached: i64 = r.get(8)?;
        let cache_write: Option<i64> = r.get(9)?;
        if plain < 0 {
            return Err(Error::Invalid);
        }
        let input = plain
            .checked_add(cached)
            .and_then(|n| n.checked_add(cache_write.unwrap_or(0)))
            .ok_or(Error::Invalid)?;
        let usage = Usage {
            input,
            cached,
            cache_write,
            output: r.get(10)?,
        };
        t.event(UsageEvent {
            id: r.get(0)?,
            provider: id.into(),
            occurred_ms: r.get(1)?,
            sub_ms_ns: 0,
            session_id: r.get(2)?,
            parent_id: r.get(3)?,
            model: r.get(4)?,
            project_id: r.get(5)?,
            project_name: project_label(r.get(6)?),
            usage,
            high_context: r.get(11)?,
            position: 0,
        })?;
        // v2 has no recorded source checkpoint. This does not imply the log was deleted.
        t.orphaned += 1;
    }
    Ok(())
}
