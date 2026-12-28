//! Non-interactive entry points exercise the exact same engine as the UI.
//! None of these commands discovers or signs in to a remote account.
use coderim_contracts::{Profile, Provider, default_snapshot_path};
use coderim_domain::periods::{Bounds, WeekStart};
use coderim_ingest::Source;
use coderim_migration as migration;
use coderim_runtime::{
    history::{self, History},
    legacy,
    settings::Settings,
};
use coderim_storage::Store;
use jiff::{Timestamp, tz::TimeZone};
use serde_json::json;
use std::sync::Arc;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

pub const HELP: &str = "CodeRim Preview
  coderim-desktop                         Start the desktop app
  coderim-desktop --self-test             Verify native shell and exit
  coderim-desktop --self-test-flow NEW_DIR Run an isolated UI, collector and snapshot test
  coderim-desktop --self-test-catalog NEW_DIR FIXTURES Verify all providers in isolation
  coderim-desktop --preview               Show the test panel with synthetic data
  coderim-desktop --scan DIR              Import DIR/codex and DIR/claude JSONL trees
  coderim-desktop --preview-migration DIR Compare 2.1.41 histories, then discard copies
  coderim-desktop --migrate DIR --confirm DIGEST
                                          Activate verified copies and retain existing Mac history
  coderim-desktop --kept-histories        List retained Mac histories without expiration
  coderim-desktop --preview-restore ID    Compare with a retained history
  coderim-desktop --restore ID --confirm DIGEST
                                          Keep current history and return to a reviewed copy
  coderim-desktop --discard-kept --confirm ID
                                          Permanently discard one retained copy
  coderim-desktop --recover               Report preview history read-only
  coderim-desktop --rollback              Deactivate an unchanged migration
  coderim-desktop --recovery-copies       List inactive copies and expiry times
  coderim-desktop --finish-rollback --confirm ID
                                          Finish interrupted rollback, keep display settings
Options for non-interactive commands:
  --as-of RFC3339 --zone IANA --sunday|--monday --profile macos|windows
Set CODERIM_PREVIEW_DATA_DIR to an absolute, isolated preview data directory.";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn run(args: Vec<OsString>) -> Result<()> {
    let mut args = args.into_iter();
    let command = args.next().ok_or(HELP)?;
    let cmd = command.to_str().ok_or(HELP)?;
    let input = match cmd {
        "--scan" | "--preview-migration" | "--migrate" | "--preview-restore" | "--restore" => {
            Some(PathBuf::from(args.next().ok_or(HELP)?))
        }
        "--recover" | "--rollback" | "--recovery-copies" | "--finish-rollback"
        | "--kept-histories" | "--discard-kept" => None,
        "--help" | "-h" => {
            println!("{HELP}");
            return Ok(());
        }
        "--version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => return Err(HELP.into()),
    };
    let mut now = Timestamp::now();
    let mut zone = TimeZone::system();
    let mut week = None;
    let mut profile = Profile::native();
    let mut confirm = None;
    while let Some(arg) = args.next() {
        if arg == "--sunday" || arg == "--monday" {
            if week.is_some() {
                return Err(HELP.into());
            }
            week = Some(if arg == "--sunday" {
                WeekStart::Sunday
            } else {
                WeekStart::Monday
            });
            continue;
        }
        let value = args.next().ok_or(HELP)?.into_string().map_err(|_| HELP)?;
        match arg.to_str().ok_or(HELP)? {
            "--profile" => {
                profile = match value.as_str() {
                    "macos" => Profile::Mac,
                    "windows" => Profile::Windows,
                    _ => return Err(HELP.into()),
                }
            }
            "--as-of" => now = value.parse()?,
            "--zone" => zone = TimeZone::get(&value)?,
            "--confirm"
                if matches!(
                    cmd,
                    "--migrate" | "--finish-rollback" | "--restore" | "--discard-kept"
                ) && confirm.is_none() =>
            {
                confirm = Some(value)
            }
            _ => return Err(HELP.into()),
        }
    }
    let root = history::data_root(profile)?;
    let snapshot = default_snapshot_path(profile)?;
    let input = input.as_deref();
    match cmd {
        "--scan" => {
            let lock = history::exclusive(&root)?;
            crate::recovery::resume(&lock, &snapshot, profile)?;
            let settings = match Settings::existing(&root) {
                Ok(mut prefs) => {
                    legacy::finish(&root, &root.join(migration::ACTIVE), &mut prefs)?;
                    Some(prefs)
                }
                Err(coderim_contracts::Error::Missing) => None,
                Err(other) => return Err(other.into()),
            };
            let first = week
                .or_else(|| settings.as_ref().map(|p| p.week))
                .unwrap_or_default();
            let bounds = Bounds::at(now.as_millisecond(), zone.clone(), first)?;
            let base = input.ok_or(HELP)?;
            let mut stats = Vec::new();
            let mut rows = Vec::new();
            for source in [Source::Codex, Source::Claude] {
                let subdir = base.join(source.as_str());
                if !subdir.try_exists()? {
                    continue;
                }
                let mut history = History::open(&root, source, profile)?;
                if profile == Profile::Mac {
                    history.store.select_conversation_profile(&subdir);
                }
                let scan = history.refresh(&[subdir], bounds.now_ms)?;
                rows.push(history.project(bounds, &zone)?);
                let status = history.store.statistics()?;
                stats.push(json!({"id":source.as_str(),"parsedBytes":scan.parsed_bytes,"verifiedBytes":scan.verified_bytes,
                    "changed":scan.changed,"incomplete":scan.incomplete,"events":status.events,
                    "files":status.files,"unavailable":status.unavailable}));
            }
            if rows.is_empty() {
                return Err("Expected a codex or claude subdirectory".into());
            }
            if let Some(prefs) = &settings {
                rows = selected_rows(&root, prefs, profile, bounds, &zone, rows)?;
            }
            history::publish(&snapshot, profile, rows, now)?;
            println!("{}", serde_json::to_string_pretty(&stats)?);
        }
        "--preview-migration" | "--migrate" | "--preview-restore" | "--restore" => {
            let lock = Arc::new(history::exclusive(&root)?);
            crate::recovery::resume(&lock, &snapshot, profile)?;
            let (mut before, _) = Settings::load_for(&root, profile)?;
            legacy::finish(&root, &root.join(migration::ACTIVE), &mut before)?;
            if before.privacy {
                return Err("Turn off screen sharing mode before reviewing history.".into());
            }
            let request = crate::recovery::Request {
                lock: lock.clone(),
                profile,
                before,
                now,
                zone: zone.clone(),
                week,
            };
            let review = if matches!(cmd, "--preview-restore" | "--restore") {
                let id = input.and_then(Path::to_str).ok_or(HELP)?;
                let item = migration::exchange::kept(&lock)?
                    .into_iter()
                    .find(|k| k.id == id)
                    .ok_or("No matching retained history.")?;
                request.restore(&item, |_| Ok(()))?
            } else {
                let dir = input.ok_or(HELP)?;
                let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                    .map(PathBuf::from)
                    .unwrap_or_default();
                request.prepare(&std::path::absolute(dir)?, &home, |_| Ok(()))?
            };
            let tag = review.confirmation()?;
            let exchange = review.exchange();
            let first = exchange.is_none();
            let report = json!({"confirmation":tag,"report":review.report(),
                              "active":exchange.map(|r| &r.active),
                              "retainBytes":exchange.map(|r| r.retained_bytes()),
                              "blockedByDeletions":exchange.is_some_and(|r| r.blocked),
                              "settings":{"detected":review.choices.as_ref().is_some_and(|c| c.has_settings),
                              "paused":&review.next.ordered, "week":review.next.week,
                              "unsupported":review.choices.as_ref().map_or(&[][..], |c| c.unsupported.as_slice())}});
            if matches!(cmd, "--preview-migration" | "--preview-restore") {
                review.cancel()?;
            } else {
                if confirm.as_deref() != Some(tag.as_str()) {
                    return Err(
                        "Preview the same history first and supply its confirmation digest.".into(),
                    );
                }
                review.commit(&lock, &snapshot, profile, now, &zone)?;
                if first {
                    let mut settings = Settings::existing(&root)?;
                    legacy::finish(&root, &root.join(migration::ACTIVE), &mut settings)?;
                    let bounds = Bounds::at(now.as_millisecond(), zone.clone(), settings.week)?;
                    let rows = selected_rows(&root, &settings, profile, bounds, &zone, Vec::new())?;
                    history::publish(&snapshot, profile, rows, now)?;
                }
            }
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        "--kept-histories" | "--discard-kept" => {
            let lock = history::exclusive(&root)?;
            crate::recovery::resume(&lock, &snapshot, profile)?;
            if Settings::existing(&root)?.privacy {
                return Err("Turn off screen sharing mode before reviewing history.".into());
            }
            let mut kept = migration::exchange::kept(&lock)?;
            if cmd == "--discard-kept" {
                let id = confirm.as_deref().ok_or(HELP)?;
                let index = kept
                    .iter()
                    .position(|k| k.id == id)
                    .ok_or("No matching retained history.")?;
                kept.remove(index).discard(&lock)?;
            }
            let copies = kept
                .iter()
                .map(|k| {
                    json!({
                        "id":k.id, "createdAt":k.created_at, "bytes":k.bytes(),
                        "imported":k.imported(), "restoreBlocked":k.blocked, "expiresAt":null, "providers":k.selection.ordered,
                    })
                })
                .collect::<Vec<_>>();
            println!("{}", serde_json::to_string_pretty(&copies)?);
        }
        "--recover" => {
            // This command must keep working if the preferences are damaged.
            // It never creates, repairs or applies preferences during review.
            let first = week.unwrap_or_else(|| match Settings::existing(&root) {
                Ok(p) => p.week,
                Err(coderim_contracts::Error::Missing) => WeekStart::Monday,
                Err(_) => {
                    eprintln!(
                        "Could not read week settings. Using Monday. Pass --sunday to override."
                    );
                    WeekStart::Monday
                }
            });
            let bounds = Bounds::at(now.as_millisecond(), zone.clone(), first)?;
            let rows = if root.is_dir() && !root.join(migration::ACTIVE).try_exists()? {
                let lock = history::exclusive(&root)?;
                let copy = if migration::exchange::pending(&lock)? {
                    migration::exchange::pending_copy(&lock)?
                } else {
                    let pending =
                        crate::recovery::pending(&lock)?.ok_or("No preview history to recover")?;
                    pending.pending_copy(&lock)?
                };
                recover(copy.path(), bounds, &zone)?
            } else {
                recover(&root, bounds, &zone)?
            };
            println!(
                "{}",
                String::from_utf8(
                    coderim_contracts::Snapshot {
                        generated_at: now,
                        providers: rows
                    }
                    .encode(profile, true)?
                )?
            );
        }
        "--recovery-copies" => {
            let lock = history::exclusive(&root)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&migration::recoveries(&lock)?)?
            );
        }
        "--finish-rollback" => {
            let id = confirm.as_deref().ok_or(HELP)?;
            let lock = history::exclusive(&root)?;
            crate::recovery::finish(&lock, &snapshot, profile, id)?;
            println!("Rollback finished. Monitoring disabled. Current display settings retained.");
        }
        "--rollback" => {
            let lock = history::exclusive(&root)?;
            if crate::recovery::pending(&lock)?.is_some() {
                crate::recovery::resume(&lock, &snapshot, profile)?;
            } else {
                crate::recovery::deactivate(&lock, &snapshot, profile)?;
            }
            println!("Migration deactivated. The original installation was not changed.");
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// Match desktop publication order, even for an explicitly empty selection.
/// Disconnected local history stays available only to the recovery report.
pub(crate) fn selected_rows(
    root: &Path,
    prefs: &Settings,
    profile: Profile,
    bounds: Bounds,
    zone: &TimeZone,
    mut scanned: Vec<Provider>,
) -> Result<Vec<Provider>> {
    let mut selected = Vec::with_capacity(prefs.ordered.len());
    for id in &prefs.ordered {
        let row = if let Some(idx) = scanned.iter().position(|p| &p.id == id) {
            scanned.swap_remove(idx)
        } else if let Some(source) = [Source::Codex, Source::Claude]
            .into_iter()
            .find(|s| s.as_str() == id)
        {
            let path = root
                .join(migration::ACTIVE)
                .join(migration::filename(source));
            if path.try_exists()? {
                History::read_projection(&path, source, profile, bounds, zone)?
            } else {
                Provider::new(id, true).ok_or("Unknown provider")?
            }
        } else {
            Provider::new(id, true).ok_or("Unknown provider")?
        };
        selected.push(row);
    }
    if !prefs.matches_saved(root)? {
        return Err(
            "Settings changed. Open CodeRim Preview to refresh the selected providers.".into(),
        );
    }
    Ok(selected)
}

pub(super) fn recover(root: &Path, bounds: Bounds, zone: &TimeZone) -> Result<Vec<Provider>> {
    let mut rows = Vec::new();
    for source in [Source::Codex, Source::Claude] {
        let path = root
            .join(migration::ACTIVE)
            .join(migration::filename(source));
        if !path.try_exists()? {
            continue;
        }
        if crate::erasure::pending(root, source)? {
            return Err("Local history deletion pending. Reopen CodeRim Preview to finish.".into());
        }
        let store = Store::read_only(&path, source)?;
        let before = store.version()?;
        store.integrity_check()?;
        let mut summary = store.summary(bounds)?;
        if before.cutoff_ms.is_some() {
            summary.has_evidence = true
        }
        let mut row = Provider::new(source.as_str(), true).ok_or("Unknown provider")?;
        let mut usage = history::local_usage(&summary, zone)?;
        usage.updated_at = store
            .last_source_check(summary.updated_ms)?
            .map(Timestamp::from_millisecond)
            .transpose()?;
        row.local_usage = Some(usage);
        if crate::erasure::pending(root, source)? || before.epoch != store.version()?.epoch {
            return Err("Local history changed. Reopen CodeRim Preview and try again.".into());
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("No preview history to recover".into());
    }
    Ok(rows)
}
