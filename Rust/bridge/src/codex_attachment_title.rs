//! Read the first displayable request in an attachment-first Codex rollout.
use crate::desktop_sha256::sha256;
use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    fs::File,
    os::unix::{ffi::OsStrExt, fs::FileExt},
    sync::{Arc, LazyLock, Mutex},
};

const CHUNK: usize = 64 * 1024;
const LIMIT: usize = 1024 * 1024;
// Foundation accepts UTF-16 JSON. One two-byte code unit can become three UTF-8
// bytes; a single grapheme may contain enough combining marks to fill the scan.
const MAX_TITLE_UTF8: usize = LIMIT / 2 * 3 + '…'.len_utf8();
const CACHE_ENTRIES: usize = 1024;
type Text = extern "C" fn(*mut c_void, *const u8, usize);
type Title = Arc<[u8]>;
type Resolve = extern "C" fn(*const u8, usize, *mut c_void, Text);

#[derive(Eq, Hash, PartialEq)]
struct Identity {
    path: Box<[u8]>,
    device: i32,
    inode: u64,
}

#[derive(Clone)]
struct Entry {
    size: usize,
    modified: f64,
    scanned: usize,
    digest: [u8; 32],
    title: Option<Title>,
}

static TITLES: LazyLock<Mutex<HashMap<Identity, Entry>>> = LazyLock::new(Mutex::default);

fn may_contain_request(line: &[u8]) -> bool {
    // Foundation also accepts UTF-16/32 and escaped keys. Preserve those inputs
    // for its decoder, including JSON with an escaped marker or surrogate pair.
    if memchr::memchr2(b'\\', 0, line).is_some() {
        return true;
    }
    let has = |s: &[u8]| memchr::memmem::find(line, s).is_some();
    has(br#""user_message""#) || (has(br#""input_text""#) && has(br#""user""#))
}

extern "C" fn retain_title(slot: *mut c_void, bytes: *const u8, count: usize) {
    if slot.is_null() || bytes.is_null() || count == 0 || count > MAX_TITLE_UTF8 {
        return;
    }
    // SAFETY: the synchronous resolve callback received this slot from scan
    // and lends its title bytes only until this function returns.
    unsafe {
        *slot.cast::<Option<Title>>() = Some(Arc::from(std::slice::from_raw_parts(bytes, count)))
    };
}

fn scan(
    file: &File,
    size: usize,
    cancelled: extern "C" fn() -> bool,
    resolve: Resolve,
) -> Option<(Option<Title>, Vec<u8>)> {
    let end = size.min(LIMIT);
    let mut bytes = Vec::new();
    let mut line_start = 0;
    let mut title = None;
    while bytes.len() < end && title.is_none() && !cancelled() {
        let start = bytes.len();
        bytes.resize(end.min(start + CHUNK), 0);
        let count = file.read_at(&mut bytes[start..], start as u64).ok()?;
        bytes.truncate(start + count);
        if count == 0 {
            break;
        }
        for next in memchr::memchr_iter(b'\n', &bytes[start..]) {
            let stop = start + next;
            let line = &bytes[line_start..stop];
            if may_contain_request(line) {
                resolve(
                    line.as_ptr(),
                    line.len(),
                    (&raw mut title).cast(),
                    retain_title,
                );
                if title.is_some() {
                    break;
                }
            }
            line_start = stop + 1;
        }
    }
    Some((title, bytes))
}

fn prefix_digest(file: &File, buf: &mut [u8]) -> Option<[u8; 32]> {
    // A separate read observes the file again, even on a cold scan. A concurrent
    // rewrite before that read has the same effect on the stored digest as v2.1.41.
    if buf.is_empty() || file.read_at(buf, 0).ok()? != buf.len() {
        return None;
    }
    sha256(buf)
}

fn read(
    path: &CStr,
    canonical: &[u8],
    cancelled: extern "C" fn() -> bool,
    resolve: Resolve,
) -> Option<Title> {
    let status = super::file_stat(path.as_ptr())?;
    if status.st_mode & libc::S_IFMT != libc::S_IFREG {
        return None;
    }
    let size = usize::try_from(status.st_size).ok()?;
    let modified = super::reference_mtime(&status);
    let key = Identity {
        path: canonical.into(),
        device: status.st_dev,
        inode: status.st_ino,
    };
    let saved = TITLES.lock().ok()?.get(&key).cloned();
    if let Some(entry) = &saved {
        if size == entry.size && modified == entry.modified {
            return entry.title.clone();
        }
        if size > entry.size && entry.title.is_none() && entry.size >= LIMIT {
            return None;
        }
    }
    let file = File::open(std::ffi::OsStr::from_bytes(path.to_bytes())).ok()?;
    if let Some(entry) = saved
        && size > entry.size
        && entry.title.is_some()
        && prefix_digest(&file, &mut vec![0; entry.scanned]) == Some(entry.digest)
    {
        let title = entry.title.clone();
        TITLES.lock().ok()?.insert(
            key,
            Entry {
                size,
                modified,
                ..entry
            },
        );
        return title;
    }
    let (title, mut bytes) = scan(&file, size, cancelled, resolve)?;
    let scanned = bytes.len();
    let digest = prefix_digest(&file, &mut bytes)?;
    let mut entries = TITLES.lock().ok()?;
    if entries.len() >= CACHE_ENTRIES {
        entries.clear();
    }
    entries.insert(
        key,
        Entry {
            size,
            modified,
            scanned,
            digest,
            title: title.clone(),
        },
    );
    title
}

/// # Safety
/// Both strings are NUL-terminated and borrowed until return. A null canonical
/// spelling means the raw path already supplies Swift's canonical cache key.
/// Callbacks consume their borrowed bytes synchronously. The resolver calls its
/// writer only during that invocation and cannot retain the opaque writer slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_codex_attachment_title(
    filename: *const c_char,
    canonical_path: *const c_char,
    context: *mut c_void,
    cancelled: Option<extern "C" fn() -> bool>,
    resolve: Option<Resolve>,
    output: Option<Text>,
) {
    let (Some(cancelled), Some(resolve), Some(output)) = (cancelled, resolve, output) else {
        return;
    };
    if filename.is_null() || context.is_null() {
        return;
    }
    let path = unsafe { CStr::from_ptr(filename) };
    let canonical = if canonical_path.is_null() {
        path
    } else {
        unsafe { CStr::from_ptr(canonical_path) }
    };
    if let Some(title) = read(path, canonical.to_bytes(), cancelled, resolve) {
        output(context, title.as_ptr(), title.len());
    }
}
