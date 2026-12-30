//! Bounded, restartable file ingestion. Unchanged inputs take a metadata-only
//! path. On any change, authenticate *all* committed bytes before appending;
//! sampling the first and last blocks misses same-inode rewrites in the middle.
use super::{Cursor, Error, Result, Store};
use coderim_ingest::{Context, Platform, read_batch_precise};
use hmac::{Hmac, Mac};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

type Fingerprint = Hmac<Sha256>;
// A nonterminal batch can have a matching stamp and an offset below the
// observed size after a crash. Only this marker proves we actually saw EOF.
pub(super) const INCOMPLETE_EOF: &str = "incomplete:";
pub(super) const IN_PROGRESS: &str = "in-progress:";
const COMPLETE: &str = "complete:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Verifying,
    BeforeCommit,
    Staged,
    AfterCommit,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    pub changed: u64,
    pub parsed_bytes: u64,
    pub verified_bytes: u64,
    pub lines: usize,
    pub batches: usize,
    pub incomplete: bool,
    pub replaced: bool,
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// Do not descend into linked or reparse-point directories. Errors are
/// propagated, never silently translated to an empty history.
pub fn discover(root: &Path) -> Result<Vec<PathBuf>> {
    discover_while(root, Platform::native(), true, || true).map(|(files, _)| files)
}

/// Continue past individual inaccessible entries during a regular refresh.
/// The caller must report the returned error count. Explicit reconciliation
/// instead uses `discover`, where even a single failure aborts the operation.
pub fn discover_available(root: &Path) -> Result<(Vec<PathBuf>, u64)> {
    discover_while(root, Platform::native(), false, || true)
}

// Apply exclusion to descendants only. The user-selected profile itself
// commonly lives at a hidden location such as ~/.codex.
fn excluded_child(path: &Path, meta: &Metadata) -> io::Result<bool> {
    if path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
    {
        return Ok(true);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        if meta.st_flags() & libc::UF_HIDDEN != 0 {
            return Ok(true);
        }
        if meta.is_dir() {
            // Consult Foundation for registered document packages and Finder
            // flags, including package types added by installed applications.
            use objc2_foundation::{NSArray, NSNumber, NSURL, ns_string};
            return objc2::rc::autoreleasepool(|_| {
                let url = NSURL::from_directory_path(path).ok_or(io::ErrorKind::InvalidInput)?;
                let keys = [
                    ns_string!("NSURLIsHiddenKey"),
                    ns_string!("NSURLIsPackageKey"),
                ];
                let values = url
                    .resourceValuesForKeys_error(&NSArray::from_slice(&keys))
                    .map_err(|_| io::Error::other("directory attributes unavailable"))?;
                Ok(keys.iter().any(|key| {
                    values.objectForKey(key).is_some_and(|v| {
                        v.downcast_ref::<NSNumber>()
                            .is_some_and(NSNumber::boolValue)
                    })
                }))
            });
        }
    }
    #[cfg(not(target_os = "macos"))]
    if meta.is_dir()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "app"
                        | "appex"
                        | "bundle"
                        | "framework"
                        | "pkg"
                        | "plugin"
                        | "rtfd"
                        | "pages"
                        | "numbers"
                        | "key"
                        | "photoslibrary"
                        | "xcodeproj"
                        | "xcworkspace"
                )
            })
    {
        return Ok(true);
    }
    Ok(false)
}

/// Shared by strict rebuilds, incremental collection and the live observer.
/// A profile override also permits testing Mac inputs on a non-Mac host.
pub fn discover_while(
    root: &Path,
    platform: Platform,
    strict: bool,
    keep_running: impl Fn() -> bool,
) -> Result<(Vec<PathBuf>, u64)> {
    let mut files = Vec::new();
    let (_, unavailable) = walk_logs(root, platform, strict, |_| keep_running(), Some(&mut files))?;
    files.sort();
    Ok((files, unavailable))
}

/// Look for the first nonempty session log using the collector's path policy.
/// This is a metadata-only hint. It neither reads logs nor verifies token use.
/// Inaccessible children are skipped, as in an incremental refresh. Returning
/// false from `keep_running` interrupts the search with [`Error::Cancelled`].
pub fn has_session_log(
    root: &Path,
    platform: Platform,
    keep_running: impl Fn() -> bool,
) -> Result<bool> {
    probe_session_log(root, platform, |_| keep_running())
}

/// Like [`has_session_log`], but the callback receives true until the first
/// entry is admitted for inspection, including while opening the root.
pub fn probe_session_log(
    root: &Path,
    platform: Platform,
    keep_running: impl Fn(bool) -> bool,
) -> Result<bool> {
    if !keep_running(true) {
        return Err(Error::Cancelled);
    }
    let (found, _) = walk_logs(root, platform, false, keep_running, None)?;
    Ok(found)
}

// With an output list, enumerate every log (including empty files) for
// collection. A probe instead stops as soon as it finds a nonempty log.
fn walk_logs(
    root: &Path,
    platform: Platform,
    strict: bool,
    keep_running: impl Fn(bool) -> bool,
    mut files: Option<&mut Vec<PathBuf>>,
) -> Result<(bool, u64)> {
    const MAX_PENDING_READERS: usize = 8;
    enum Work {
        Open(PathBuf),
        // A Windows directory iterator carries a large inline search buffer.
        // Only interrupted probes need one, never the full collector's path queue.
        Resume(Box<fs::ReadDir>),
    }

    let meta = fs::symlink_metadata(root)?;
    if linked(&meta) || !meta.is_dir() {
        return Err(Error::UnsafePath);
    }
    let mut folders = vec![Work::Open(root.canonicalize()?)];
    let mut unavailable = 0;
    let mut before_first = true;
    while let Some(work) = folders.pop() {
        let mut entries = match work {
            Work::Resume(iter) => *iter,
            // A run of empty directories needs checks between directory opens.
            Work::Open(_) if files.is_none() && !keep_running(before_first) => {
                return Err(Error::Cancelled);
            }
            Work::Open(dir) => match fs::read_dir(dir) {
                Ok(items) => items,
                Err(e) if strict => return Err(e.into()),
                Err(_) => {
                    unavailable += 1;
                    continue;
                }
            },
        };
        for item in entries.by_ref() {
            if !keep_running(before_first) {
                return Err(Error::Cancelled);
            }
            before_first = false;
            let (path, meta) = match item.and_then(|entry| {
                let path = entry.path();
                fs::symlink_metadata(&path).map(|meta| (path, meta))
            }) {
                Ok(pair) => pair,
                Err(e) if strict => return Err(e.into()),
                Err(_) => {
                    unavailable += 1;
                    continue;
                }
            };
            if linked(&meta) {
                continue;
            }
            if platform == Platform::Mac {
                match excluded_child(&path, &meta) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(e) if strict => return Err(e.into()),
                    Err(_) => {
                        unavailable += 1;
                        continue;
                    }
                }
            }
            if meta.is_dir() {
                // Check a project's contents before listing all its siblings.
                // Bound open handles, falling back to queued paths at depth.
                if files.is_none() && folders.len() < MAX_PENDING_READERS {
                    folders.push(Work::Resume(Box::new(entries)));
                    folders.push(Work::Open(path));
                    break;
                }
                folders.push(Work::Open(path));
            } else if meta.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                if let Some(out) = &mut files {
                    out.push(path);
                } else if meta.len() > 0 {
                    return Ok((true, unavailable));
                }
            }
        }
    }
    Ok((false, unavailable))
}

pub(super) fn stamp(meta: &Metadata) -> Result<String> {
    if !meta.is_file() || linked(meta) {
        return Err(Error::UnsafePath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!(
            "u:{}:{}:{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec()
        ))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(format!(
            "w:{}:{}:{}",
            meta.creation_time(),
            meta.last_write_time(),
            meta.len()
        ))
    }
    #[cfg(not(any(unix, windows)))]
    Ok(format!("{}:{:?}", meta.len(), meta.modified()?))
}

/// Shared by the collector and live observer. Never follow a link
/// substituted for a log between discovery and open.
pub fn open(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || linked(&meta) {
        return Err(Error::UnsafePath);
    }
    Ok(file)
}

fn initial(key: &[u8]) -> Fingerprint {
    let mut hash = Fingerprint::new_from_slice(key).expect("HMAC accepts arbitrary key lengths");
    hash.update(b"CodeRim.source-fingerprint.v2|");
    hash
}
fn finish(hash: &Fingerprint) -> String {
    format!("v2:{:x}", hash.clone().finalize().into_bytes())
}

pub(super) fn source_marker(
    store: &Store,
    filename: &str,
    platform: Platform,
) -> Result<(String, Option<String>)> {
    let canonical = format!("{:x}", Sha256::digest(filename.as_bytes()));
    if let Some(stamp) = store
        .db
        .prepare_cached("SELECT stamp FROM checkpoints WHERE source=?1")?
        .query_row([&canonical], |row| row.get::<_, String>(0))
        .optional()?
    {
        return Ok((canonical, Some(stamp)));
    }
    // On macOS URL.standardizedFileURL may remove /private before /var or
    // /tmp, while canonicalize resolves it. Only accept the alias if its old
    // digest was actually imported. The file is still opened with NOFOLLOW
    // and the entire prefix must authenticate before using that checkpoint.
    if platform == Platform::Mac
        && cfg!(target_os = "macos")
        && let Some(alias) = filename.strip_prefix("/private")
        && (alias.starts_with("/var/") || alias.starts_with("/tmp/"))
    {
        let old = format!("{:x}", Sha256::digest(alias.as_bytes()));
        let imported = store
            .db
            .prepare_cached(
                "SELECT c.stamp FROM legacy_sources l LEFT JOIN checkpoints c ON l.source=c.source
                 WHERE l.source=?1",
            )?
            .query_row([&old], |row| row.get::<_, Option<String>>(0))
            .optional()?;
        if let Some(stamp) = imported {
            return Ok((old, stamp));
        }
    }
    Ok((canonical, None))
}

// Invalidating checkpoints can leave history attached to the same path.
// An empty replacement must still reconcile that history. The first input
// also needs a normal commit to bind a new store to its identity platform.
fn empty_placeholder(store: &Store, key: &str) -> Result<bool> {
    Ok(store
        .db
        .prepare_cached(
            "SELECT identity_platform IS NOT NULL AND NOT EXISTS (
                SELECT 1 FROM checkpoints WHERE source=?1
                UNION ALL SELECT 1 FROM native_sources WHERE source=?1
                UNION ALL SELECT 1 FROM legacy_sources WHERE source=?1
                UNION ALL SELECT 1 FROM conversation_sources WHERE source=?1
                UNION ALL SELECT 1 FROM evidence WHERE source=?1
            ) FROM metadata",
        )?
        .query_row([key], |row| row.get(0))?)
}

/// Feed the hash only as bytes are consumed, never when read ahead.
struct Tracked<R> {
    reader: R,
    hash: Fingerprint,
    position: u64,
    line_start: Option<(u64, Fingerprint)>,
}

impl<R: Read> Read for Tracked<BufReader<R>> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let data = self.fill_buf()?;
        let n = buf.len().min(data.len());
        let n = data[..n]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(n, |i| i + 1);
        buf[..n].copy_from_slice(&data[..n]);
        self.consume(n);
        Ok(n)
    }
}
impl<R: Read> BufRead for Tracked<BufReader<R>> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.reader.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        // read_batch_for consumes through at most one newline at a time.
        // Save a digest only for fragmented lines, so a final partial row can
        // be rolled back without rereading any accepted rows in its batch.
        let fragment = &self.reader.buffer()[..n];
        if fragment.ends_with(b"\n") {
            self.line_start = None;
        } else if self.line_start.is_none() && n != 0 {
            self.line_start = Some((self.position, self.hash.clone()));
        }
        self.hash.update(fragment);
        self.reader.consume(n);
        self.position += n as u64;
    }
}

pub struct Collector<'a> {
    pub project_key: &'a [u8],
    pub platform: Platform,
    pub lines_per_batch: usize,
}

impl<'a> Collector<'a> {
    pub fn new(project_key: &'a [u8]) -> Self {
        Self {
            project_key,
            platform: Platform::native(),
            // Bound the duration of an uninterrupted write while avoiding a
            // full WAL sync for every thousand tiny accounting rows. The
            // reader's byte ceiling still governs long or fragmented records.
            lines_per_batch: 2048,
        }
    }
    pub fn collect(&self, store: &mut Store, path: &Path, now_ms: i64) -> Result<Scan> {
        self.collect_with(store, path, now_ms, |_| Ok(()))
    }

    pub fn collect_with(
        &self,
        store: &mut Store,
        path: &Path,
        now_ms: i64,
        mut signal: impl FnMut(Progress) -> Result<()>,
    ) -> Result<Scan> {
        if self.project_key.is_empty() {
            return Err(Error::Invalid);
        }
        store.check_platform(self.platform)?;
        let requested = stamp(&fs::symlink_metadata(path)?)?;
        let path = path.canonicalize()?;
        let filename = path.to_str().ok_or(Error::UnsafePath)?;
        // On the common path, read just the commit marker. The checkpoint
        // JSON and file handle are needed only when there is actual work.
        let (key, marker) = source_marker(store, filename, self.platform)?;
        let backfill = marker.is_some() && !store.has_conversation_source(&key)?;
        if !backfill && let Some(marker) = marker.as_deref() {
            let incomplete = marker.strip_prefix(INCOMPLETE_EOF) == Some(&requested);
            if incomplete || marker.strip_prefix(COMPLETE) == Some(&requested) {
                if stamp(&fs::symlink_metadata(&path)?)? != requested {
                    return Err(Error::SourceChanged);
                }
                return Ok(Scan {
                    incomplete,
                    ..Scan::default()
                });
            }
        }
        let mut file = open(&path)?;
        let meta = file.metadata()?;
        let fingerprint = stamp(&meta)?;
        if fingerprint != requested {
            return Err(Error::SourceChanged);
        }
        let length = meta.len();
        // Avoid a durable transaction for every unused log in a large
        // archive. Rebuilds run inside an explicit transaction and keep
        // their full replay, including empty files.
        if length == 0
            && marker.is_none()
            && store.db.is_autocommit()
            && empty_placeholder(store, &key)?
        {
            signal(Progress::Verifying)?;
            if stamp(&file.metadata()?)? != fingerprint
                || stamp(&fs::symlink_metadata(&path)?)? != fingerprint
            {
                return Err(Error::SourceChanged);
            }
            return Ok(Scan::default());
        }
        let mut version = store.version()?;
        let mut saved = store.cursor(&key)?.unwrap_or_default();
        let mut scan = Scan::default();
        // A Swift analytics backfill was explicitly waiting for a whole-file
        // replay. Only restart the legacy checkpoint. Committed Rust batches
        // from an interrupted replay must still resume incrementally.
        if saved.stamp.starts_with("legacy:")
            && store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM legacy_sources WHERE source=?1 AND backfill=1)",
                [&key],
                |row| row.get::<_, bool>(0),
            )?
        {
            saved = Cursor {
                generation: saved.generation.checked_add(1).ok_or(Error::Invalid)?,
                ..Default::default()
            };
        }
        if !backfill && saved.stamp == fingerprint && saved.checkpoint.offset == length {
            scan.incomplete = saved.checkpoint.skipping_oversized;
            return Ok(scan);
        }
        let cutoff_ns = if version.cutoff_ms.is_some() {
            store.cutoff_sub_ms_ns()?
        } else {
            999_999
        };
        let ctx = Context {
            source: store.provider(),
            filename,
            project_key: self.project_key,
            cutoff_ms: version.cutoff_ms,
            now_ms,
        };
        let mut hash = initial(self.project_key);
        let previous = saved.checkpoint.offset;
        if previous > 0 && previous <= length {
            let mut scratch = vec![0; 128 * 1024];
            while scan.verified_bytes < previous {
                signal(Progress::Verifying)?;
                let n = (previous - scan.verified_bytes).min(scratch.len() as u64) as usize;
                file.read_exact(&mut scratch[..n]).map_err(|error| {
                    if error.kind() == io::ErrorKind::UnexpectedEof {
                        Error::SourceChanged
                    } else {
                        Error::Io(error)
                    }
                })?;
                hash.update(&scratch[..n]);
                scan.verified_bytes += n as u64;
            }
        }
        if previous > length || (previous > 0 && finish(&hash) != saved.fingerprint) {
            saved = Cursor {
                generation: saved.generation.checked_add(1).ok_or(Error::Invalid)?,
                ..Default::default()
            };
            scan.replaced = true;
            file.seek(SeekFrom::Start(0))?;
            hash = initial(self.project_key);
        }
        let offset = saved.checkpoint.offset;
        if backfill && offset > 0 {
            // A pre-chart checkpoint authenticated successfully. Project its
            // prefix once without replaying any accounting rows or changing
            // the accounting checkpoint. A failed scan rolls back as a unit.
            file.seek(SeekFrom::Start(0))?;
            let mut old = BufReader::with_capacity(64 * 1024, (&file).take(offset));
            let mut point = coderim_ingest::Checkpoint::default();
            let mut tx = store.begin(version)?;
            tx.retire_chart(&key, true)?;
            while point.offset < offset {
                signal(Progress::Verifying)?;
                let batch = read_batch_precise(
                    &mut old,
                    &point,
                    &ctx,
                    self.lines_per_batch,
                    self.platform,
                    cutoff_ns,
                )?;
                if batch.checkpoint.offset <= point.offset {
                    return Err(Error::SourceChanged);
                }
                tx.conversation_batch(&key, &batch)?;
                point = batch.checkpoint;
            }
            if stamp(&file.metadata()?)? != fingerprint
                || stamp(&fs::symlink_metadata(&path)?)? != fingerprint
            {
                return Err(Error::SourceChanged);
            }
            version = tx.commit()?;
        }
        let mut reader = Tracked {
            reader: BufReader::with_capacity(64 * 1024, (&file).take(length - offset)),
            hash,
            position: offset,
            line_start: None,
        };
        loop {
            let start = saved.checkpoint.offset;
            let mut batch = read_batch_precise(
                &mut reader,
                &saved.checkpoint,
                &ctx,
                self.lines_per_batch,
                self.platform,
                cutoff_ns,
            )?;
            let end = batch.checkpoint.offset;
            scan.lines += batch.lines;
            scan.incomplete =
                batch.incomplete || (end == length && batch.checkpoint.skipping_oversized);
            scan.parsed_bytes += reader.position - start;
            if end == start && reader.position < length && !batch.incomplete {
                return Err(Error::SourceChanged);
            }
            // The unfinished row is deliberately outside the saved digest.
            if reader.position != end {
                if reader.position != length {
                    return Err(Error::SourceChanged);
                }
                let (position, before) = reader.line_start.take().ok_or(Error::Invalid)?;
                if !batch.incomplete || position != end {
                    return Err(Error::Invalid);
                }
                reader.hash = before;
            }
            if scan.incomplete {
                saved.stamp = format!("{INCOMPLETE_EOF}{fingerprint}");
            } else if end < length {
                saved.stamp = format!("{IN_PROGRESS}{fingerprint}");
            } else {
                saved.stamp = format!("{COMPLETE}{fingerprint}");
            }
            saved.fingerprint = finish(&reader.hash);
            signal(Progress::BeforeCommit)?;
            let mut tx = store.begin(version)?;
            if scan.replaced && scan.batches == 0 {
                tx.retire_source(&key)?;
            } else if start == 0 && scan.batches == 0 {
                // A shared source may have shrunk to zero in another
                // profile. Its authenticated prefix is then empty.
                tx.retire_chart(&key, true)?;
            }
            scan.changed += tx.batch(
                &key,
                &mut batch,
                self.platform,
                end == length && !scan.incomplete,
            )?;
            saved.checkpoint = batch.checkpoint;
            tx.save_cursor(&key, &saved)?;
            signal(Progress::Staged)?;
            if stamp(&file.metadata()?)? != fingerprint
                || stamp(&fs::symlink_metadata(&path)?)? != fingerprint
            {
                return Err(Error::SourceChanged);
            }
            version = tx.commit()?;
            scan.batches += 1;
            signal(Progress::AfterCommit)?;
            if end == length || scan.incomplete {
                return Ok(scan);
            }
        }
    }
}
