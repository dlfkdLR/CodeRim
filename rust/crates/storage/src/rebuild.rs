//! An explicit rebuild is a single SQLite transaction. An ordinary
//! collection remains incremental, including its crash-resume boundaries.
use super::{Collector, Error, Progress, Result, Scan, Store};
use crate::collect::{open, source_marker, stamp};
use coderim_ingest::{Checkpoint, Context, UNRESOLVED_BASELINE, read_batch_precise};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::BTreeSet,
    fs,
    io::BufReader,
    path::{Path, PathBuf},
};

struct Rebuild<'a>(&'a mut Store);

impl Drop for Rebuild<'_> {
    fn drop(&mut self) {
        if !self.0.db.is_autocommit() {
            let _ = self.0.db.execute_batch("ROLLBACK");
        }
        self.0.cached.get_mut().take();
        self.0.checked_platform.set(None);
    }
}

// Preflight previously owned files. A different session can rotate onto
// exactly the same path. It is not evidence that the former session can be
// thrown away. Gather logical owners without retaining log bodies.
fn prepare_replacements(
    store: &Store,
    input: &Path,
    reader: &Collector<'_>,
    source: &str,
    now_ms: i64,
    signal: &mut impl FnMut(Progress) -> Result<()>,
) -> Result<u64> {
    let db = &store.db;
    db.prepare_cached("INSERT OR IGNORE INTO rebuild_files VALUES(?1)")?
        .execute([source])?;
    let Some(id) = db
        .prepare_cached("SELECT id FROM native_sources WHERE source=?1")?
        .query_row([source], |r| r.get::<_, i64>(0))
        .optional()?
    else {
        return Ok(0);
    };
    let ctx = Context {
        source: store.provider(),
        filename: input.to_str().ok_or(Error::UnsafePath)?,
        project_key: reader.project_key,
        cutoff_ms: store.version()?.cutoff_ms,
        now_ms,
    };
    let fraction = store.cutoff_sub_ms_ns()?;
    let file = open(input)?;
    let length = file.metadata()?.len();
    let mut stream = BufReader::with_capacity(64 * 1024, file);
    let mut point = Checkpoint::default();
    let mut sessions = BTreeSet::new();
    while point.offset < length {
        signal(Progress::Verifying)?;
        let batch = read_batch_precise(
            &mut stream,
            &point,
            &ctx,
            reader.lines_per_batch,
            reader.platform,
            fraction,
        )?;
        if batch.incomplete || batch.checkpoint.offset <= point.offset {
            return Err(Error::SourceChanged);
        }
        // A damaged replacement must not evict otherwise valid history.
        // An unresolved head can still be resolved by another rotated log.
        if batch
            .evidence
            .iter()
            .any(|e| e.reason != UNRESOLVED_BASELINE)
        {
            return Err(Error::Invalid);
        }
        for session in batch
            .events
            .iter()
            .map(|e| &e.session_id)
            .chain(batch.images.iter().map(|e| &e.session_id))
        {
            let key = session.as_deref().unwrap_or("");
            if !sessions.contains(key) {
                sessions.insert(key.to_owned());
            }
        }
        point = batch.checkpoint;
    }
    if point.offset != length || point.skipping_oversized {
        return Err(Error::SourceChanged);
    }
    // A complete explicit zero can supersede an earlier nonzero reading.
    // An empty file or a header by itself cannot establish that fact.
    if let Some(at) = point.normalization.last_observed_ms
        && !point.normalization.partial
        && point
            .normalization
            .high_water
            .is_some_and(|usage| usage.total() == 0)
        && ctx
            .cutoff_ms
            .is_none_or(|cutoff| (at, point.normalization.last_sub_ms_ns) > (cutoff, fraction))
    {
        sessions.insert(point.session_id.unwrap_or_default());
    }
    for session in sessions {
        db.prepare_cached("INSERT OR IGNORE INTO rebuild_sessions VALUES(?1,?2)")?
            .execute(params![id, session])?;
    }
    Ok(length)
}

fn replace(db: &Connection, profile: &str) -> Result<u64> {
    // Shared observations survive whenever at least one copy is absent.
    // Imported rows have no native_* entries and cannot enter these sets.
    let events = db.execute(
        "DELETE FROM events AS e WHERE EXISTS(
              SELECT 1 FROM rebuild_sessions x WHERE x.source=e.native_source
                AND x.session=coalesce(e.session_id,''))
         AND NOT EXISTS(
             SELECT 1 FROM native_events n WHERE n.event=e.id AND NOT EXISTS(
                 SELECT 1 FROM rebuild_sessions x WHERE x.source=n.source
                   AND x.session=coalesce(e.session_id,'')))",
        [],
    )?;
    let images = db.execute(
        "DELETE FROM images AS i WHERE EXISTS(SELECT 1 FROM native_images WHERE image=i.id)
         AND NOT EXISTS (
             SELECT 1 FROM native_images n WHERE n.image=i.id AND NOT EXISTS(
                 SELECT 1 FROM rebuild_sessions x WHERE x.source=n.source
                   AND x.session=coalesce(i.session_id,'')))",
        [],
    )?;
    let evidence = db.execute(
        "DELETE FROM evidence WHERE (source,position,at) IN (
             SELECT source,position,at FROM native_evidence JOIN rebuild_files USING(source)
         )",
        [],
    )?;
    let sessions = db.execute(
        "DELETE FROM sessions AS s
         WHERE s.id IN (SELECT session FROM native_sessions JOIN rebuild_sessions USING(session))
           AND s.legacy_image_count=0
           AND NOT EXISTS(SELECT 1 FROM events WHERE session_id=s.id)
           AND NOT EXISTS(SELECT 1 FROM images WHERE session_id=s.id)",
        [],
    )?;
    // Source markers and lookup-only tiers do not represent new activity.
    // Count histories explicitly because SQLite omits cascades from changes().
    let charts = db.query_row(
        "SELECT count(*) FROM conversation_sources s JOIN rebuild_files USING(source)
         WHERE profile=?1 AND (
            EXISTS (SELECT 1 FROM conversation_events WHERE source=s.id)
            OR EXISTS (SELECT 1 FROM conversation_turns WHERE source=s.id)
         )",
        [profile],
        |r| r.get::<_, usize>(0),
    )?;
    db.execute(
        "DELETE FROM conversation_sources
         WHERE profile=?1 AND source IN (SELECT source FROM rebuild_files)",
        [profile],
    )?;
    db.execute_batch(
        "DELETE FROM native_events WHERE (event,source) IN (
             SELECT n.event,n.source FROM native_events n JOIN events e ON e.id=n.event
             JOIN rebuild_sessions x ON x.source=n.source AND x.session=coalesce(e.session_id,''));
         UPDATE events AS e SET native_source=(
             SELECT min(source) FROM native_events WHERE event=e.id
         ) WHERE e.id IN (SELECT event FROM native_events) AND EXISTS(
             SELECT 1 FROM rebuild_sessions x WHERE x.source=e.native_source
               AND x.session=coalesce(e.session_id,''));
         DELETE FROM native_events WHERE (event,source) IN (
             SELECT id,native_source FROM events WHERE id IN (SELECT event FROM native_events));
         DELETE FROM native_images WHERE (image,source) IN (
             SELECT n.image,n.source FROM native_images n JOIN images i ON i.id=n.image
             JOIN rebuild_sessions x ON x.source=n.source AND x.session=coalesce(i.session_id,''));
         DELETE FROM checkpoints WHERE source IN (SELECT source FROM rebuild_files);
         DROP TABLE rebuild_sessions;
         DROP TABLE rebuild_files;",
    )?;
    let changed = events + images + evidence + sessions + charts;
    if changed != 0 {
        db.execute_batch("UPDATE metadata SET revision=revision+1,history_revision=revision+1;")?;
    }
    Ok(changed as u64)
}

impl Collector<'_> {
    /// Re-read a complete, discovered input set. Only this operation can
    /// supersede prior native projections. Neither missing sources nor
    /// imported rows are considered corrected by a checkpoint reset.
    /// The per-batch `AfterCommit` signal means a savepoint was released.
    /// The outer transaction is not visible to readers until success.
    pub fn rebuild_with(
        &self,
        store: &mut Store,
        files: &[PathBuf],
        now_ms: i64,
        mut signal: impl FnMut(Progress) -> Result<()>,
    ) -> Result<Scan> {
        store.check_platform(self.platform)?;
        let expected = store.version()?;
        signal(Progress::Verifying)?;
        if files.is_empty() {
            return Ok(Scan::default());
        }
        store.db.execute_batch("BEGIN IMMEDIATE")?;
        let work = Rebuild(store);
        if work.0.version()? != expected {
            return Err(Error::Conflict);
        }
        work.0.db.execute_batch(
            "CREATE TEMP TABLE rebuild_files(source TEXT PRIMARY KEY) WITHOUT ROWID;
             CREATE TEMP TABLE rebuild_sessions(
               source INTEGER, session TEXT, PRIMARY KEY(source,session)
             ) WITHOUT ROWID;",
        )?;
        let mut checked = Vec::new();
        let mut scan = Scan::default();
        for path in files {
            signal(Progress::Verifying)?;
            let fingerprint = stamp(&fs::symlink_metadata(path)?)?;
            let canonical = path.canonicalize()?;
            let filename = canonical.to_str().ok_or(Error::UnsafePath)?;
            let (source, _) = source_marker(work.0, filename, self.platform)?;
            scan.verified_bytes +=
                prepare_replacements(work.0, &canonical, self, &source, now_ms, &mut signal)?;
            checked.push((path, fingerprint));
        }
        signal(Progress::BeforeCommit)?;
        scan.changed = replace(&work.0.db, &work.0.conversation_profile)?;
        scan.replaced = scan.changed > 0;
        for (path, _) in &checked {
            let part = self.collect_with(work.0, path, now_ms, &mut signal)?;
            if part.incomplete {
                return Err(Error::SourceChanged);
            }
            scan.parsed_bytes += part.parsed_bytes;
            scan.verified_bytes += part.verified_bytes;
            scan.batches += part.batches;
            scan.lines += part.lines;
            scan.changed += part.changed;
            scan.replaced |= part.replaced;
        }
        signal(Progress::Staged)?;
        for (path, expected) in checked {
            if stamp(&fs::symlink_metadata(path)?)? != expected {
                return Err(Error::SourceChanged);
            }
        }
        work.0.db.execute_batch("COMMIT")?;
        Ok(scan)
    }
}
