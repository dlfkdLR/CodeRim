//! Track the launched children of one local Claude session.
use crate::json_compat::{Object, supported_strings};
use serde::Deserialize;
use std::{
    collections::HashMap,
    ffi::{OsStr, c_void},
    fs::{self, Metadata, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::PathBuf,
    slice,
};

const SUFFIX: &[u8] = b".meta.json";
const MAX_BYTES: u64 = 1_048_576;
type Hook = extern "C" fn(*mut c_void, u8);
type Decode = extern "C" fn(*mut c_void, u8, *const u8, usize) -> u8;

#[derive(PartialEq)]
struct Stamp {
    modified: i64,
    nanos: i64,
    size: u64,
    device: u64,
    inode: u64,
    kind: u32,
}
impl Stamp {
    fn from(m: &Metadata) -> Self {
        Self {
            modified: m.mtime(),
            nanos: m.mtime_nsec(),
            size: m.size(),
            device: m.dev(),
            inode: m.ino(),
            kind: m.mode() & libc::S_IFMT as u32,
        }
    }
    fn seconds(&self) -> f64 {
        self.modified as f64 + self.nanos as f64 / 1_000_000_000.0
    }
}
struct Settled {
    stamp: Stamp,
    finished: bool,
    pass: u64,
}
#[derive(Default)]
pub struct Children {
    entries: HashMap<Vec<u8>, Settled>,
    pass: u64,
    directory: PathBuf,
    name: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Child<'a> {
    finished: Option<bool>,
    description: Option<&'a str>,
    agent_type: Option<&'a str>,
}

fn decode(bytes: &[u8], context: *mut c_void, field: Decode) -> u8 {
    if supported_strings::<true>(bytes, |s| str::from_utf8(s).is_ok())
        && let Ok(Object(row)) = serde_json::from_slice::<Object<Child<'_>>>(bytes)
    {
        if row.finished == Some(true) {
            return 1;
        }
        let title = row
            .description
            .filter(|s| !s.is_empty())
            .or(row.agent_type)
            .unwrap_or("Sub-agent");
        field(context, 1, title.as_ptr(), title.len());
        return 2;
    }
    field(context, 0, bytes.as_ptr(), bytes.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_claude_children_new() -> *mut Children {
    Box::into_raw(Box::default())
}

/// # Safety
/// An exclusively borrowed live cache and a readable UTF-8 directory path are required.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_children_begin(
    children: *mut Children,
    dir: *const u8,
    count: usize,
) {
    let Some(c) = (unsafe { children.as_mut() }) else {
        return;
    };
    if dir.is_null() || count == 0 || count > isize::MAX as usize {
        c.directory.clear();
        return;
    }
    let path = OsStr::from_bytes(unsafe { slice::from_raw_parts(dir, count) });
    if c.directory.as_os_str() != path {
        c.directory = path.into();
    }
    c.pass = c.pass.wrapping_add(1);
    if c.pass == 0 {
        for item in c.entries.values_mut() {
            item.pass = 0;
        }
        c.pass = 1;
    }
}

struct Observation<'a> {
    key: &'a [u8],
    name: &'a [u8],
    reference: f64,
    context: *mut c_void,
    hook: Option<Hook>,
    field: Decode,
}

impl Children {
    fn path(&mut self, name: &[u8], log: bool) -> &std::path::Path {
        self.name.clear();
        if log {
            self.name
                .extend_from_slice(&name[..name.len() - SUFFIX.len()]);
            self.name.extend_from_slice(b".jsonl");
        } else {
            self.name.extend_from_slice(name);
        }
        self.directory.push(OsStr::from_bytes(&self.name));
        &self.directory
    }
    fn stamp(&mut self, name: &[u8], log: bool) -> Option<Stamp> {
        let result = fs::symlink_metadata(self.path(name, log))
            .ok()
            .map(|m| Stamp::from(&m));
        self.directory.pop();
        result
    }
    fn observe(&mut self, o: Observation<'_>) -> Option<f64> {
        if let Some(cached) = self.entries.get(o.key) {
            let watch_log = !cached.finished;
            let current = self.stamp(o.name, watch_log);
            if let Some(held) = self.entries.get_mut(o.key)
                && current.as_ref() == Some(&held.stamp)
            {
                held.pass = self.pass;
                return None;
            }
            self.entries.remove(o.key);
        }
        let log = self.stamp(o.name, true)?;
        // Date.timeIntervalSince(_:) subtracts two reference-epoch values.
        let age = o.reference - (log.seconds() - 978_307_200.0);
        if age.is_nan() || age >= 120.0 {
            if age > 3600.0 {
                self.entries.insert(
                    o.key.to_vec(),
                    Settled {
                        stamp: log,
                        finished: false,
                        pass: self.pass,
                    },
                );
            }
            return None;
        }
        if let Some(h) = o.hook {
            h(o.context, 0);
        }
        let input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(self.path(o.name, false));
        self.directory.pop();
        let mut file = input.ok()?;
        let opened = file.metadata().ok()?;
        if !opened.is_file() || opened.uid() != unsafe { libc::getuid() } {
            return None;
        }
        if let Some(h) = o.hook {
            h(o.context, 1);
        }
        let before = file.metadata().ok()?;
        if before.len() > MAX_BYTES {
            return None;
        }
        let observed = Stamp::from(&before);
        let mut bytes = Vec::with_capacity(before.len() as usize + 1);
        file.by_ref()
            .take(before.len() + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX_BYTES as usize {
            return None;
        }
        match decode(&bytes, o.context, o.field) {
            1 => {
                if file
                    .metadata()
                    .ok()
                    .is_some_and(|m| Stamp::from(&m) == observed)
                    && self.stamp(o.name, false).as_ref() == Some(&observed)
                {
                    self.entries.insert(
                        o.key.to_vec(),
                        Settled {
                            stamp: observed,
                            finished: true,
                            pass: self.pass,
                        },
                    );
                }
                None
            }
            2 => Some(log.seconds()),
            _ => None,
        }
    }
}

/// # Safety
/// The caller lends a live cache, a Foundation-listed single filename, optional canonical-key
/// bytes, and synchronous metadata callbacks. No callback may mutate the cache reentrantly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_children_observe(
    children: *mut Children,
    name: *const u8,
    n: usize,
    key: *const u8,
    k: usize,
    reference: f64,
    context: *mut c_void,
    hook: Option<Hook>,
    field: Option<Decode>,
) -> f64 {
    let (Some(c), Some(field)) = (unsafe { children.as_mut() }, field) else {
        return f64::NAN;
    };
    if c.directory.as_os_str().is_empty()
        || context.is_null()
        || name.is_null()
        || !(SUFFIX.len()..=4096).contains(&n)
        || k > 16384
        || (k != 0 && key.is_null())
    {
        return f64::NAN;
    }
    let name = unsafe { slice::from_raw_parts(name, n) };
    if !name.ends_with(SUFFIX) || name.contains(&b'/') || name.contains(&0) {
        return f64::NAN;
    }
    let key = if k == 0 {
        name
    } else {
        unsafe { slice::from_raw_parts(key, k) }
    };
    c.observe(Observation {
        key,
        name,
        reference,
        context,
        hook,
        field,
    })
    .unwrap_or(f64::NAN)
}

/// # Safety
/// The handle is exclusively borrowed after the complete directory listing was visited.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_children_end(children: *mut Children) {
    if let Some(c) = unsafe { children.as_mut() } {
        c.entries.retain(|_, v| v.pass == c.pass);
        if c.entries.is_empty() {
            c.entries = HashMap::new();
        }
    }
}
/// # Safety
/// This consumes a live handle exactly once, or accepts null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_children_free(children: *mut Children) {
    if !children.is_null() {
        drop(unsafe { Box::from_raw(children) });
    }
}
