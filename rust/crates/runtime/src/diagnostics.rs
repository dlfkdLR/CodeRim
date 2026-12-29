//! Optional bounded diagnostics. Arbitrary text, request/response objects,
//! settings, session names and paths are deliberately absent from the API.
use coderim_contracts::{Error, provider, read_bounded, write_atomic};
use coderim_providers::Failure;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
};

const NAME: &str = "events-v1.json";
const LIMIT: usize = 128;
const MAX_BYTES: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Enabled,
    Started,
    HistoryReady,
    HistoryUnavailable,
    QuotaReady,
    QuotaUnavailable,
    SignInRequired,
    AccessDenied,
    Unsupported,
    RateLimited,
    ConsentRequired,
    Waiting,
    Invalid,
    Cancelled,
    SnapshotUnavailable,
    SettingsChanged,
}

impl Event {
    pub fn quota(result: Option<Failure>) -> Self {
        match result {
            None => Self::QuotaReady,
            Some(Failure::Unavailable) => Self::QuotaUnavailable,
            Some(Failure::NeedsAuth) => Self::SignInRequired,
            Some(Failure::AccessDenied) => Self::AccessDenied,
            Some(Failure::Unsupported) => Self::Unsupported,
            Some(Failure::RateLimited) => Self::RateLimited,
            Some(Failure::PaidConsent) => Self::ConsentRequired,
            Some(Failure::Waiting) => Self::Waiting,
            Some(Failure::Invalid) => Self::Invalid,
            Some(Failure::Cancelled) => Self::Cancelled,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    utc: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    service: Option<String>,
    event: Event,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Journal {
    events: VecDeque<Record>,
}

pub fn directory(root: &Path) -> Result<PathBuf, Error> {
    let folder = root.join("Diagnostics");
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let mut builder = builder;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(err) = builder.create(&folder)
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(Error::Write);
    }
    let metadata = fs::symlink_metadata(&folder).map_err(|_| Error::Unavailable)?;
    if !metadata.is_dir() || metadata.is_symlink() {
        return Err(Error::Invalid);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return Err(Error::Invalid);
        }
    }
    Ok(folder)
}

fn read(path: &Path) -> Result<Journal, Error> {
    match read_bounded(path, MAX_BYTES) {
        Ok(bytes) => {
            let data: Journal = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
            if data.events.len() > LIMIT
                || data
                    .events
                    .iter()
                    .any(|r| r.service.as_ref().is_some_and(|id| provider(id).is_none()))
            {
                return Err(Error::Invalid);
            }
            Ok(data)
        }
        Err(Error::Missing) => Ok(Journal::default()),
        Err(e) => Err(e),
    }
}

/// Only known public provider IDs are serializable. The owner calls this
/// synchronously at accepted transitions to preserve order across opt-out.
pub fn record(
    root: &Path,
    event: Event,
    service: Option<&str>,
    now: Timestamp,
) -> Result<(), Error> {
    let service = service
        .map(|id| provider(id).map(|p| p.id.clone()).ok_or(Error::Invalid))
        .transpose()?;
    let file = directory(root)?.join(NAME);
    let mut data = read(&file)?;
    if data.events.len() == LIMIT {
        data.events.pop_front();
    }
    data.events.push_back(Record {
        utc: now,
        service,
        event,
    });
    write_atomic(
        &file,
        &serde_json::to_vec_pretty(&data).map_err(|_| Error::Invalid)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limit_known_ids_and_never_overwrite_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let now = Timestamp::now();
        assert!(record(root, Event::Started, Some("fixture-private-name"), now).is_err());
        assert!(!root.join("Diagnostics").exists());
        for i in 0..=LIMIT {
            record(
                root,
                if i == 0 {
                    Event::Enabled
                } else {
                    Event::quota(Some(Failure::RateLimited))
                },
                Some("codex"),
                now,
            )
            .unwrap();
        }
        let file = directory(root).unwrap().join(NAME);
        let journal = read(&file).unwrap();
        assert_eq!(journal.events.len(), LIMIT);
        assert!(
            journal
                .events
                .iter()
                .all(|r| r.event == Event::RateLimited && r.service.as_deref() == Some("codex"))
        );
        let foreign = br#"{"events":[],"private":"untouched"}"#;
        fs::write(&file, foreign).unwrap();
        assert!(record(root, Event::Started, None, now).is_err());
        assert_eq!(fs::read(file).unwrap(), foreign);
    }
    #[cfg(unix)]
    #[test]
    fn diagnostic_directory_cannot_redirect_writes() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join("Diagnostics")).unwrap();
        assert!(record(dir.path(), Event::Enabled, None, Timestamp::now()).is_err());
        assert!(!other.path().join(NAME).exists());
    }
}
