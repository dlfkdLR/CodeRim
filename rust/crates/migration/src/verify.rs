use super::{Bounds, Error, Result, Source, Store, Summary, Usage, Writer};
use coderim_domain::UsageEvent;
use coderim_ingest::{Evidence, ImageEvent};
use coderim_storage::Session;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The report contains aggregate counts and digests. Only the in-process
/// comparison uses individual IDs, project names and session relationships.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Breakdown {
    pub summary: Summary,
    pub events: u64,
    pub models: usize,
    pub projects: usize,
    pub sessions: usize,
    pub digest: String,
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub source: Source,
    pub origin_version: i64,
    pub before: Breakdown,
    pub after: Breakdown,
    pub revision: i64,
    pub images: i64,
    pub excluded: u64,
    pub checkpoints: u64,
    pub history_without_source: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanned_files: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_files: Option<u64>,
    pub uncertain_ids: u64,
    pub cutoff_ms: Option<i64>,
    #[serde(default)]
    pub cutoff_sub_ms_ns: Option<u32>,
}

struct Totals {
    summary: Summary,
    events: u64,
    groups: [BTreeMap<String, Usage>; 3],
    digest: Sha256,
}
impl Totals {
    fn new(bounds: Bounds) -> Self {
        Self {
            summary: Summary::empty(bounds),
            events: 0,
            groups: Default::default(),
            digest: Sha256::new(),
        }
    }
    fn observe(&mut self, event: &UsageEvent, bounds: Bounds) {
        self.events += 1;
        if event.instant() <= (bounds.now_ms, 0) {
            self.summary.observe(bounds, event.occurred_ms, event.usage);
            for (map, key) in
                self.groups
                    .iter_mut()
                    .zip([&event.model, &event.project_id, &event.session_id])
            {
                let group = map
                    .entry(key.clone().unwrap_or_default())
                    .or_insert(Usage::ZERO);
                *group = group.saturated_sum(event.usage);
            }
        }
        // Deterministic, length-framed fields. Both iterators order by event key.
        let bytes = serde_json::to_vec(event).expect("serializable integer event");
        self.digest.update((bytes.len() as u64).to_le_bytes());
        self.digest.update(bytes);
    }

    fn finish(self) -> Breakdown {
        Breakdown {
            summary: self.summary,
            events: self.events,
            models: self.groups[0].len(),
            projects: self.groups[1].len(),
            sessions: self.groups[2].len(),
            digest: format!("{:x}", self.digest.finalize()),
        }
    }
}

pub(super) struct Transfer<'db> {
    pub writer: Writer<'db>,
    pub source: Source,
    pub bounds: Bounds,
    totals: Totals,
    pub images: i64,
    pub excluded: u64,
    pub checkpoints: u64,
    pub orphaned: u64,
    pub uncertain: u64,
    pub watermark: Option<i64>,
    cutoff_ns: u32,
}

impl<'db> Transfer<'db> {
    pub fn new(writer: Writer<'db>, source: Source, bounds: Bounds) -> Self {
        Self {
            writer,
            source,
            bounds,
            totals: Totals::new(bounds),
            images: 0,
            excluded: 0,
            checkpoints: 0,
            orphaned: 0,
            uncertain: 0,
            watermark: None,
            cutoff_ns: 999_999,
        }
    }
    pub fn exclude(&mut self, id: &str) -> Result<()> {
        self.writer.exclude(id)?;
        self.excluded += 1;
        Ok(())
    }
    pub fn image(&mut self, image: ImageEvent) -> Result<()> {
        self.images = self.images.checked_add(image.count).ok_or(Error::Invalid)?;
        self.writer.image(&image)?;
        Ok(())
    }
    pub fn session(&mut self, session: Session) -> Result<()> {
        self.images = self
            .images
            .checked_add(session.legacy_image_count)
            .ok_or(Error::Invalid)?;
        self.writer.session(&session)?;
        Ok(())
    }
    pub fn evidence(&mut self, source: &str, position: u64, at: i64, reason: &str) -> Result<()> {
        self.evidence_at(source, position, (at, 0), reason)
    }
    pub fn evidence_at(
        &mut self,
        source: &str,
        position: u64,
        at: (i64, u32),
        reason: &str,
    ) -> Result<()> {
        if at <= (self.bounds.now_ms, 0) {
            self.totals.summary.repair(self.bounds, at.0);
        }
        self.writer.evidence(
            source,
            &Evidence {
                position,
                occurred_ms: at.0,
                sub_ms_ns: at.1,
                reason: reason.into(),
            },
        )?;
        Ok(())
    }
    pub fn event(&mut self, event: UsageEvent) -> Result<()> {
        if event.id.len() != 64 || !event.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.uncertain += 1;
            self.watermark = Some(
                self.watermark
                    .map_or(event.occurred_ms, |old| old.max(event.occurred_ms)),
            );
        }
        if !self.writer.event(&event)? {
            return Err(Error::Mismatch);
        }
        self.totals.observe(&event, self.bounds);
        Ok(())
    }

    pub fn restore_cutoff_fraction(&mut self, ns: u32) -> Result<()> {
        self.writer.restore_cutoff_fraction(ns)?;
        self.cutoff_ns = ns;
        Ok(())
    }

    pub fn check_apple_history(
        &mut self,
        original: [Usage; 4],
        undated: bool,
        through: Option<i64>,
        pending: bool,
    ) -> Result<()> {
        if self.totals.summary.totals != original {
            return Err(Error::Mismatch);
        }
        self.writer.restore_quality(undated, through)?;
        self.totals
            .summary
            .legacy_quality(self.bounds, undated, through, pending);
        Ok(())
    }

    pub fn finish(mut self, origin_version: i64) -> Result<Comparison> {
        if let Some(end) = self.watermark {
            self.writer.block_ambiguous_replay(end)?;
            self.evidence(
                "legacy-id",
                0,
                end,
                "legacy identity requires reconciliation",
            )?;
        }
        let state = self.writer.commit()?;
        let before = self.totals.finish();
        Ok(Comparison {
            source: self.source,
            origin_version,
            after: before.clone(),
            before,
            revision: state.revision,
            cutoff_ms: state.cutoff_ms,
            cutoff_sub_ms_ns: state.cutoff_ms.map(|_| self.cutoff_ns),
            images: self.images,
            excluded: self.excluded,
            checkpoints: self.checkpoints,
            history_without_source: self.orphaned,
            scanned_files: None,
            unavailable_files: None,
            uncertain_ids: self.uncertain,
        })
    }
}

impl Comparison {
    pub(super) fn inspect(db: &Store, bounds: Bounds) -> Result<Self> {
        db.integrity_check()?;
        let mut totals = Totals::new(bounds);
        db.visit_events(|event| {
            totals.observe(&event, bounds);
            Ok(())
        })?;
        totals.summary = db.summary(bounds)?;
        let before = totals.finish();
        let (_, excluded, checkpoints) = db.import_counts()?;
        let stats = db.statistics()?;
        let version = db.version()?;
        Ok(Self {
            source: db.provider(),
            origin_version: coderim_storage::SCHEMA,
            after: before.clone(),
            before,
            revision: version.revision,
            images: stats.images,
            excluded,
            checkpoints,
            history_without_source: 0,
            scanned_files: stats.scanned.then_some(stats.files),
            unavailable_files: stats.scanned.then_some(stats.unavailable),
            uncertain_ids: 0,
            cutoff_ms: version.cutoff_ms,
            cutoff_sub_ms_ns: version
                .cutoff_ms
                .map(|_| db.cutoff_sub_ms_ns())
                .transpose()?,
        })
    }

    pub(super) fn verify(&mut self, db: &Store, bounds: Bounds) -> Result<()> {
        db.integrity_check()?;
        let mut actual = Totals::new(bounds);
        db.visit_events(|event| {
            actual.observe(&event, bounds);
            Ok(())
        })?;
        actual.summary = db.summary(bounds)?;
        self.after = actual.finish();
        if self.after != self.before
            || self.cutoff_ms != db.version()?.cutoff_ms
            || self.cutoff_sub_ms_ns.is_some()
                && self.cutoff_sub_ms_ns != Some(db.cutoff_sub_ms_ns()?)
            || self.revision != db.history_revision()?
            || db.import_counts()? != (self.images, self.excluded, self.checkpoints)
        {
            return Err(Error::Mismatch);
        }
        Ok(())
    }
}
