//! Complete an interrupted revert before starting workers. The directory
//! move, empty publication and preference reconciliation are retryable.
use coderim_contracts::Profile;
use coderim_migration::{self as migration, Error, Result};
use coderim_runtime::{history, legacy, settings::Settings};
use coderim_storage::DirectoryLock;
use jiff::{Timestamp, tz::TimeZone};
use std::path::Path;

mod candidates;
pub(crate) use candidates::Request;
#[cfg(any(target_os = "macos", windows, test))]
pub(crate) use candidates::Review;

fn blank(snapshot: &Path, profile: Profile) -> Result<()> {
    history::publish(snapshot, profile, vec![], Timestamp::now()).map_err(|_| Error::Invalid)
}

pub fn pending(lock: &DirectoryLock) -> Result<Option<migration::Recovery>> {
    let mut entries = migration::recoveries(lock)?
        .into_iter()
        .filter(|r| r.pending);
    let first = entries.next();
    let active = lock.root().join(migration::ACTIVE);
    if first.is_some() && (entries.next().is_some() || active.try_exists()? || active.is_symlink())
    {
        return Err(Error::Changed);
    }
    Ok(first)
}

fn adjusted(root: &Path, previous: Option<&Path>) -> Result<(Settings, Settings)> {
    let before = Settings::existing(root).map_err(|_| Error::Invalid)?;
    let mut after = before.clone();
    legacy::revert(previous, &mut after).map_err(|_| Error::Invalid)?;
    Ok((before, after))
}

fn publish(root: &Path, snapshot: &Path, profile: Profile, previous: Option<&Path>) -> Result<()> {
    let (before, after) = adjusted(root, previous)?;
    blank(snapshot, profile)?;
    after.save_after(root, &before).map_err(|_| Error::Changed)
}

pub fn resume(lock: &DirectoryLock, snapshot: &Path, profile: Profile) -> Result<()> {
    if migration::exchange::pending(lock)? {
        finish_switch(
            lock,
            snapshot,
            profile,
            Timestamp::now(),
            &TimeZone::system(),
        )?;
    }
    migration::discard_incomplete(lock)?;
    crate::erasure::resume(lock, snapshot, profile)?;
    if let Some(mut entry) = pending(lock)? {
        let previous = entry.previous_settings(lock)?;
        publish(lock.root(), snapshot, profile, previous.as_deref())?;
        entry.complete(lock)?;
    }
    Ok(())
}

pub fn finish(lock: &DirectoryLock, snapshot: &Path, profile: Profile, id: &str) -> Result<()> {
    let mut entry = pending(lock)?
        .filter(|e| e.id == id)
        .ok_or(Error::Changed)?;
    entry.finish_preserving_settings(lock, || publish(lock.root(), snapshot, profile, None))
}

fn validate_active(root: &Path) -> Result<(Settings, Settings)> {
    let previous = root.join(migration::ACTIVE).join(legacy::PREVIOUS);
    let file = match std::fs::symlink_metadata(&previous) {
        Ok(meta) if meta.is_file() => Some(previous.as_path()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => return Err(Error::Invalid),
    };
    adjusted(root, file)
}

pub fn deactivate(lock: &DirectoryLock, snapshot: &Path, profile: Profile) -> Result<()> {
    // Validate histories and prepare the marker first. A failed publication
    // must never move the source out from under a stale public snapshot.
    crate::erasure::resume(lock, snapshot, profile)?;
    let approved = validate_active(lock.root())?;
    migration::rollback_with(lock, true, || {
        if validate_active(lock.root())? != approved {
            return Err(Error::Changed);
        }
        blank(snapshot, profile)
    })?;
    resume(lock, snapshot, profile)
}

/// Do not open workers between the two moves and publication. The old
/// snapshot cannot survive a switch, even if a later disk write fails.
fn finish_switch(
    lock: &DirectoryLock,
    snapshot: &Path,
    profile: Profile,
    now: Timestamp,
    zone: &TimeZone,
) -> Result<Vec<coderim_contracts::Provider>> {
    if profile != Profile::Mac {
        return Err(Error::Invalid);
    }
    blank(snapshot, profile)?;
    #[cfg(unix)]
    std::fs::File::open(snapshot.parent().ok_or(Error::Invalid)?)?.sync_all()?;
    let mut journal = migration::exchange::resume(lock, |_| Ok(()))?;
    let prefs =
        legacy::finish_switch(lock.root(), &journal.handoff()?).map_err(|_| Error::Changed)?;
    journal.settings_applied(lock)?;
    let bounds =
        coderim_domain::periods::Bounds::at(now.as_millisecond(), zone.clone(), prefs.week)
            .map_err(|_| Error::Invalid)?;
    let rows =
        crate::offline::selected_rows(lock.root(), &prefs, profile, bounds, zone, Vec::new())
            .map_err(|_| Error::Mismatch)?;
    journal.totals_verified(lock)?;
    history::publish(snapshot, profile, rows.clone(), now).map_err(|_| Error::Invalid)?;
    #[cfg(unix)]
    std::fs::File::open(snapshot.parent().ok_or(Error::Invalid)?)?.sync_all()?;
    journal.complete(lock)?;
    Ok(rows)
}
