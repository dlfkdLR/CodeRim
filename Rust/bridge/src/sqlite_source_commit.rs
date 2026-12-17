//! Atomic source-import writes shared by Codex and Claude on the same database
//! handle used for snapshots and maintenance. The host supplies its event batch
//! projection and retains file protection and the post-commit counter read.
use super::RawState;
use super::apple_sqlite::{self as sql, SQLITE_DONE, SQLITE_NULL, SQLITE_ROW};
use super::sqlite_transaction::{CREATE_MESSAGE_EXCLUSIONS, Connection, Failure};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::{ptr, slice};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    offset: usize,
    length: isize,
}

#[repr(C)]
pub struct Evidence {
    source: Text,
    position: i64,
    observed_at: f64,
}

#[repr(C)]
pub struct Checkpoint {
    source: Text,
    file_id: Text,
    fingerprint: Text,
    session: Text,
    model: Text,
    project: Text,
    parent: Text,
    project_name: Text,
    generation: i64,
    offset: i64,
    size: i64,
    modified: i64,
    ordinal: i64,
    images: i64,
    started: f64,
    skipping: u8,
    pending: u8,
    inherits: u8,
    replay: u8,
    has_started: u8,
    has_ordinal: u8,
}

#[repr(C)]
pub struct Request {
    checkpoint: Checkpoint,
    counter: RawState<f64>,
    expected: RawState<f64>,
    epoch: i64,
    byte_limit: i64,
    has_counter: u8,
    has_expected: u8,
    has_epoch: u8,
    has_events: u8,
    merges_messages: u8,
}

enum Error {
    Sql(Failure),
    Stale,
    Limit,
    SizeOverflow,
    BadText,
    Callback,
    Invalid,
}
impl From<Failure> for Error {
    fn from(value: Failure) -> Self {
        Self::Sql(value)
    }
}
type Result<T> = std::result::Result<T, Error>;

#[link(name = "sqlite3")]
unsafe extern "C" {
    fn sqlite3_get_autocommit(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        size: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_clear_bindings(stmt: *mut c_void) -> c_int;
    fn sqlite3_expired(stmt: *mut c_void) -> c_int;
    fn sqlite3_stmt_status(stmt: *mut c_void, op: c_int, reset: c_int) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut c_void, index: c_int, value: i64) -> c_int;
    fn sqlite3_bind_double(stmt: *mut c_void, index: c_int, value: f64) -> c_int;
    fn sqlite3_bind_null(stmt: *mut c_void, index: c_int) -> c_int;
}

// The actor owns one cache per SQLite connection. Only these static SQL texts
// enter it. A statement is checked out for exclusive use and retains no bindings
// after the transaction. A changed schema invalidates even queries with no rows
// to step (e.g. preparing the event UPSERT in a checkpoint-only commit).
pub struct CommitCache {
    db: Connection,
    rebuilding: bool,
    idle: RefCell<Vec<(*const c_char, *mut c_void)>>,
    schema: Cell<Option<i64>>,
    cacheable: Cell<bool>,
}
impl CommitCache {
    fn new(db: *mut c_void) -> Self {
        Self {
            db: Connection(db),
            rebuilding: false,
            idle: RefCell::new(Vec::new()),
            schema: Cell::new(None),
            cacheable: Cell::new(false),
        }
    }
    fn clear(&self) {
        for (_, handle) in self.idle.borrow_mut().drain(..) {
            unsafe { sqlite3_finalize(handle) };
        }
    }
    fn refresh(&self) {
        let version = pragma(self, c"PRAGMA schema_version").ok();
        if version.is_none() || self.schema.replace(version) != version {
            self.clear()
        }
        self.cacheable.set(version.is_some());
    }
}
impl Drop for CommitCache {
    fn drop(&mut self) {
        self.clear()
    }
}
struct Statement<'a> {
    ptr: *mut c_void,
    db: &'a CommitCache,
    key: *const c_char,
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // A constraint, schema or interrupt error must not poison a later attempt.
        // SQLite may prepare from a stale local schema until a statement actually
        // runs. Retaining an unstepped event UPSERT would turn the next prepare
        // failure into a step failure after an external rename.
        const SQLITE_STMTSTATUS_RUN: c_int = 6;
        if self.db.cacheable.get()
            && unsafe { sqlite3_stmt_status(self.ptr, SQLITE_STMTSTATUS_RUN, 1) } > 0
            && unsafe { sql::sqlite3_reset(self.ptr) } == 0
            && unsafe { sqlite3_clear_bindings(self.ptr) } == 0
        {
            self.db.idle.borrow_mut().push((self.key, self.ptr));
        } else {
            unsafe { sqlite3_finalize(self.ptr) };
        }
    }
}

impl<'a> Statement<'a> {
    fn new(db: &'a CommitCache, sql: &'static CStr) -> Result<Self> {
        let key = sql.as_ptr();
        let mut idle = db.idle.borrow_mut();
        if let Some(i) = idle.iter().position(|&(name, _)| name == key) {
            let (_, stmt) = idle.swap_remove(i);
            if unsafe { sqlite3_expired(stmt) } == 0 {
                return Ok(Self { ptr: stmt, db, key });
            }
            unsafe { sqlite3_finalize(stmt) };
        }
        let mut stmt = ptr::null_mut();
        let rc = unsafe { sqlite3_prepare_v2(db.db.0, key, -1, &mut stmt, ptr::null_mut()) };
        if rc != 0 || stmt.is_null() {
            return Err(Failure::Statement(db.db.error()).into());
        }
        Ok(Self { ptr: stmt, db, key })
    }

    fn step(&self) -> Result<bool> {
        match unsafe { sql::sqlite3_step(self.ptr) } {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            _ => Err(Failure::Step(self.db.db.error()).into()),
        }
    }

    fn finish(&self) -> Result<()> {
        if self.step()? {
            return Err(Failure::Step(self.db.db.error()).into());
        }
        Ok(())
    }

    fn reset(&self) {
        unsafe { sql::sqlite3_reset(self.ptr) };
    }
    fn int(&self, i: i32, n: i64) {
        unsafe { sqlite3_bind_int64(self.ptr, i, n) };
    }
    fn real(&self, i: i32, n: f64) {
        unsafe { sqlite3_bind_double(self.ptr, i, n) };
    }
    fn null(&self, i: i32) {
        unsafe { sqlite3_bind_null(self.ptr, i) };
    }
    fn maybe_real(&self, i: i32, present: u8, value: f64) {
        if present != 0 {
            self.real(i, value)
        } else {
            self.null(i)
        }
    }
    fn bind_bytes(&self, i: i32, value: Option<&[u8]>) -> Result<()> {
        let Some(bytes) = value else {
            return if unsafe { sqlite3_bind_null(self.ptr, i) } == 0 {
                Ok(())
            } else {
                Err(Failure::Statement(self.db.db.error()).into())
            };
        };
        match unsafe { sql::cr_bind_sqlite_text(self.ptr, i, bytes.as_ptr(), bytes.len()) } {
            0 => Ok(()),
            -2 => Err(Error::BadText),
            _ => Err(Failure::Statement(self.db.db.error()).into()),
        }
    }
    fn text(&self, i: i32, field: Text, arena: &[u8]) -> Result<()> {
        self.bind_bytes(i, field.value(arena)?)
    }
    fn column_int(&self, i: i32) -> i64 {
        unsafe { sql::sqlite3_column_int64(self.ptr, i) }
    }
    fn column_real(&self, i: i32) -> f64 {
        unsafe { sql::sqlite3_column_double(self.ptr, i) }
    }
    fn is_null(&self, i: i32) -> bool {
        unsafe { sql::sqlite3_column_type(self.ptr, i) == SQLITE_NULL }
    }
    fn column_text(&self, i: i32) -> Option<&[u8]> {
        let p = unsafe { sql::sqlite3_column_text(self.ptr, i) };
        (!p.is_null()).then(|| unsafe {
            slice::from_raw_parts(p, sql::sqlite3_column_bytes(self.ptr, i) as usize)
        })
    }
}
impl Text {
    fn value(self, arena: &[u8]) -> Result<Option<&[u8]>> {
        if self.length < 0 {
            return Ok(None);
        }
        arena
            .get(
                self.offset
                    ..self
                        .offset
                        .checked_add(self.length as usize)
                        .ok_or(Error::Invalid)?,
            )
            .map(Some)
            .ok_or(Error::Invalid)
    }
}
const QUALITIES: [&[u8]; 5] = [b"exact", b"partial", b"stale", b"unavailable", b"error"];
const REFERENCE_EPOCH: f64 = 978_307_200.0;
fn expected_counter(
    db: &CommitCache,
    id: Text,
    arena: &[u8],
    expected: &RawState<f64>,
) -> Result<bool> {
    let row=Statement::new(db,c"SELECT input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens, last_observed_at, quality FROM session_counters WHERE session_id = ?1")?;
    row.text(1, id, arena)?;
    if !row.step()? {
        return Ok(expected.has_high_water == 0 && expected.has_at == 0 && expected.quality == 0);
    }
    let prior = expected.high_water;
    let (input, cached, output) = (row.column_int(0), row.column_int(1), row.column_int(3));
    let written = (!row.is_null(2)).then(|| row.column_int(2));
    let at = (!row.is_null(4)).then(|| row.column_real(4) - REFERENCE_EPOCH);
    let quality = if input < 0 || cached < 0 || output < 0 || written.is_some_and(|n| n < 0) {
        1
    } else {
        row.column_text(5)
            .and_then(|s| QUALITIES.iter().position(|q| *q == s))
            .unwrap_or(1) as i64
    };
    Ok(expected.has_high_water != 0
        && (prior.input, prior.cached, prior.output) == (input, cached, output)
        && (prior.has_written != 0).then_some(prior.written) == written
        && (expected.has_at != 0).then_some(expected.at) == at
        && expected.quality == quality)
}

fn pragma(db: &CommitCache, sql: &'static CStr) -> Result<i64> {
    let query = Statement::new(db, sql)?;
    if !query.step()? {
        return Err(Failure::Step(db.db.error()).into());
    }
    Ok(query.column_int(0))
}

fn clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs_f64())
        .unwrap_or_else(|e| -e.duration().as_secs_f64())
}

const CODEX_EVENTS: &CStr = c"INSERT INTO usage_events (
    event_key, occurred_at, session_id, model, project_path,
    input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens,
    high_context_pricing, source_path, source_generation, source_position
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT DO UPDATE SET
    session_id = COALESCE(excluded.session_id, usage_events.session_id),
    model = COALESCE(excluded.model, usage_events.model),
    project_path = COALESCE(excluded.project_path, usage_events.project_path),
    cache_write_input_tokens = COALESCE(excluded.cache_write_input_tokens, usage_events.cache_write_input_tokens),
    high_context_pricing = COALESCE(
        excluded.high_context_pricing,
        usage_events.high_context_pricing
    )";

const CLAUDE_EVENTS: &CStr = c"INSERT INTO usage_events (
    event_key, occurred_at, session_id, model, project_path,
    input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens,
    high_context_pricing, source_path, source_generation, source_position
) SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13 WHERE NOT EXISTS (SELECT 1 FROM claude_message_exclusions WHERE event_key = ?1)
ON CONFLICT DO UPDATE SET
    input_tokens =
    MAX(usage_events.input_tokens - usage_events.cached_input_tokens - COALESCE(usage_events.cache_write_input_tokens, 0),
        excluded.input_tokens - excluded.cached_input_tokens - COALESCE(excluded.cache_write_input_tokens, 0))
    + MAX(usage_events.cached_input_tokens, excluded.cached_input_tokens)
    + MAX(COALESCE(usage_events.cache_write_input_tokens, 0), COALESCE(excluded.cache_write_input_tokens, 0)),
cached_input_tokens = MAX(usage_events.cached_input_tokens, excluded.cached_input_tokens),
output_tokens = MAX(usage_events.output_tokens, excluded.output_tokens),
occurred_at = MIN(usage_events.occurred_at, excluded.occurred_at),
    session_id = CASE WHEN usage_events.session_id = ?14 THEN COALESCE(excluded.session_id, usage_events.session_id) ELSE COALESCE(usage_events.session_id, excluded.session_id) END,
    model = COALESCE(excluded.model, usage_events.model),
    project_path = CASE WHEN usage_events.session_id = ?14 THEN COALESCE(excluded.project_path, usage_events.project_path) ELSE COALESCE(usage_events.project_path, excluded.project_path) END,
    cache_write_input_tokens = MAX(COALESCE(usage_events.cache_write_input_tokens, 0), COALESCE(excluded.cache_write_input_tokens, 0)),
    high_context_pricing = COALESCE(
        excluded.high_context_pricing,
        usage_events.high_context_pricing
    )";

const COUNTER: &CStr = c"INSERT INTO session_counters (
    session_id, input_tokens, cached_input_tokens, output_tokens,
    cache_write_input_tokens, last_observed_at, quality
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
ON CONFLICT(session_id) DO UPDATE SET
    input_tokens = excluded.input_tokens,
    cached_input_tokens = excluded.cached_input_tokens,
    output_tokens = excluded.output_tokens,
    cache_write_input_tokens = excluded.cache_write_input_tokens,
    last_observed_at = excluded.last_observed_at,
    quality = excluded.quality
WHERE session_counters.last_observed_at IS NULL
   OR excluded.last_observed_at > session_counters.last_observed_at
   OR (
        excluded.last_observed_at = session_counters.last_observed_at
        AND excluded.input_tokens >= session_counters.input_tokens
        AND excluded.cached_input_tokens >= session_counters.cached_input_tokens
        AND excluded.output_tokens >= session_counters.output_tokens
        AND (
            excluded.cache_write_input_tokens IS NULL
            OR session_counters.cache_write_input_tokens IS NULL
            OR excluded.cache_write_input_tokens >= session_counters.cache_write_input_tokens
        )
   )";

const CHECKPOINT: &CStr = c"INSERT INTO parsing_state (
    source_path, file_identity, generation, committed_offset, skipping_oversized_line,
    observed_size, modification_time_ns, content_fingerprint, has_pending_import,
    session_id, inherits_history, session_started_at,
    inherited_history_end_ordinal, history_replay_complete,
    model, project_path, parent_session_id, project_name,
    image_attachment_count, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
ON CONFLICT(source_path) DO UPDATE SET
    file_identity = excluded.file_identity,
    generation = excluded.generation,
    committed_offset = excluded.committed_offset,
    skipping_oversized_line = excluded.skipping_oversized_line,
    observed_size = excluded.observed_size,
    modification_time_ns = excluded.modification_time_ns,
    content_fingerprint = excluded.content_fingerprint,
    has_pending_import = excluded.has_pending_import,
    session_id = excluded.session_id,
    inherits_history = excluded.inherits_history,
    session_started_at = excluded.session_started_at,
    inherited_history_end_ordinal = excluded.inherited_history_end_ordinal,
    history_replay_complete = excluded.history_replay_complete,
    model = excluded.model,
    project_path = excluded.project_path,
    parent_session_id = excluded.parent_session_id,
    project_name = excluded.project_name,
    image_attachment_count = excluded.image_attachment_count,
    updated_at = excluded.updated_at";

const METADATA: &CStr = c"INSERT INTO session_metadata (
    session_id, parent_session_id, project_id, project_name,
    started_at, image_attachment_count, updated_at
) VALUES (?1, ?2, ?3, ?4, ?5,
    (SELECT COALESCE(MAX(image_attachment_count), 0)
     FROM parsing_state WHERE session_id = ?1), ?6)
ON CONFLICT(session_id) DO UPDATE SET
    parent_session_id = excluded.parent_session_id,
    project_id = excluded.project_id,
    project_name = excluded.project_name,
    started_at = COALESCE(session_metadata.started_at, excluded.started_at),
    image_attachment_count = excluded.image_attachment_count,
    updated_at = excluded.updated_at";

impl Checkpoint {
    fn store(&self, db: &CommitCache, arena: &[u8]) -> Result<()> {
        let w = Statement::new(db, CHECKPOINT)?;
        w.text(1, self.source, arena)?;
        w.text(2, self.file_id, arena)?;
        w.int(3, self.generation);
        w.int(4, self.offset);
        w.int(5, self.skipping.into());
        w.int(6, self.size);
        w.int(7, self.modified);
        w.text(8, self.fingerprint, arena)?;
        w.int(9, self.pending.into());
        w.text(10, self.session, arena)?;
        w.int(11, self.inherits.into());
        w.maybe_real(12, self.has_started, self.started);
        if self.has_ordinal != 0 {
            w.int(13, self.ordinal)
        } else {
            w.null(13)
        }
        w.int(14, self.replay.into());
        w.text(15, self.model, arena)?;
        w.text(16, self.project, arena)?;
        w.text(17, self.parent, arena)?;
        w.text(18, self.project_name, arena)?;
        w.int(19, self.images);
        w.real(20, clock());
        w.finish()?;
        if self.pending == 0 && self.offset >= self.size {
            let clear = Statement::new(
                db,
                c"DELETE FROM analytics_backfill_sources WHERE source_path = ?1",
            )?;
            clear.text(1, self.source, arena)?;
            clear.finish()?;
        }
        if self.session.length >= 0 {
            let metadata = Statement::new(db, METADATA)?;
            metadata.text(1, self.session, arena)?;
            metadata.text(2, self.parent, arena)?;
            metadata.text(3, self.project, arena)?;
            metadata.text(4, self.project_name, arena)?;
            metadata.maybe_real(5, self.has_started, self.started);
            metadata.real(6, clock());
            metadata.finish()?;
        }
        Ok(())
    }
}

type EventWriter = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i64;

impl Request {
    fn check_revision(&self, db: &CommitCache, arena: &[u8]) -> Result<()> {
        if self.has_epoch != 0 {
            let q = Statement::new(
                db,
                c"SELECT value FROM app_metadata WHERE key = 'data_epoch'",
            )?;
            let epoch = if q.step()? { stored_epoch(&q, 0) } else { 0 };
            if epoch != self.epoch {
                return Err(Error::Stale);
            }
        }
        if self.has_expected != 0
            && self.checkpoint.session.length >= 0
            && !expected_counter(db, self.checkpoint.session, arena, &self.expected)?
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn counter(&self, db: &CommitCache, arena: &[u8], changes: i64) -> Result<()> {
        if self.has_counter == 0 {
            return Ok(());
        }
        let state = &self.counter;
        if state.quality == 1 && (self.checkpoint.session.length < 0 || state.has_high_water == 0) {
            let q = Statement::new(
                db,
                c"INSERT OR IGNORE INTO app_metadata(key,value) VALUES (?1,'1')",
            )?;
            let mut key = b"partial_source_quality:".to_vec();
            key.extend_from_slice(self.checkpoint.source.value(arena)?.ok_or(Error::Invalid)?);
            q.bind_bytes(1, Some(&key))?;
            q.finish()?;
        }
        if (self.has_events != 0 && changes == 0)
            || self.checkpoint.session.length < 0
            || state.has_high_water == 0
        {
            return Ok(());
        }
        let q = Statement::new(db, COUNTER)?;
        let u = state.high_water;
        q.text(1, self.checkpoint.session, arena)?;
        q.int(2, u.input);
        q.int(3, u.cached);
        q.int(4, u.output);
        if u.has_written != 0 {
            q.int(5, u.written)
        } else {
            q.null(5)
        }
        q.maybe_real(6, u8::from(state.has_at != 0), state.at);
        let quality = usize::try_from(state.quality)
            .ok()
            .and_then(|i| QUALITIES.get(i))
            .ok_or(Error::Invalid)?;
        q.bind_bytes(7, Some(quality))?;
        q.finish()
    }

    fn apply(
        &self,
        db: &CommitCache,
        arena: &[u8],
        evidence: &[Evidence],
        excluded: &[Text],
        context: *mut c_void,
        writer: EventWriter,
    ) -> Result<()> {
        self.check_revision(db, arena)?;
        if !evidence.is_empty() {
            let q=Statement::new(db,c"INSERT OR IGNORE INTO partial_evidence(source,position,observed_at) VALUES (?1,?2,?3)")?;
            for e in evidence {
                q.reset();
                q.text(1, e.source, arena)?;
                q.int(2, e.position);
                q.real(3, e.observed_at);
                q.finish()?;
            }
        }
        if self.has_events != 0 || !excluded.is_empty() || !evidence.is_empty() {
            let count = pragma(db, c"PRAGMA page_count")?;
            let size = pragma(db, c"PRAGMA page_size")?;
            if count.checked_mul(size).ok_or(Error::SizeOverflow)? >= self.byte_limit {
                return Err(Error::Limit);
            }
        }
        let merge = self.merges_messages != 0;
        if merge {
            db.db.execute(CREATE_MESSAGE_EXCLUSIONS)?;
            if !excluded.is_empty() {
                let insert = Statement::new(
                    db,
                    c"INSERT OR IGNORE INTO claude_message_exclusions(event_key) VALUES (?1)",
                )?;
                let remove = Statement::new(db, c"DELETE FROM usage_events WHERE event_key = ?1")?;
                for key in excluded {
                    for q in [&insert, &remove] {
                        q.reset();
                        q.text(1, *key, arena)?;
                        q.finish()?;
                    }
                }
            }
        }
        let insert = Statement::new(db, if merge { CLAUDE_EVENTS } else { CODEX_EVENTS })?;
        // SAFETY: the synchronous host writer receives our live prepared statement
        // on this transaction, and retains neither the context nor the statement.
        let changes = unsafe { writer(context, insert.ptr) };
        if changes < 0 {
            return Err(Error::Callback);
        }
        self.counter(db, arena, changes)?;
        self.checkpoint.store(db, arena)
    }
}
unsafe fn borrowed<'a, T>(p: *const T, n: usize) -> Option<&'a [T]> {
    if n == 0 {
        return Some(&[]);
    }
    if p.is_null() || n > isize::MAX as usize / size_of::<T>() {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(p, n) })
}

fn stored_epoch(query: &Statement<'_>, column: i32) -> i64 {
    query
        .column_text(column)
        .and_then(|s| str::from_utf8(s).ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// Read both values in the collector's deferred transaction. An absent row,
/// a NULL value and a malformed number retain the original defaults. Swift parses
/// the cutoff so restored timestamps retain its exact TimeInterval grammar.
///
/// # Safety
/// The caller exclusively owns the live connection and provides
/// a writable epoch. Callbacks may only borrow the bytes for the duration of the
/// call and must not reenter the connection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_import_policy(
    db: *mut c_void,
    epoch: *mut i64,
    context: *mut c_void,
    cutoff: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize)>,
    report: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
) -> i32 {
    let (Some(epoch), Some(cutoff), Some(report)) = (unsafe { epoch.as_mut() }, cutoff, report)
    else {
        return 7;
    };
    if db.is_null() {
        return 7;
    }
    // Prepare fresh statements: SQLite authorizers and connection limits may
    // change between reads, and a schema probe could consume a pending interrupt.
    let connection = CommitCache::new(db);
    let read = || -> Result<()> {
        {
            let q = Statement::new(
                &connection,
                c"SELECT value FROM app_metadata WHERE key = 'import_cutoff'",
            )?;
            if q.step()?
                && let Some(value) = q.column_text(0)
            {
                unsafe { cutoff(context, value.as_ptr(), value.len()) };
            }
        }
        let q = Statement::new(
            &connection,
            c"SELECT value FROM app_metadata WHERE key = 'data_epoch'",
        )?;
        *epoch = if q.step()? { stored_epoch(&q, 0) } else { 0 };
        Ok(())
    };
    match connection.db.transaction(c"BEGIN DEFERRED", read) {
        Ok(()) => 0,
        Err(Error::Sql(Failure::Statement(message))) => {
            unsafe { report(context, message.as_ptr()) };
            1
        }
        Err(Error::Sql(Failure::Step(message))) => {
            unsafe { report(context, message.as_ptr()) };
            2
        }
        Err(_) => 7,
    }
}

/// Stage the reset and subsequent batches in the caller's single write transaction.
/// Normal caches always start their own transaction, even if a caller has an open one.
///
/// # Safety
/// The dedicated writer owns a live connection and a fresh, writable cache slot.
/// Roll back on any failure and dispose of the cache before closing the writer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_stage_usage_rebuild(
    db: *mut c_void,
    slot: *mut *mut CommitCache,
    context: *mut c_void,
    report: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
) -> i32 {
    let (Some(slot), Some(report)) = (unsafe { slot.as_mut() }, report) else {
        return 7;
    };
    if db.is_null() || !slot.is_null() || unsafe { sqlite3_get_autocommit(db) } != 0 {
        return 7;
    }
    let mut cache = CommitCache::new(db);
    if let Err(Failure::Statement(message) | Failure::Step(message) | Failure::Migration(message)) =
        cache
            .db
            .advance_epoch()
            .and_then(|()| cache.db.clear_derived_rows())
    {
        unsafe { report(context, message.as_ptr()) };
        return 1;
    }
    cache.rebuilding = true;
    *slot = Box::into_raw(Box::new(cache));
    0
}

/// # Safety
/// Database and request must be live for this entire synchronous operation. Arrays
/// must contain the specified number of initialized values and input bytes. The
/// caller exclusively owns the SQLite connection; callback pointers are borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_commit_usage_source(
    db: *mut c_void,
    slot: *mut *mut CommitCache,
    request: *const Request,
    text: *const u8,
    text_size: usize,
    evidence: *const Evidence,
    evidence_count: usize,
    excluded: *const Text,
    excluded_count: usize,
    context: *mut c_void,
    writer: Option<EventWriter>,
    report: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
) -> i32 {
    let (Some(request), Some(writer), Some(report)) = (unsafe { request.as_ref() }, writer, report)
    else {
        return 7;
    };
    let (Some(arena), Some(evidence), Some(excluded)) = (
        unsafe { borrowed(text, text_size) },
        unsafe { borrowed(evidence, evidence_count) },
        unsafe { borrowed(excluded, excluded_count) },
    ) else {
        return 7;
    };
    if db.is_null() {
        return 7;
    }
    let Some(slot) = (unsafe { slot.as_mut() }) else {
        return 7;
    };
    if slot.is_null() {
        *slot = Box::into_raw(Box::new(CommitCache::new(db)));
    }
    let cache = unsafe { &**slot };
    if cache.db.0 != db {
        return 7;
    }
    let apply = || {
        cache.refresh();
        request.apply(cache, arena, evidence, excluded, context, writer)
    };
    let result = if cache.rebuilding {
        // SQLite can roll back the entire transaction on an I/O or disk-full error.
        // Never publish the next batch independently after such an abort.
        if unsafe { sqlite3_get_autocommit(db) } != 0 {
            return 7;
        }
        apply()
    } else {
        cache.db.immediate(apply)
    };
    match result {
        Ok(()) => 0,
        Err(Error::Sql(Failure::Statement(message) | Failure::Migration(message))) => {
            unsafe { report(context, message.as_ptr()) };
            1
        }
        Err(Error::Sql(Failure::Step(message))) => {
            unsafe { report(context, message.as_ptr()) };
            2
        }
        Err(Error::Stale) => 3,
        Err(Error::Limit) => 4,
        Err(Error::SizeOverflow) => 5,
        Err(Error::BadText) => 6,
        Err(Error::Invalid) => 7,
        Err(Error::Callback) => 8,
    }
}

/// # Safety
/// Release a slot previously initialized by cr_commit_usage_source, after all
/// transactions have finished and before closing its SQLite connection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_dispose_source_commit_cache(slot: *mut *mut CommitCache) {
    if let Some(slot) = unsafe { slot.as_mut() }
        && !slot.is_null()
    {
        drop(unsafe { Box::from_raw(std::mem::replace(slot, ptr::null_mut())) });
    }
}
