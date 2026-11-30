//! Borrow the parent and agent nickname fields in an ordinary thread spawn record.
use std::ptr;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Source<'a> {
    #[serde(borrow)]
    subagent: Subagent<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Subagent<'a> {
    #[serde(borrow)]
    thread_spawn: Spawn<'a>,
}

#[derive(serde::Deserialize)]
struct Spawn<'a> {
    parent_thread_id: &'a str,
    agent_nickname: Option<&'a str>,
    #[serde(rename = "depth")]
    _depth: Option<i32>,
    #[serde(rename = "agent_role")]
    _role: Option<&'a str>,
    #[serde(flatten)]
    _additional: std::collections::BTreeMap<&'a str, ExtraScalar>,
}

// An unrecognized flat metadata field cannot select the parent. Only accept
// scalars whose Foundation and serde representations are both unambiguous.
#[derive(serde::Deserialize)]
#[serde(try_from = "serde_json::Value")]
struct ExtraScalar;
impl TryFrom<serde_json::Value> for ExtraScalar {
    type Error = &'static str;
    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        use serde_json::Value;
        match value {
            Value::Null | Value::Bool(_) | Value::String(_) => Ok(Self),
            Value::Number(n) if n.is_i64() => Ok(Self),
            _ => Err("use the host for structured or nonintegral metadata"),
        }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct SpawnText {
    parent: *const u8,
    parent_len: usize,
    nickname: *const u8,
    nickname_len: usize,
}

/// # Safety
/// The input lends length bytes for this call and for as long as the returned
/// spans are consumed. Unrecognized shapes request the host's full JSON reader.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_local_thread_spawn(bytes: *const u8, length: usize) -> SpawnText {
    if bytes.is_null() || !(1..=8192).contains(&length) {
        return SpawnText::default();
    }
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
    // Foundation also accepts escapes, duplicate object keys and other source
    // variants. Restrict the borrowed representation to ordinary unescaped fields.
    if memchr::memchr(b'\\', bytes).is_some() {
        return SpawnText::default();
    }
    let Ok(source) = serde_json::from_slice::<Source<'_>>(bytes) else {
        return SpawnText::default();
    };
    let spawn = source.subagent.thread_spawn;
    let nickname = spawn.agent_nickname;
    SpawnText {
        parent: spawn.parent_thread_id.as_ptr(),
        parent_len: spawn.parent_thread_id.len(),
        nickname: nickname.map_or(ptr::null(), str::as_ptr),
        nickname_len: nickname.map_or(0, str::len),
    }
}

/// Windows displays the exact spelling from the edge entering the main parent.
/// A missing row (-2) is a visible root. A missing edge (-1), cycle, or path
/// without a terminal in 64 steps has no main parent.
///
/// # Safety
/// Edges and output are disjoint initialized/writable arrays of count elements.
/// A failed validation writes no output.
#[cfg(any(target_os = "windows", target_os = "macos", test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_thread_root_edges(
    edges: *const i32,
    count: usize,
    output: *mut i32,
) -> u8 {
    if !(1..=8192).contains(&count) || edges.is_null() || output.is_null() {
        return 0;
    }
    let edges = unsafe { std::slice::from_raw_parts(edges, count) };
    if edges.iter().any(|&id| id < -2 || id >= count as i32) {
        return 0;
    }
    let roots = unsafe { std::slice::from_raw_parts_mut(output, count) };
    for (start, root) in roots.iter_mut().enumerate() {
        *root = -1;
        let mut current = start;
        for _ in 0..64 {
            let next = edges[current];
            if next == -1 {
                break;
            }
            if next == -2 || edges[next as usize] == -1 {
                *root = current as i32;
                break;
            }
            current = next as usize;
        }
    }
    1
}
