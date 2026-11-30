//! Transactionally read the menu and Usage screen totals on the actor's SQLite connection.
use super::RawUsage;
use super::apple_sqlite::{self as sql, SQLITE_DONE, SQLITE_NULL, SQLITE_ROW};
use super::sqlite_periods::{ResultTotals, cr_read_apple_periods};
use super::sqlite_quality::{Schema, cr_snapshot_quality};
use super::sqlite_transaction::{Connection, Failure};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

#[link(name = "sqlite3")]
unsafe extern "C" {
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        out: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_expired(stmt: *mut c_void) -> c_int;
    fn sqlite3_bind_double(stmt: *mut c_void, index: c_int, value: f64) -> c_int;
    fn sqlite3_total_changes64(db: *mut c_void) -> i64;
}

#[repr(C)]
pub struct Dates {
    today: f64,
    week: f64,
    month: f64,
    end: f64,
    since: f64,
    // Foundation Date equality and ordering use reference seconds. Adding the
    // Unix epoch offset can round away a representable reference-date fraction.
    today_ref: f64,
    week_ref: f64,
    month_ref: f64,
    now_ref: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Snapshot {
    today: RawUsage,
    week: RawUsage,
    month: RawUsage,
    all_time: RawUsage,
    updated: f64,
    has_updated: u8,
    partial: u8,
    history_incomplete: u8,
}
struct Cached {
    revision: [i64; 2],
    boundaries: [f64; 3],
    as_of: f64,
    next: Option<f64>,
    value: Snapshot,
}
pub struct Reader {
    db: Connection,
    revision: Option<Statement>,
    quality: Schema,
    cached: Option<Cached>,
}
struct Statement(*mut c_void);
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.0) };
    }
}
impl Statement {
    fn prepare(db: &Connection, query: &CStr, parameters: &[f64]) -> Result<Self, Failure> {
        let mut stmt = ptr::null_mut();
        if unsafe { sqlite3_prepare_v2(db.0, query.as_ptr(), -1, &mut stmt, ptr::null_mut()) } != 0
            || stmt.is_null()
        {
            return Err(Failure::Statement(db.error()));
        }
        let result = Self(stmt);
        for (i, &v) in parameters.iter().enumerate() {
            unsafe { sqlite3_bind_double(stmt, i as c_int + 1, v) };
        }
        Ok(result)
    }
    fn row(&self, db: &Connection) -> Result<bool, Failure> {
        match unsafe { sql::sqlite3_step(self.0) } {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            _ => Err(Failure::Step(db.error())),
        }
    }
}
fn bound(db: &Connection, query: &CStr, now: f64) -> Result<Option<f64>, Failure> {
    let stmt = Statement::prepare(db, query, &[now])?;
    if !stmt.row(db)? {
        return Err(Failure::Step(db.error()));
    }
    Ok(
        (unsafe { sql::sqlite3_column_type(stmt.0, 0) } != SQLITE_NULL)
            .then(|| unsafe { sql::sqlite3_column_double(stmt.0, 0) }),
    )
}

const ALL: &CStr = c"SELECT input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens FROM usage_events WHERE occurred_at <= ?1";
const PERIOD: &CStr = c"SELECT input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens FROM usage_events WHERE occurred_at >= ?1 AND occurred_at <= ?2";
const ZERO: RawUsage = RawUsage {
    input: 0,
    cached: 0,
    output: 0,
    written: 0,
    has_written: 1,
};
fn sum(db: &Connection, start: Option<f64>, end: f64) -> Result<RawUsage, Failure> {
    let stmt = if let Some(start) = start {
        Statement::prepare(db, PERIOD, &[start, end])?
    } else {
        Statement::prepare(db, ALL, &[end])?
    };
    let mut total = ZERO;
    let add = |left: i64, right: i64| {
        left.checked_add(right)
            .ok_or_else(|| Failure::Step(c"token aggregate exceeds the supported range".into()))
    };
    while stmt.row(db)? {
        let value = |i| unsafe { sql::sqlite3_column_int64(stmt.0, i) };
        total.input = add(total.input, value(0))?;
        total.cached = add(total.cached, value(1))?;
        total.output = add(total.output, value(3))?;
        if total.has_written != 0 && unsafe { sql::sqlite3_column_type(stmt.0, 2) } != SQLITE_NULL {
            total.written = add(total.written, value(2))?;
        } else {
            total.has_written = 0;
            total.written = 0;
        }
    }
    Ok(total)
}
fn totals(db: &Connection, d: &Dates) -> Result<ResultTotals, Failure> {
    let starts = [d.today, d.week, d.month];
    if starts.iter().all(|v| v.is_finite()) {
        let s = Statement::prepare(
            db,
            c"SELECT 1 FROM usage_events WHERE occurred_at >= ?1 AND occurred_at <= ?2 LIMIT 1",
            &[d.today.min(d.week).min(d.month), d.end],
        )?;
        let has = s.row(db)?;
        drop(s);
        if !has {
            return Ok(ResultTotals {
                status: 0,
                today: ZERO,
                week: ZERO,
                month: ZERO,
                all_time: sum(db, None, d.end)?,
            });
        }
    }
    let query = c"SELECT input_tokens, cached_input_tokens, cache_write_input_tokens, output_tokens, occurred_at FROM usage_events WHERE occurred_at <= ?1";
    let q = Statement::prepare(db, query, &[d.end])?;
    let value = unsafe { cr_read_apple_periods(q.0, d.today, d.week, d.month) };
    match value.status {
        0 => Ok(value),
        1 => {
            drop(q);
            Ok(ResultTotals {
                status: 0,
                today: sum(db, Some(d.today), d.end)?,
                week: sum(db, Some(d.week), d.end)?,
                month: sum(db, Some(d.month), d.end)?,
                all_time: sum(db, None, d.end)?,
            })
        }
        _ => Err(Failure::Step(db.error())),
    }
}
type Fallback = unsafe extern "C" fn(*mut c_void) -> i32;
type Report = unsafe extern "C" fn(*mut c_void, *const c_char);
enum Error {
    Sql(Failure),
    Callback,
}
impl From<Failure> for Error {
    fn from(f: Failure) -> Self {
        Self::Sql(f)
    }
}

impl Reader {
    // Reset the pragma before COMMIT. data_version observes other writers and
    // total_changes64 includes mutations on this connection.
    fn revision(&mut self) -> Result<[i64; 2], Failure> {
        let stmt = match self.revision.take() {
            Some(s) if unsafe { sqlite3_expired(s.0) } == 0 => s,
            _ => Statement::prepare(&self.db, c"PRAGMA data_version", &[])?,
        };
        if !stmt.row(&self.db)? {
            return Err(Failure::Step(self.db.error()));
        }
        let value = unsafe {
            [
                sqlite3_total_changes64(self.db.0),
                sql::sqlite3_column_int64(stmt.0, 0),
            ]
        };
        if unsafe { sql::sqlite3_reset(stmt.0) } == 0 {
            self.revision = Some(stmt);
        }
        Ok(value)
    }

    fn read(&mut self, d: &Dates, ctx: *mut c_void, fallback: Fallback) -> Result<Snapshot, Error> {
        // A failed BEGIN may belong to an existing caller transaction. Only roll
        // back after our BEGIN succeeds, and publish the cache after COMMIT.
        self.db.execute(c"BEGIN DEFERRED")?;
        let result = (|| {
            let revision = self.revision()?;
            let boundaries = [d.today_ref, d.week_ref, d.month_ref];
            if let Some(cache) = &self.cached
                && cache.revision == revision
                && cache.boundaries == boundaries
                && d.now_ref >= cache.as_of
                && cache.next.is_none_or(|next| d.end < next)
            {
                self.db.execute(c"COMMIT")?;
                return Ok(cache.value);
            }
            let sums = totals(&self.db, d)?;
            let updated = bound(
                &self.db,
                c"SELECT MAX(occurred_at) FROM usage_events WHERE occurred_at <= ?1",
                d.end,
            )?;
            let flags = if updated.is_some() {
                match unsafe { cr_snapshot_quality(self.db.0, d.since, &mut self.quality) } {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    -1 => match unsafe { fallback(ctx) } {
                        bits @ 0..=3 => bits,
                        _ => return Err(Error::Callback),
                    },
                    -2 => return Err(Failure::Statement(self.db.error()).into()),
                    _ => return Err(Failure::Step(self.db.error()).into()),
                }
            } else {
                0
            };
            let value = Snapshot {
                today: sums.today,
                week: sums.week,
                month: sums.month,
                all_time: sums.all_time,
                updated: updated.unwrap_or_default(),
                has_updated: updated.is_some() as u8,
                partial: (flags >> 1) as u8,
                history_incomplete: (flags & 1) as u8,
            };
            let next = bound(
                &self.db,
                c"SELECT MIN(occurred_at) FROM usage_events WHERE occurred_at > ?1",
                d.end,
            )?;
            self.db.execute(c"COMMIT")?;
            self.cached = Some(Cached {
                revision,
                boundaries,
                as_of: d.now_ref,
                next,
                value,
            });
            Ok(value)
        })();
        if result.is_err() {
            let _ = self.db.execute(c"ROLLBACK");
        }
        result
    }
}

/// # Safety
/// The actor lends its exclusive live db, per-connection reader slot and valid output.
/// Both synchronous callbacks and their context must remain valid until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_read_usage_snapshot(
    db: *mut c_void,
    slot: *mut *mut Reader,
    dates: *const Dates,
    out: *mut Snapshot,
    ctx: *mut c_void,
    fallback: Option<Fallback>,
    report: Option<Report>,
) -> i32 {
    let (Some(slot), Some(d), Some(out), Some(fallback), Some(report)) = (
        unsafe { slot.as_mut() },
        unsafe { dates.as_ref() },
        unsafe { out.as_mut() },
        fallback,
        report,
    ) else {
        return 1;
    };
    if db.is_null() {
        return 1;
    }
    if slot.is_null() {
        *slot = Box::into_raw(Box::new(Reader {
            db: Connection(db),
            revision: None,
            quality: Schema::default(),
            cached: None,
        }));
    }
    let reader = unsafe { &mut **slot };
    if reader.db.0 != db {
        return 1;
    }
    match reader.read(d, ctx, fallback) {
        Ok(v) => {
            *out = v;
            0
        }
        Err(Error::Callback) => 3,
        Err(Error::Sql(failure)) => {
            let (code, message) = match failure {
                Failure::Statement(m) | Failure::Migration(m) => (1, m),
                Failure::Step(m) => (2, m),
            };
            unsafe { report(ctx, message.as_ptr()) };
            code
        }
    }
}
/// # Safety
/// Dispose this reader before closing its database connection and after its final borrow.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_dispose_usage_reader(slot: *mut *mut Reader) {
    if let Some(slot) = unsafe { slot.as_mut() }
        && !slot.is_null()
    {
        unsafe { drop(Box::from_raw(*slot)) };
        *slot = ptr::null_mut();
    }
}
