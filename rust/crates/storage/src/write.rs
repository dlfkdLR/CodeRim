use super::{Error, Result, Store, Version, version};
use coderim_domain::{Usage, UsageEvent};
use coderim_ingest::{
    Batch, Checkpoint, Evidence, ImageEvent, NormalizationState, Platform, Source, merge_claude,
};
use rusqlite::{
    Connection, OptionalExtension, Savepoint, Transaction, TransactionBehavior, params,
};
mod boundary;
mod continuation;
mod conversation;
mod counterparts;
mod gaps;
mod origins;
pub(super) use boundary::remember_cutoff;
pub(super) use continuation::retire_checkpoints;

const INSERT_EVENT: &str = "INSERT INTO events SELECT
    ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15
    WHERE NOT EXISTS(SELECT 1 FROM excluded WHERE id=?1)
    ON CONFLICT(id) DO NOTHING";

enum Change {
    None,
    Inserted,
    Revised,
    Removed,
}

impl Change {
    fn apply(self, pending: &mut Option<super::Cached>, event: &UsageEvent) -> bool {
        match self {
            Self::None => return false,
            Self::Removed => {
                *pending = None;
                return false;
            }
            Self::Inserted => {
                if let Some(cache) = pending
                    && event.instant() <= (cache.bounds.now_ms, 0)
                {
                    cache
                        .summary
                        .observe(cache.bounds, event.occurred_ms, event.usage);
                }
            }
            // Only an actual revision invalidates the running summary.
            Self::Revised => *pending = None,
        }
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    pub stamp: String,
    pub fingerprint: String,
    pub checkpoint: Checkpoint,
    pub generation: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub id: String,
    pub parent_id: Option<String>,
    pub started_ms: Option<i64>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub legacy_image_count: i64,
}

impl Store {
    pub fn cursor(&self, source: &str) -> Result<Option<Cursor>> {
        let row = self
            .db
            .prepare_cached(
                "SELECT stamp,fingerprint,state,generation FROM checkpoints WHERE source=?1",
            )?
            .query_row([source], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?))
            })
            .optional()?;
        row.map(|(stamp, fingerprint, state, generation)| {
            Ok(Cursor {
                stamp,
                fingerprint,
                checkpoint: serde_json::from_str(&state)?,
                generation,
            })
        })
        .transpose()
    }
    /// The expected version must be captured before reading input.
    pub fn begin(&mut self, expected: Version) -> Result<Writer<'_>> {
        let tx = if self.db.is_autocommit() {
            WriteScope::Single(
                self.db
                    .transaction_with_behavior(TransactionBehavior::Immediate)?,
            )
        } else {
            WriteScope::Rebuild(self.db.savepoint()?)
        };
        if version(&tx)? != expected {
            return Err(Error::Conflict);
        }
        let pending = self
            .cached
            .get_mut()
            .take()
            .filter(|c| c.version == expected);
        let (replay_before, identity, cutoff_ns) = tx.query_row(
            "SELECT replay_before,identity_platform,cutoff_sub_ms_ns FROM metadata",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(Writer {
            conversation_profile: &self.conversation_profile,
            replay_before,
            identity,
            cutoff_ns,
            progress_only: tx.total_changes(),
            staged_evidence: Default::default(),
            pending,
            published: self.cached.get_mut(),
            tx,
            provider: self.provider,
            cutoff: expected.cutoff_ms,
        })
    }
}

// Explicit rebuilds hold the outer write lock until all sources are
// rechecked. A released batch savepoint is still rolled back on failure.
enum WriteScope<'db> {
    Single(Transaction<'db>),
    Rebuild(Savepoint<'db>),
}

impl std::ops::Deref for WriteScope<'_> {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Single(tx) => tx,
            Self::Rebuild(tx) => tx,
        }
    }
}

impl WriteScope<'_> {
    fn commit(self) -> rusqlite::Result<()> {
        match self {
            Self::Single(tx) => tx.commit(),
            Self::Rebuild(tx) => tx.commit(),
        }
    }
}

pub struct Writer<'db> {
    conversation_profile: &'db str,
    tx: WriteScope<'db>,
    pending: Option<super::Cached>,
    published: &'db mut Option<super::Cached>,
    provider: Source,
    cutoff: Option<i64>,
    cutoff_ns: u32,
    replay_before: Option<i64>,
    identity: Option<String>,
    progress_only: u64,
    staged_evidence: std::collections::BTreeMap<(String, u64, i64), u64>,
}

/// event-v2 intentionally omits the write split and descriptive metadata.
/// Copies describe the same cumulative reading relative to different
/// baselines. Never widen a delta on replay. Only a proven earlier counter
/// can narrow it (see gaps). For equal input/output totals keep Windows'
/// intact split preference rather than independent component maxima.
fn merge_codex(first: &mut UsageEvent, next: &UsageEvent, platform: Platform) -> bool {
    let before = first.usage;
    let incoming = next.usage;
    let mut changed = false;
    let rank = |u: Usage| (u.input, u.cached, u.cache_write.unwrap_or_default());
    if platform == Platform::Windows {
        if incoming.input == before.input
            && incoming.output == before.output
            && rank(incoming) > rank(before)
        {
            first.usage = incoming;
        }
        if first.instant() > next.instant() {
            first.occurred_ms = next.occurred_ms;
            first.sub_ms_ns = next.sub_ms_ns;
            changed = true;
        }
    }
    let same_delta = first.usage.input == incoming.input
        && first.usage.cached == incoming.cached
        && first.usage.output == incoming.output;
    if same_delta {
        first.usage.cache_write = first.usage.cache_write.or(incoming.cache_write);
    }
    if same_delta && first.high_context.is_none() && next.high_context.is_some() {
        first.high_context = next.high_context;
        changed = true;
    }
    if first.model.as_deref().is_none_or(|s| s == "unknown")
        && next.model.as_deref().is_some_and(|s| s != "unknown")
    {
        first.model.clone_from(&next.model);
        changed = true;
    }
    if first.project_id.as_deref().is_none_or(|s| s == "unknown")
        && next.project_id.as_deref().is_some_and(|s| s != "unknown")
    {
        first.project_id.clone_from(&next.project_id);
        first.project_name.clone_from(&next.project_name);
        changed = true;
    } else if first.project_id == next.project_id
        && first.project_name.is_none()
        && next.project_name.is_some()
    {
        first.project_name.clone_from(&next.project_name);
        changed = true;
    }
    if first.parent_id.is_none() && next.parent_id.is_some() {
        first.parent_id.clone_from(&next.parent_id);
        changed = true;
    }
    changed || before != first.usage
}

impl Writer<'_> {
    pub fn commit(self) -> Result<Version> {
        // Account for every row change unless explicitly recognized as a
        // cursor-only operation. Exclusions and repairs can change history
        // even when the number of inserted events is zero.
        let changed = self.tx.total_changes() != self.progress_only;
        self.tx.execute(
            "UPDATE metadata SET revision=revision+1,
            history_revision=CASE WHEN ?1 THEN revision+1 ELSE history_revision END",
            [changed],
        )?;
        let current = version(&self.tx)?;
        self.tx.commit()?;
        *self.published = self.pending.map(|cached| super::Cached {
            version: current,
            ..cached
        });
        Ok(current)
    }

    fn bind_platform(&mut self, platform: Platform) -> Result<()> {
        match self.identity.as_deref() {
            Some(name) if name == platform.name() => Ok(()),
            Some(_) => Err(Error::PlatformMismatch),
            None => {
                self.tx.execute(
                    "UPDATE metadata SET identity_platform=?1",
                    [platform.name()],
                )?;
                self.identity = Some(platform.name().into());
                Ok(())
            }
        }
    }

    fn excluded(&self, ms: i64, ns: u32) -> bool {
        self.cutoff.is_some_and(|t| (ms, ns) <= (t, self.cutoff_ns))
    }

    pub fn restore_cutoff_fraction(&mut self, ns: u32) -> Result<()> {
        if ns >= 1_000_000 || self.cutoff.is_none() || self.tx.execute(
            "UPDATE metadata SET cutoff_sub_ms_ns=?1 WHERE revision=0 AND identity_platform='macos'",[ns])? != 1
        {
            return Err(Error::Invalid);
        }
        self.cutoff_ns = ns;
        Ok(())
    }

    pub fn restore_quality(&mut self, undated: bool, through: Option<i64>) -> Result<()> {
        if self.tx.execute(
            "UPDATE metadata SET legacy_undated=?1,legacy_through=?2
             WHERE revision=0 AND identity_platform='macos'",
            params![undated, through],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        self.pending = None;
        Ok(())
    }

    /// Opaque historical IDs cannot safely be matched to newly computed IDs.
    /// Quarantine overlapping input rather than counting it twice.
    pub fn block_ambiguous_replay(&mut self, through_ms: i64) -> Result<()> {
        self.tx
            .execute("UPDATE metadata SET replay_before=?1", [through_ms])?;
        self.replay_before = Some(through_ms);
        Ok(())
    }

    pub fn restore_origin(
        &mut self,
        origin: &str,
        version: i64,
        fingerprint: &str,
        at: i64,
        epoch: i64,
        cutoff: Option<i64>,
    ) -> Result<()> {
        self.bind_platform(match origin {
            "macos" => Platform::Mac,
            "windows" => Platform::Windows,
            _ => return Err(Error::Invalid),
        })?;
        // Only a freshly-created destination may receive a legacy epoch.
        let changed = self.tx.execute(
            "UPDATE metadata SET epoch=?1,cutoff_ms=?2,activation_id=lower(hex(randomblob(16)))
            WHERE revision=0 AND epoch=0
            AND NOT EXISTS(SELECT 1 FROM events) AND NOT EXISTS(SELECT 1 FROM migrations)",
            params![epoch, cutoff],
        )?;
        if changed != 1 {
            return Err(Error::Conflict);
        }
        self.tx.execute(
            "INSERT INTO migrations VALUES(?1,?2,?3,?4)",
            params![origin, version, fingerprint, at],
        )?;
        self.cutoff = cutoff;
        Ok(())
    }

    pub fn exclude(&mut self, id: &str) -> Result<()> {
        if self.exclude_id(id)? {
            self.pending = None;
        }
        Ok(())
    }

    fn exclude_id(&self, id: &str) -> Result<bool> {
        self.exclude_answer(id)?;
        self.tx
            .prepare_cached("INSERT OR IGNORE INTO excluded VALUES(?1)")?
            .execute([id])?;
        let removed = self
            .tx
            .prepare_cached("DELETE FROM events WHERE id=?1")?
            .execute([id])?;
        self.tx
            .prepare_cached("DELETE FROM images WHERE id=?1")?
            .execute([id])?;
        Ok(removed != 0)
    }

    pub fn image(&mut self, item: &ImageEvent) -> Result<()> {
        self.insert_image(item).map(|_| ())
    }

    fn insert_image(&self, item: &ImageEvent) -> Result<bool> {
        if self
            .replay_before
            .is_some_and(|time| item.occurred_ms <= time)
        {
            return Ok(false);
        }
        if self.excluded(item.occurred_ms, item.sub_ms_ns) {
            return Ok(false);
        }
        let inserted = self
            .tx
            .prepare_cached(
                "INSERT INTO images SELECT ?1,?2,?3,?4,?5
            WHERE NOT EXISTS(SELECT 1 FROM excluded WHERE id=?1) ON CONFLICT(id) DO NOTHING",
            )?
            .execute(params![
                item.id,
                item.session_id,
                item.occurred_ms,
                item.count,
                item.sub_ms_ns
            ])?;
        Ok(inserted != 0)
    }

    pub fn evidence(&mut self, source: &str, item: &Evidence) -> Result<()> {
        if self.excluded(item.occurred_ms, item.sub_ms_ns) {
            return Ok(());
        }
        if let Some(cache) = &mut self.pending
            && (item.occurred_ms, item.sub_ms_ns) <= (cache.bounds.now_ms, 0)
        {
            cache.summary.repair(cache.bounds, item.occurred_ms);
        }
        self.tx
            .prepare_cached("INSERT OR IGNORE INTO evidence VALUES(?1,?2,?3,?4,?5)")?
            .execute(params![
                source,
                item.position,
                item.occurred_ms,
                item.reason,
                item.sub_ms_ns
            ])?;
        Ok(())
    }

    pub fn session(&mut self, item: &Session) -> Result<()> {
        if item.id.is_empty() {
            return Err(Error::Invalid);
        }
        self.tx.prepare_cached("INSERT INTO sessions VALUES(?1,?2,?3,?4,?5,?6)
            ON CONFLICT(id) DO UPDATE SET
            parent_id=coalesce(sessions.parent_id,excluded.parent_id),
            started_ms=coalesce(min(sessions.started_ms,excluded.started_ms),sessions.started_ms,excluded.started_ms),
            project_id=coalesce(excluded.project_id,sessions.project_id),
            project_name=CASE WHEN excluded.project_id IS NULL OR excluded.project_id=sessions.project_id
                THEN coalesce(excluded.project_name,sessions.project_name) ELSE excluded.project_name END,
            legacy_image_count=max(sessions.legacy_image_count,excluded.legacy_image_count)")?
            .execute(params![item.id,item.parent_id,item.started_ms,item.project_id,item.project_name,item.legacy_image_count])?;
        Ok(())
    }

    pub fn event(&mut self, next: &UsageEvent) -> Result<bool> {
        let platform = match self.identity.as_deref() {
            Some("macos") => Platform::Mac,
            Some("windows") => Platform::Windows,
            _ => Platform::native(),
        };
        self.bind_platform(platform)?;
        self.event_for(next, platform, None)
    }

    fn event_for(
        &mut self,
        next: &UsageEvent,
        platform: Platform,
        origin: Option<i64>,
    ) -> Result<bool> {
        let mut statement = self.tx.prepare_cached(INSERT_EVENT)?;
        let change = self.event_change(&mut statement, next, platform, origin)?;
        Ok(change.apply(&mut self.pending, next))
    }

    fn event_change(
        &self,
        statement: &mut rusqlite::Statement<'_>,
        next: &UsageEvent,
        platform: Platform,
        origin: Option<i64>,
    ) -> Result<Change> {
        if next.provider != self.provider.as_str() || next.id.is_empty() || !next.usage.is_valid() {
            return Err(Error::Invalid);
        }
        if self.excluded(next.occurred_ms, next.sub_ms_ns) {
            if self.provider == Source::Claude {
                return Ok(if self.exclude_id(&next.id)? {
                    Change::Removed
                } else {
                    Change::None
                });
            }
            return Ok(Change::None);
        }
        if self
            .replay_before
            .is_some_and(|time| next.occurred_ms <= time)
        {
            return Ok(Change::None);
        }
        let u = next.usage;
        let added = statement.execute(params![
            next.id,
            next.occurred_ms,
            next.session_id,
            next.parent_id,
            next.model,
            next.project_id,
            next.project_name,
            u.input,
            u.cached,
            u.cache_write,
            u.output,
            next.high_context,
            next.position,
            next.sub_ms_ns,
            origin
        ])?;
        if added > 0 {
            return Ok(Change::Inserted);
        }
        let existing = self
            .tx
            .prepare_cached(
                "SELECT at,session_id,parent_id,model,project_id,project_name,
            input,cached,written,output,high_context,position,sub_ms_ns FROM events WHERE id=?1",
            )?
            .query_row([&next.id], |r| {
                Ok(UsageEvent {
                    id: next.id.clone(),
                    provider: next.provider.clone(),
                    occurred_ms: r.get(0)?,
                    sub_ms_ns: r.get(12)?,
                    session_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    model: r.get(3)?,
                    project_id: r.get(4)?,
                    project_name: r.get(5)?,
                    usage: Usage {
                        input: r.get(6)?,
                        cached: r.get(7)?,
                        cache_write: r.get(8)?,
                        output: r.get(9)?,
                    },
                    high_context: r.get(10)?,
                    position: r.get(11)?,
                })
            })
            .optional()?;
        let Some(mut event) = existing else {
            return Ok(Change::None);
        };
        let changed = match self.provider {
            Source::Claude => merge_claude(&mut event, next),
            Source::Codex => merge_codex(&mut event, next, platform),
        };
        if !changed {
            return Ok(Change::None);
        }
        let u = event.usage;
        self.tx.prepare_cached("UPDATE events SET at=?2,session_id=?3,parent_id=?4,model=?5,project_id=?6,
            project_name=?7,input=?8,cached=?9,written=?10,output=?11,high_context=?12,position=?13,sub_ms_ns=?14 WHERE id=?1")?
            .execute(params![event.id,event.occurred_ms,event.session_id,event.parent_id,event.model,event.project_id,
                        event.project_name,u.input,u.cached,u.cache_write,u.output,event.high_context,event.position,event.sub_ms_ns])?;
        Ok(Change::Revised)
    }

    pub fn save_cursor(&mut self, source: &str, cursor: &Cursor) -> Result<()> {
        let data = serde_json::to_string(&cursor.checkpoint)?;
        // This cursor is device-wide. Replaying a second profile with the
        // same digest must not make the first profile stale in turn.
        self.progress_only += self
            .tx
            .prepare_cached(
                "INSERT OR IGNORE INTO conversation_stale
             SELECT id FROM conversation_sources WHERE source=?1 AND profile<>?2
               AND NOT EXISTS (SELECT 1 FROM checkpoints WHERE source=?1 AND fingerprint=?3)",
            )?
            .execute(params![
                source,
                self.conversation_profile,
                cursor.fingerprint
            ])? as u64;
        let changed = self
            .tx
            .prepare_cached("INSERT OR REPLACE INTO checkpoints VALUES(?1,?2,?3,?4,?5)")?
            .execute(params![
                source,
                cursor.stamp,
                cursor.fingerprint,
                data,
                cursor.generation
            ])?;
        self.progress_only += changed as u64;
        Ok(())
    }

    pub fn legacy_counter(&mut self, id: &str, counter: &NormalizationState) -> Result<()> {
        self.tx
            .prepare_cached("INSERT INTO legacy_counters VALUES(?1,?2)")?
            .execute(params![id, serde_json::to_string(counter)?])?;
        Ok(())
    }
    pub fn legacy_source(
        &mut self,
        id: &str,
        observed_size: i64,
        modified_ns: i64,
        pending: bool,
        backfill: bool,
    ) -> Result<()> {
        self.tx
            .prepare_cached("INSERT INTO legacy_sources VALUES(?1,?2,?3,?4,?5)")?
            .execute(params![id, observed_size, modified_ns, pending, backfill])?;
        Ok(())
    }

    pub(crate) fn batch(
        &mut self,
        source: &str,
        batch: &mut Batch,
        platform: Platform,
        terminal: bool,
    ) -> Result<u64> {
        self.bind_platform(platform)?;
        let mut changed = 0;
        if self.provider == Source::Codex {
            changed += self.match_counterparts(batch, platform)?;
        }
        let c = &batch.checkpoint;
        let mut owners = std::collections::BTreeMap::new();
        let mut touched_current = false;
        for id in &batch.excluded_ids {
            self.exclude(id)?
        }
        self.conversation_batch(source, batch)?;
        let origin = if batch.events.is_empty() && batch.images.is_empty() {
            None
        } else {
            Some(self.origin(source)?)
        };
        let mut statement = self.tx.prepare_cached(INSERT_EVENT)?;
        let mut links = self.tx.prepare_cached(origins::LINK_EVENT)?;
        let mut steps = batch.counters.iter().peekable();
        for (index, event) in batch.events.iter().enumerate() {
            let change = self.event_change(&mut statement, event, platform, origin)?;
            if !matches!(change, Change::Inserted) {
                self.progress_only += links.execute(params![event.id, origin])? as u64;
            }
            if let Some(step) = steps.next_if(|step| step.index == index)
                && matches!(change, Change::Inserted)
            {
                if step.last.is_none() {
                    self.tx
                        .prepare_cached("INSERT INTO codex_missing_last VALUES(?1)")?
                        .execute([&event.id])?;
                }
                self.track_gap(source, event, step)?;
            }
            if change.apply(&mut self.pending, event) {
                changed += 1;
                if event.session_id == c.session_id {
                    touched_current = true;
                } else if let Some(id) = &event.session_id {
                    // A single Claude file may interleave multiple agents.
                    let owner = owners.entry(id).or_insert_with(|| Session {
                        id: id.clone(),
                        parent_id: event.parent_id.clone(),
                        started_ms: Some(event.occurred_ms),
                        ..Session::default()
                    });
                    owner.started_ms = owner.started_ms.min(Some(event.occurred_ms));
                    if event.project_id.is_some() {
                        owner.project_id.clone_from(&event.project_id);
                        owner.project_name.clone_from(&event.project_name);
                    }
                }
            }
        }
        drop(statement);
        drop(links);
        for item in &batch.images {
            let inserted = self.insert_image(item)?;
            touched_current |= inserted;
            self.progress_only +=
                self.tx
                    .prepare_cached(origins::LINK_IMAGE)?
                    .execute(params![item.id, origin, inserted])? as u64;
        }
        for item in &batch.evidence {
            self.native_evidence(source, item)?;
        }
        if terminal && self.provider == Source::Codex {
            self.progress_only += self
                .tx
                .prepare_cached(
                    "UPDATE codex_gaps SET confirmed=1,pending_source=NULL WHERE pending_source=?1",
                )?
                .execute([source])? as u64;
        }
        let mut resolved_points = continuation::Counters::new();
        if self.provider == Source::Codex
            && platform == Platform::Mac
            && (terminal || batch.continuation.is_some() || !batch.counters.is_empty())
            && let Some(id) = &c.session_id
        {
            let resolved =
                self.reconcile_segments(source, id, batch, terminal, &mut resolved_points)?;
            touched_current |= resolved != 0;
            changed += resolved;
        }
        if self.provider == Source::Codex {
            // A rotated rich head confirmed above can also settle an
            // earlier missing-last copy during the same transaction.
            changed +=
                self.reconcile_cutoff(source, batch, platform, terminal, &mut resolved_points)?;
        }
        if self.provider == Source::Codex
            && let Some(id) = &c.session_id
            && (!batch.counters.is_empty() || !resolved_points.is_empty())
        {
            changed += self.refine_gaps(id, batch, resolved_points)?;
        }
        for owner in owners.values() {
            self.native_session(owner)?;
        }
        if let Some(id) = &c.session_id
            && touched_current
        {
            self.native_session(&Session {
                id: id.clone(),
                parent_id: c.parent_id.clone(),
                started_ms: c.session_started_ms,
                project_id: c.project_id.clone(),
                project_name: c.project_name.clone(),
                legacy_image_count: 0,
            })?;
            // A v18 checkpoint can authenticate its old prefix without
            // replaying a single old image. Its cumulative count remains
            // the floor until all dated attachments have been observed.
            if self.provider == Source::Codex && !batch.images.is_empty() {
                self.tx
                    .prepare_cached(
                        "UPDATE sessions SET legacy_image_count=max(legacy_image_count,?1)
                     WHERE id=?2 AND legacy_image_count>0
                       AND EXISTS(SELECT 1 FROM legacy_sources WHERE source=?3)",
                    )?
                    .execute(params![c.image_count, id, source])?;
            }
        }
        if !touched_current
            && batch.project_changed
            && let Some(id) = &c.session_id
            && c.normalization
                .last_observed_ms
                .is_some_and(|ms| !self.excluded(ms, c.normalization.last_sub_ms_ns))
        {
            // A context-only tail may classify earlier events through their
            // session fallback. Do not create a session, replace event-level
            // projects or overwrite a different source's known project.
            let revised = self
                .tx
                .prepare_cached(
                    "UPDATE sessions SET project_id=?2,project_name=?3
                 WHERE id=?1 AND (project_id IS NOT ?2 OR project_name IS NOT ?3)
                   AND ((project_id IS NULL AND project_name IS NULL) OR project_id=(
                      SELECT json_extract(state,'$.project_id') FROM checkpoints
                      WHERE source=?4 AND json_extract(state,'$.session_id')=?1))
                   AND EXISTS(SELECT 1 FROM events WHERE session_id=?1 AND project_id IS NULL)",
                )?
                .execute(params![id, c.project_id, c.project_name, source])?;
            changed += revised as u64;
        }
        if terminal
            && self
                .tx
                .prepare_cached(
                    "UPDATE legacy_sources SET backfill=0 WHERE source=?1 AND backfill=1",
                )?
                .execute([source])?
                != 0
        {
            self.pending = None;
        }
        Ok(changed)
    }
}
