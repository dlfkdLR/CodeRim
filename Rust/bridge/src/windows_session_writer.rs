//! Persist session history and repair marks using borrowed SQLite statements.
//! Statement preparation, transaction lifetime and exception construction stay
//! with the same Microsoft.Data.Sqlite connection that owns the import.
use super::windows_sqlite_api::{Api, Statement};
use std::{
    ptr, slice,
    time::{Duration, Instant},
};
#[path = "windows_event_writer.rs"]
mod event;

const SQLITE_OK: i32 = 0;
const SQLITE_BUSY: i32 = 5;
const SQLITE_LOCKED: i32 = 6;
const SQLITE_NOMEM: i32 = 7;
const SQLITE_TOOBIG: i32 = 18;
const SQLITE_MISUSE: i32 = 21;
const SQLITE_ROW: i32 = 100;
const SQLITE_DONE: i32 = 101;
const SQLITE_LOCKED_SHAREDCACHE: i32 = SQLITE_LOCKED | (1 << 8);

const LINK: i32 = 0;
const METADATA: i32 = 1;
const ATTACHMENT: i32 = 2;
const REPAIR: i32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    units: *const u16,
    count: usize,
}

#[repr(C)]
pub struct Row {
    kind: i32,
    id: Text,
    value: Text,
    time_ticks: i64,
    project_ticks_or_count: i64,
}

pub struct Writer {
    api: Api,
    provider: Vec<u8>,
    encoded: Vec<u8>,
}

impl Text {
    fn validate(self) -> Result<(), i32> {
        if self.units.is_null() && self.count != 0 {
            return Err(SQLITE_MISUSE);
        }
        if self.count > i32::MAX as usize {
            return Err(SQLITE_TOOBIG);
        }
        if self.count != 0
            && (!self.units.is_aligned()
                || self
                    .units
                    .addr()
                    .checked_add(self.count * size_of::<u16>())
                    .is_none())
        {
            return Err(SQLITE_MISUSE);
        }
        Ok(())
    }
}

fn encode(text: Text, buffer: &mut Vec<u8>) -> Result<(), i32> {
    buffer.clear();
    if text.count == 0 {
        return Ok(());
    }
    // SAFETY: a nonempty text parameter is pinned for this call by the managed host.
    let units = unsafe { slice::from_raw_parts(text.units, text.count) };
    buffer.try_reserve(units.len()).map_err(|_| SQLITE_NOMEM)?;
    if units.iter().all(|&u| u < 128) {
        buffer.extend(units.iter().map(|&u| u as u8));
    } else {
        for ch in char::decode_utf16(units.iter().copied()) {
            let mut bytes = [0; 4];
            let part = ch
                .unwrap_or(char::REPLACEMENT_CHARACTER)
                .encode_utf8(&mut bytes);
            if buffer.len() > i32::MAX as usize - part.len() {
                return Err(SQLITE_TOOBIG);
            }
            buffer.try_reserve(part.len()).map_err(|_| SQLITE_NOMEM)?;
            buffer.extend_from_slice(part.as_bytes());
        }
    }
    Ok(())
}

fn check(rc: i32) -> Result<(), i32> {
    if rc == SQLITE_OK { Ok(()) } else { Err(rc) }
}

fn unix_milliseconds(utc_ticks: i64) -> i64 {
    utc_ticks / 10_000 - 62_135_596_800_000
}

impl Writer {
    fn bind_bytes(&self, stmt: Statement, index: i32, bytes: &[u8]) -> Result<(), i32> {
        let address = if bytes.is_empty() {
            c"".as_ptr().cast()
        } else {
            bytes.as_ptr()
        };
        // SQLITE_TRANSIENT makes SQLite copy the exact byte span before returning.
        check(unsafe { (self.api.text)(stmt, index, address, bytes.len() as i32, -1) })
    }
    fn text(&mut self, stmt: Statement, index: i32, text: Text) -> Result<(), i32> {
        if text.units.is_null() {
            return check(unsafe { (self.api.null)(stmt, index) });
        }
        encode(text, &mut self.encoded)?;
        self.bind_bytes(stmt, index, &self.encoded)
    }
    fn date(&self, stmt: Statement, index: i32, ticks: i64) -> Result<(), i32> {
        if ticks < 0 {
            return check(unsafe { (self.api.null)(stmt, index) });
        }
        let milliseconds = unix_milliseconds(ticks);
        check(unsafe { (self.api.integer)(stmt, index, milliseconds) })
    }
    fn execute(&mut self, stmt: Statement, row: &Row, timeout_ms: i64) -> Result<(), i32> {
        self.bind_bytes(stmt, 1, &self.provider)?;
        self.text(stmt, 2, row.id)?;
        match row.kind {
            LINK => self.text(stmt, 3, row.value)?,
            REPAIR => self.date(stmt, 3, row.time_ticks)?,
            METADATA => {
                self.date(stmt, 3, row.time_ticks)?;
                self.text(stmt, 4, row.value)?;
                self.date(stmt, 5, row.project_ticks_or_count)?;
            }
            ATTACHMENT => {
                self.text(stmt, 3, row.value)?;
                self.date(stmt, 4, row.time_ticks)?;
                check(unsafe { (self.api.integer)(stmt, 5, row.project_ticks_or_count) })?;
            }
            _ => return Err(SQLITE_MISUSE),
        }
        let rc = self.first_step(stmt, timeout_ms)?;
        self.finish(stmt, rc)
    }

    fn first_step(&self, stmt: Statement, timeout_ms: i64) -> Result<i32, i32> {
        // Microsoft.Data.Sqlite starts a new retry budget for the first step of
        // each statement, independent of the time spent preparing it.
        let start = Instant::now();
        loop {
            let rc = unsafe { (self.api.step)(stmt) };
            if !matches!(rc, SQLITE_BUSY | SQLITE_LOCKED | SQLITE_LOCKED_SHAREDCACHE) {
                return Ok(rc);
            }
            if timeout_ms >= 0 && start.elapsed().as_millis() >= timeout_ms as u128 {
                return Err(rc);
            }
            unsafe { (self.api.reset)(stmt) };
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn finish(&self, stmt: Statement, mut rc: i32) -> Result<(), i32> {
        // PRAGMA count_changes can yield a result before completion.
        while rc == SQLITE_ROW {
            rc = unsafe { (self.api.step)(stmt) };
        }
        if rc != SQLITE_DONE {
            return Err(rc);
        }
        check(unsafe { (self.api.reset)(stmt) })?;
        check(unsafe { (self.api.clear)(stmt) })
    }
}

/// # Safety
/// The two addresses must be SQLitePCL's original sqlite3_libversion/sourceid results.
/// Non-null provider text must refer to count initialized UTF-16 units for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_open_windows_session_writer(
    version: *const u8,
    source: *const u8,
    provider: Text,
) -> *mut Writer {
    let Some(api) = Api::acquire(version, source) else {
        return ptr::null_mut();
    };
    if provider.units.is_null() || provider.validate().is_err() {
        return ptr::null_mut();
    }
    let mut text = Vec::new();
    if encode(provider, &mut text).is_err() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(Writer {
        api,
        provider: text,
        encoded: Vec::new(),
    }))
}

/// # Safety
/// The writer is live and exclusive. The statement was prepared on this SQLitePCL
/// provider with the SQL and positional bindings for kind. Strings remain pinned for
/// the call. On failure the caller captures the connection error before finalization.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_write_windows_session_row(
    writer: *mut Writer,
    stmt: Statement,
    row: *const Row,
    timeout_ms: i64,
) -> i32 {
    if writer.is_null() || stmt.is_null() || row.is_null() {
        return SQLITE_MISUSE;
    }
    // Validate both spans and the statement kind before binding any value.
    let row = unsafe { &*row };
    if !matches!(row.kind, LINK | METADATA | ATTACHMENT | REPAIR) {
        return SQLITE_MISUSE;
    }
    if let Err(error) = row.id.validate().and_then(|()| row.value.validate()) {
        return error;
    }
    unsafe { &mut *writer }
        .execute(stmt, row, timeout_ms)
        .err()
        .unwrap_or(SQLITE_OK)
}

/// # Safety
/// Free a writer returned by cr_open_windows_session_writer once, after its last call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_close_windows_session_writer(writer: *mut Writer) {
    if !writer.is_null() {
        drop(unsafe { Box::from_raw(writer) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_dotnet_text_without_terminating_at_nul() {
        let units = [65, 0, 0xD83D, 0xDE00, 0xD800, 66, 0xDFFF];
        let text = Text {
            units: units.as_ptr(),
            count: units.len(),
        };
        let mut buffer = Vec::new();
        text.validate().unwrap();
        encode(text, &mut buffer).unwrap();
        assert_eq!(buffer, "A\0😀�B�".as_bytes());
        for units in [ptr::null(), units.as_ptr()] {
            let empty = Text { units, count: 0 };
            empty.validate().unwrap();
            encode(empty, &mut buffer).unwrap();
            assert!(buffer.is_empty());
        }
        assert_eq!(
            Text {
                units: ptr::null(),
                count: 1
            }
            .validate(),
            Err(SQLITE_MISUSE)
        );
        assert_eq!(
            Text {
                units: units.as_ptr(),
                count: i32::MAX as usize + 1
            }
            .validate(),
            Err(SQLITE_TOOBIG)
        );
    }

    #[test]
    fn utc_tick_conversion_floors_on_both_sides_of_the_unix_epoch() {
        const EPOCH: i64 = 621_355_968_000_000_000;
        assert_eq!(unix_milliseconds(0), -62_135_596_800_000);
        assert_eq!(unix_milliseconds(EPOCH - 1), -1);
        assert_eq!(unix_milliseconds(EPOCH), 0);
        assert_eq!(unix_milliseconds(EPOCH + 9_999), 0);
        assert_eq!(
            unix_milliseconds(3_155_378_975_999_999_999),
            253_402_300_799_999
        );
    }
}
