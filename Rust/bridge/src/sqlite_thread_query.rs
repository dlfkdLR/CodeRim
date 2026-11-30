//! Initial local thread catalogue read. The two SELECTs for supplementary
//! project and desktop labels still run after this statement has finalized.
use crate::sqlite_catalog_labels::{Statement, label};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;

const ROLLOUT: u16 = 1;
const NAME: u16 = 2;
const NICK: u16 = 4;
const SOURCE: u16 = 8;
const PROJECT: u16 = 16;
const MODEL: u16 = 32;
const EFFORT: u16 = 64;
const DAYBREAK: u16 = 128;
const TOKENS: u16 = 256;
const CREATED: u16 = 512;
const CREATED_MS: u16 = 1024;
const UPDATED: u16 = 2048;
const UPDATED_MS: u16 = 4096;

fn schema(db: *mut c_void) -> u16 {
    let Some(mut s) = Statement::prepare(db, c"PRAGMA table_info(threads)") else {
        return 0;
    };
    let mut fields = 0;
    while s.next() {
        fields |= match s.text(1).to_bytes() {
            b"rollout_path" => ROLLOUT,
            b"name" => NAME,
            b"agent_nickname" => NICK,
            b"source" => SOURCE,
            b"project_id" => PROJECT,
            b"model" => MODEL,
            b"reasoning_effort" => EFFORT,
            b"daybreak_enabled" => DAYBREAK,
            b"tokens_used" => TOKENS,
            b"created_at" => CREATED,
            b"created_at_ms" => CREATED_MS,
            b"updated_at" => UPDATED,
            b"updated_at_ms" => UPDATED_MS,
            _ => 0,
        };
    }
    fields
}

fn query(fields: u16, archived: bool, limited: bool, limit: i64) -> CString {
    let select = |mask, text| if fields & mask != 0 { text } else { "NULL" };
    let time = |long, short, both, ms, seconds| match (fields & long != 0, fields & short != 0) {
        (true, true) => both,
        (true, false) => ms,
        (false, true) => seconds,
        _ => "NULL",
    };
    let created = time(
        CREATED_MS,
        CREATED,
        "COALESCE(created_at_ms, created_at * 1000)",
        "created_at_ms",
        "created_at * 1000",
    );
    let updated = time(
        UPDATED_MS,
        UPDATED,
        "COALESCE(updated_at_ms, updated_at * 1000)",
        "updated_at_ms",
        "updated_at * 1000",
    );
    let mut sql = format!(
        "SELECT id, rollout_path, cwd, {}, substr(title, 1, 161), {}, {}, {}, {}, {}, {}, {}, {created}, {updated} FROM threads {} ORDER BY {updated} DESC",
        select(NAME, "substr(name, 1, 161)"),
        select(PROJECT, "project_id"),
        select(SOURCE, "substr(source, 1, 8193)"),
        select(NICK, "substr(agent_nickname, 1, 161)"),
        select(MODEL, "substr(model, 1, 81)"),
        select(EFFORT, "substr(reasoning_effort, 1, 33)"),
        select(DAYBREAK, "daybreak_enabled"),
        select(TOKENS, "tokens_used"),
        if archived { "" } else { "WHERE archived = 0" }
    );
    if limited {
        use std::fmt::Write;
        write!(sql, " LIMIT {}", limit.max(1)).expect("writing to String");
    }
    CString::new(sql).expect("trusted query fragments")
}

#[repr(C)]
pub struct Name {
    bytes: *const u8,
    length: usize,
    ready: u8,
}
fn name(field: &CStr) -> Name {
    if let Some((s, ready)) = label(field.to_bytes()) {
        Name {
            bytes: s.as_ptr(),
            length: s.len(),
            ready,
        }
    } else {
        Name {
            bytes: ptr::null(),
            length: 0,
            ready: 0,
        }
    }
}
fn positive(field: &CStr, max: i64) -> i64 {
    field
        .to_str()
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| (1..=max).contains(n))
        .unwrap_or(0)
}

#[repr(C)]
pub struct Row {
    id: *const c_char,
    rollout: *const c_char,
    cwd: *const c_char,
    prompt: *const c_char,
    project: *const c_char,
    source: *const c_char,
    model: *const c_char,
    effort: *const c_char,
    daybreak_fallback: *const c_char,
    name: Name,
    nickname: Name,
    tokens: i64,
    created: i64,
    updated: i64,
    daybreak: bool,
}

impl Row {
    fn read(s: &Statement) -> Self {
        let spawn = s.text(6);
        // Support escaped JSON keys and Swift's Unicode decoding in the host.
        // A plain source such as "cli" or "vscode" cannot identify an agent.
        let maybe_spawn = spawn.to_bytes().len() <= 8192
            && (spawn.to_bytes().contains(&b'\\')
                || memchr::memmem::find(spawn.to_bytes(), b"subagent").is_some());
        let day = s.text(10);
        Self {
            id: s.text(0).as_ptr(),
            rollout: s.text(1).as_ptr(),
            cwd: s.text(2).as_ptr(),
            prompt: s.text(4).as_ptr(),
            project: s.text(5).as_ptr(),
            source: if maybe_spawn {
                spawn.as_ptr()
            } else {
                ptr::null()
            },
            model: s.text(8).as_ptr(),
            effort: s.text(9).as_ptr(),
            daybreak_fallback: if day.to_bytes().is_ascii() {
                ptr::null()
            } else {
                day.as_ptr()
            },
            name: name(s.text(3)),
            nickname: name(s.text(7)),
            tokens: positive(s.text(11), 1_000_000_000_000),
            created: positive(s.text(12), 4_102_444_800_000),
            updated: positive(s.text(13), 4_102_444_800_000),
            daybreak: day.to_bytes() == b"1" || day.to_bytes().eq_ignore_ascii_case(b"true"),
        }
    }
}

/// # Safety
/// The caller lends a live SQLite connection. The synchronous receiver copies
/// every required column before the next step; no pointer outlives its row.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_local_thread_rows(
    db: *mut c_void,
    archived: bool,
    limited: bool,
    limit: i64,
    context: *mut c_void,
    visit: Option<extern "C" fn(*mut c_void, *const Row)>,
) -> u8 {
    let Some(visit) = visit else { return 0 };
    if db.is_null() || context.is_null() {
        return 0;
    }
    let fields = schema(db);
    if fields & ROLLOUT == 0 {
        return 0;
    }
    if let Some(mut stmt) = Statement::prepare(db, &query(fields, archived, limited, limit)) {
        while stmt.next() {
            visit(context, &Row::read(&stmt));
        }
    }
    // Parents use these three optional expressions after the label stores are read.
    (fields & (ROLLOUT | NAME | NICK | SOURCE)) as u8
}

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

#[repr(C)]
pub struct ParentRow {
    columns: [*const c_char; 6],
}

/// # Safety
/// db is a live SQLite handle. The ordered keys are NUL-terminated and occupy
/// exactly length borrowed bytes. The visitor copies its six temporary C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_local_thread_ancestors(
    db: *mut c_void,
    fields: u8,
    keys: *const u8,
    length: usize,
    context: *mut c_void,
    visit: Option<extern "C" fn(*mut c_void, *const ParentRow)>,
) {
    let Some(visit) = visit else { return };
    if db.is_null() || keys.is_null() || length == 0 || length > isize::MAX as usize {
        return;
    }
    let keys = unsafe { std::slice::from_raw_parts(keys, length) };
    if keys.last() != Some(&0) {
        return;
    }
    let column = |flag: u16, expression| {
        if u16::from(fields) & flag != 0 {
            expression
        } else {
            "NULL"
        }
    };
    let select = format!(
        "SELECT id, {}, substr(title, 1, 161), {}, {}, rollout_path FROM threads WHERE id IN (",
        column(NAME, "substr(name, 1, 161)"),
        column(NICK, "substr(agent_nickname, 1, 161)"),
        column(SOURCE, "substr(source, 1, 8193)")
    );
    let mut keys = keys.split_inclusive(|b| *b == 0);
    let mut bindings = Vec::with_capacity(128);
    let mut storage = Vec::<u8>::new();
    let mut rows: Vec<[usize; 6]> = Vec::new();
    loop {
        bindings.clear();
        bindings.extend(keys.by_ref().take(128));
        if bindings.is_empty() {
            break;
        }
        let mut sql = select.clone();
        for i in 0..bindings.len() {
            if i != 0 {
                sql.push(',');
            }
            sql.push('?');
        }
        sql.push(')');
        let sql = CString::new(sql).expect("trusted query fragments");
        let Some(mut stmt) = Statement::prepare(db, &sql) else {
            continue;
        };
        for (i, key) in bindings.iter().enumerate() {
            stmt.bind_text(
                i as i32 + 1,
                CStr::from_bytes_with_nul(key).expect("one terminator"),
            );
        }
        rows.clear();
        storage.clear();
        while stmt.next() {
            let offsets = std::array::from_fn(|i| {
                let offset = storage.len();
                storage.extend_from_slice(stmt.text(i as i32).to_bytes_with_nul());
                offset
            });
            rows.push(offsets);
        }
        // The released SQL reader returns a batch before resolving its titles.
        // In particular an attachment lookup may overlap another writer's commit.
        drop(stmt);
        for offsets in &rows {
            let row = ParentRow {
                columns: offsets.map(|offset| storage[offset..].as_ptr().cast()),
            };
            visit(context, &row);
        }
    }
}
