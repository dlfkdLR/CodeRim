//! Explicit local log roots only. The CLI can continue to read snapshots
//! after shutdown and has no access to these connections.
use coderim_contracts::{
    self as contract, LocalUsage, Period, Profile, Provider, Snapshot, State, Tokens, read_bounded,
    write_once,
};
use coderim_domain::{
    Usage,
    periods::{Bounds, Quality, Summary},
};
use coderim_ingest::{Platform, Source};
use coderim_storage::{Collector, Dimension, PartialCause, Query, Scan, Store, discover_while};
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage: {0}")]
    Storage(#[from] coderim_storage::Error),
    #[error("snapshot: {0}")]
    Snapshot(#[from] contract::Error),
    #[error("filesystem: {0}")]
    Io(#[from] io::Error),
    #[error("invalid local data directory or project identity key")]
    Invalid,
    #[error("another CodeRim process is using this data directory")]
    Busy,
    #[error("invalid calendar date")]
    Calendar(#[from] jiff::Error),
}

pub fn private_directory(dir: &Path) -> Result<(), Error> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn data_root(profile: Profile) -> Result<PathBuf, Error> {
    let snapshot = contract::default_snapshot_path(profile)?;
    let path = snapshot.parent().ok_or(Error::Invalid)?;
    let is_default = std::env::var_os("CODERIM_PREVIEW_DATA_DIR").is_none_or(|s| s.is_empty());
    let path = if profile == Profile::Mac && is_default {
        path.parent().ok_or(Error::Invalid)?
    } else {
        path
    };
    if !path.is_absolute() {
        return Err(Error::Invalid);
    }
    Ok(path.to_owned())
}

/// The desktop holds this across all stores. No new app can activate a
/// migration or roll back data while a writer is running.
pub fn exclusive(root: &Path) -> Result<coderim_storage::DirectoryLock, Error> {
    private_directory(root)?;
    coderim_storage::DirectoryLock::acquire(root).map_err(|e| match e.kind() {
        io::ErrorKind::WouldBlock => Error::Busy,
        io::ErrorKind::InvalidInput => Error::Invalid,
        _ => e.into(),
    })
}

pub fn identity_key(records: &Path, source: Source) -> Result<[u8; 32], Error> {
    let path = records.join(format!("{}.project-key", source.as_str()));
    if !path.try_exists()? {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| Error::Invalid)?;
        write_once(&path, &bytes)?;
    }
    read_bounded(&path, 32)?
        .try_into()
        .map_err(|_| Error::Invalid)
}

/// In-memory coverage of the totals in one Mac history projection.
/// A true value means that only part of the period could be counted.
/// Week runs from six local days ago through today. It is absent if
/// the available evidence cannot be attributed to individual dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalCoverage {
    pub periods: [bool; 4],
    pub week: Option<[bool; 7]>,
}

pub struct History {
    pub store: Store,
    key: Option<[u8; 32]>,
    platform: Platform,
}

impl History {
    pub fn open(root: &Path, source: Source, profile: Profile) -> Result<Self, Error> {
        let records = root.join("records");
        private_directory(&records)?;
        let store = Store::open(&records.join(format!("{}.sqlite", source.as_str())), source)?;
        let platform = match profile {
            Profile::Mac => Platform::Mac,
            Profile::Windows => Platform::Windows,
        };
        let key = match store.check_platform(platform) {
            Ok(()) => Some(identity_key(&records, source)?),
            Err(coderim_storage::Error::PlatformMismatch) => None,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            store,
            key,
            platform,
        })
    }

    pub fn refresh(&mut self, folders: &[PathBuf], now_ms: i64) -> Result<Scan, Error> {
        self.refresh_while(folders, now_ms, || true)
    }

    pub fn refresh_while(
        &mut self,
        folders: &[PathBuf],
        now_ms: i64,
        keep_running: impl Fn() -> bool,
    ) -> Result<Scan, Error> {
        self.collect_while(folders, now_ms, false, keep_running)
    }

    pub fn rebuild_while(
        &mut self,
        folders: &[PathBuf],
        now_ms: i64,
        keep_running: impl Fn() -> bool,
    ) -> Result<Scan, Error> {
        self.collect_while(folders, now_ms, true, keep_running)
    }

    fn collect_while(
        &mut self,
        folders: &[PathBuf],
        now_ms: i64,
        rebuild: bool,
        keep_running: impl Fn() -> bool,
    ) -> Result<Scan, Error> {
        let (scan, check) = self.stage_scan(folders, now_ms, rebuild, &keep_running)?;
        if let Some(version) = check {
            self.store
                .record_source_check(version, now_ms, keep_running)?;
        }
        Ok(scan)
    }

    /// A background desktop scan must wait for the UI owner to accept its
    /// ticket. Synchronous and offline callers can confirm immediately.
    pub fn stage_scan(
        &mut self,
        folders: &[PathBuf],
        now_ms: i64,
        rebuild: bool,
        keep_running: impl Fn() -> bool,
    ) -> Result<(Scan, Option<coderim_storage::Version>), Error> {
        use coderim_storage::Error as StorageError;
        // Validate before discovery, including empty or unchanged sources.
        self.store.check_platform(self.platform)?;
        let epoch = self.store.version()?.epoch;
        let key = self.key.as_ref().ok_or(StorageError::PlatformMismatch)?;
        let mut collector = Collector::new(key);
        collector.platform = self.platform;
        let check = |_| {
            if keep_running() {
                Ok(())
            } else {
                Err(StorageError::Cancelled)
            }
        };
        check(coderim_storage::Progress::Verifying)?;
        if self.platform == Platform::Mac {
            self.store.initialize_source_checks(now_ms)?;
        }
        let mut files = Vec::new();
        let mut unavailable = 0;
        for folder in folders {
            check(coderim_storage::Progress::Verifying)?;
            match discover_while(folder, self.platform, rebuild, &keep_running) {
                Ok((paths, missing)) => {
                    files.extend(paths);
                    unavailable += missing;
                }
                Err(StorageError::Io(_)) if !rebuild => unavailable += 1,
                Err(e) => return Err(e.into()),
            }
        }
        let count = files.len() as u64;
        let mut result = if rebuild {
            collector.rebuild_with(&mut self.store, &files, now_ms, check)?
        } else {
            Scan::default()
        };
        for file in files.into_iter().filter(|_| !rebuild) {
            check(coderim_storage::Progress::Verifying)?;
            let scan = match collector.collect_with(&mut self.store, &file, now_ms, check) {
                Ok(scan) => scan,
                // One unreadable or actively rotating file must not prevent
                // importing unrelated logs. Never suppress storage failures,
                // platform changes, cancellation, or a writer conflict.
                Err(
                    StorageError::Io(_) | StorageError::UnsafePath | StorageError::SourceChanged,
                ) => {
                    unavailable += 1;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            result.lines += scan.lines;
            result.batches += scan.batches;
            result.parsed_bytes += scan.parsed_bytes;
            result.verified_bytes += scan.verified_bytes;
            result.changed += scan.changed;
            result.incomplete |= scan.incomplete;
            result.replaced |= scan.replaced;
        }
        check(coderim_storage::Progress::Verifying)?;
        if count == 0 && unavailable == 0 && self.platform == Platform::Mac {
            // An empty optional folder cannot establish that previously
            // inaccessible files were read successfully.
            unavailable = self.store.statistics()?.unavailable;
        }
        self.store.record_sources(epoch, count, unavailable)?;
        result.incomplete |= unavailable > 0;
        let success = self.platform == Platform::Mac && count != 0 && unavailable == 0;
        let confirmation = success.then(|| self.store.version()).transpose()?;
        Ok((result, confirmation))
    }

    /// Use the regular desktop projection on an existing database without
    /// opening a writer, creating a database or generating a project key.
    pub fn read_projection(
        path: &Path,
        source: Source,
        profile: Profile,
        bounds: Bounds,
        zone: &TimeZone,
    ) -> Result<Provider, Error> {
        let store = Store::read_only(path, source)?;
        store.integrity_check()?;
        let platform = match profile {
            Profile::Mac => Platform::Mac,
            Profile::Windows => Platform::Windows,
        };
        Self {
            store,
            key: None,
            platform,
        }
        .project(bounds, zone)
    }

    pub fn project(&self, bounds: Bounds, zone: &TimeZone) -> Result<Provider, Error> {
        self.store
            .read_consistently(|_| self.project_at(bounds, zone, false))
            .map(|(provider, _)| provider)
    }

    /// Read dates and period coverage alongside the counts in a single
    /// transaction. The public snapshot format stays unchanged.
    pub fn project_with_coverage(
        &self,
        bounds: Bounds,
        zone: &TimeZone,
    ) -> Result<(Provider, Option<LocalCoverage>), Error> {
        self.store
            .read_consistently(|_| self.project_at(bounds, zone, true))
    }

    fn project_at(
        &self,
        bounds: Bounds,
        zone: &TimeZone,
        with_coverage: bool,
    ) -> Result<(Provider, Option<LocalCoverage>), Error> {
        let mut provider =
            Provider::new(self.store.provider().as_str(), true).ok_or(Error::Invalid)?;
        let mut coverage = None;
        let mut summary = self.store.summary(bounds)?;
        if self.store.version()?.cutoff_ms.is_some() {
            summary.has_evidence = true
        }
        let mut usage = local_usage(&summary, zone)?;
        if self.platform == Platform::Mac {
            usage.updated_at = self
                .store
                .last_source_check(summary.updated_ms)?
                .map(Timestamp::from_millisecond)
                .transpose()?;
            let now = Timestamp::from_millisecond(bounds.now_ms)?;
            let today = now.to_zoned(zone.clone()).date();
            let first = today.checked_sub(29.days())?;
            let mut query = Query::all(bounds.now_ms);
            query.from_ms = first.to_zoned(zone.clone())?.timestamp().as_millisecond();
            query.dimension = Dimension::Day;
            query.zone = zone.clone();
            let analysis = self.store.analyze(&query)?;
            let priced = self.store.provider() == Source::Codex;
            let mut days = Vec::with_capacity(30);
            for i in 0_i64..30 {
                let day = first.checked_add(i.days())?;
                let Ok(date) = day.to_zoned(zone.clone()) else {
                    continue;
                };
                if date.date() != day {
                    continue;
                }
                let date = date.timestamp();
                let key = day.to_string();
                let group = analysis.groups.iter().find(|g| g.key == key);
                days.push(contract::HistoryDay {
                    date,
                    tokens: group.map_or(0, |g| g.usage.total()),
                    estimated_cost_usd: if priced {
                        group.map_or(Some(0.), |g| {
                            g.cost.subtotal.map(|c| c.nanos() as f64 / 1e9)
                        })
                    } else {
                        None
                    },
                    cost_is_partial: priced && group.is_some_and(|g| g.cost.excluded_tokens != 0),
                });
            }
            if with_coverage {
                let mut periods = summary.overflowed;
                if summary.has_evidence {
                    let missing = self.store.calendar_incomplete(bounds)?;
                    for (period, gap) in periods.iter_mut().zip(missing) {
                        *period |= gap;
                    }
                }
                let week = if summary.updated_ms.is_some() && !analysis.groups.is_empty() {
                    self.week_coverage(bounds, &days, analysis.partial_cause)?
                } else {
                    None
                };
                coverage = Some(LocalCoverage { periods, week });
            }
            provider.history = Some(contract::History {
                state: if summary.quality == Quality::Unavailable {
                    State::Unavailable
                } else if analysis.partial {
                    State::Partial
                } else {
                    State::Ready
                },
                updated_at: now,
                time_zone_identifier: zone.iana_name().unwrap_or("UTC").into(),
                days,
                total_tokens: analysis.usage.total(),
                estimated_cost_usd: if priced {
                    analysis.cost.subtotal.map(|c| c.nanos() as f64 / 1e9)
                } else {
                    None
                },
                cost_is_partial: priced && analysis.cost.excluded_tokens != 0,
            });
        }
        provider.local_usage = Some(usage);
        Ok((provider, coverage))
    }

    fn week_coverage(
        &self,
        bounds: Bounds,
        days: &[contract::HistoryDay],
        cause: Option<PartialCause>,
    ) -> Result<Option<[bool; 7]>, Error> {
        let Some(week) = days.last_chunk::<7>() else {
            return Ok(None);
        };
        // A skipped civil date must not shift a neighboring bar into its slot.
        if days.len() != 30 || week[6].date.as_millisecond() != bounds.today {
            return Ok(None);
        }
        match cause {
            None => return Ok(Some([false; 7])),
            Some(PartialCause::Legacy | PartialCause::Overflow | PartialCause::Unreadable) => {
                return Ok(None);
            }
            Some(
                PartialCause::HistoryCleared
                | PartialCause::OversizedRecord
                | PartialCause::UnresolvedBaseline
                | PartialCause::IncompleteRecords,
            ) => {}
        }
        // Use the exact projected midnights, including 23- and 25-hour days.
        // The final half-open interval ends just after the sampling instant.
        let intervals: [_; 7] = std::array::from_fn(|i| {
            let start = week[i].date.as_millisecond();
            let end = week
                .get(i + 1)
                .map_or(bounds.now_ms + 1, |day| day.date.as_millisecond());
            (start, end)
        });
        Ok(self
            .store
            .incomplete_intervals(&intervals, bounds.now_ms)?
            .try_into()
            .ok())
    }
}

pub fn local_usage(summary: &Summary, zone: &TimeZone) -> Result<LocalUsage, Error> {
    let state = match summary.quality {
        Quality::Exact => State::Ready,
        Quality::Partial => State::Partial,
        Quality::Unavailable => State::Unavailable,
    };
    let totals = Period::ALL
        .into_iter()
        .zip(summary.totals.map(tokens))
        .collect();
    Ok(LocalUsage {
        state,
        updated_at: summary
            .updated_ms
            .map(Timestamp::from_millisecond)
            .transpose()?,
        periods_as_of: Timestamp::from_millisecond(summary.periods_as_of_ms)?,
        time_zone_identifier: zone.iana_name().unwrap_or("UTC").to_owned(),
        totals,
        history_complete: Some(!summary.has_evidence),
        stale: false,
    })
}

fn tokens(u: Usage) -> Tokens {
    Tokens {
        input_tokens: u.input,
        cached_input_tokens: u.cached,
        cache_write_input_tokens: u.cache_write,
        output_tokens: u.output,
    }
}

pub fn publish(
    path: &Path,
    profile: Profile,
    mut rows: Vec<Provider>,
    now: Timestamp,
) -> Result<(), Error> {
    if profile == Profile::Mac {
        // Keep the user's enabled order. Only the public v1 companion file
        // gets disabled entries so direct CLI queries match the Swift writer.
        // Always reconstruct them to ensure no former readings survive.
        rows.retain(|row| row.enabled);
        for descriptor in contract::catalog() {
            if !rows.iter().any(|row| row.id == descriptor.id) {
                let mut row = Provider::new(&descriptor.id, false).ok_or(Error::Invalid)?;
                row.limits.state = State::Disabled;
                row.limits.message = Some("Add this provider in CodeRim Settings.".into());
                rows.push(row);
            }
        }
    }
    contract::write_snapshot(
        path,
        &Snapshot {
            generated_at: now,
            providers: rows,
        },
        profile,
    )?;
    Ok(())
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use coderim_domain::periods::WeekStart;

    #[test]
    fn different_profile_may_review_but_cannot_collect_or_replace_the_key() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("preview");
        let inputs = tmp.path().join("synthetic");
        fs::create_dir(&inputs).unwrap();
        fs::write(inputs.join("message.jsonl"),r#"{"type":"assistant","timestamp":"2026-01-15T03:00:01Z","sessionId":"p","message":{"id":"a","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":10,"output_tokens":5}}}
"#).unwrap();
        let now = 1_768_478_400_000;
        let mut mac = History::open(&root, Source::Claude, Profile::Mac).unwrap();
        mac.refresh(&[inputs], now).unwrap();
        drop(mac);
        let key = root.join("records/claude.project-key");
        fs::remove_file(&key).unwrap();
        let mut win = History::open(&root, Source::Claude, Profile::Windows).unwrap();
        let bounds = Bounds::at(now, TimeZone::UTC, WeekStart::Monday).unwrap();
        assert!(
            win.project(bounds, &TimeZone::UTC)
                .unwrap()
                .local_usage
                .is_some()
        );
        assert!(matches!(
            win.refresh(&[], now),
            Err(Error::Storage(coderim_storage::Error::PlatformMismatch))
        ));
        assert!(!key.exists());
        assert_eq!(win.store.event_count().unwrap(), 1);
    }
}
