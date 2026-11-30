//! File-local attribution for the Usage settings Claude activity charts.
use super::activity_fields::find_field;
use super::codex_activity_session::{ordinary_minute, value};
use memchr::memmem;
use std::{borrow::Cow, collections::HashMap, ffi::c_void, slice};

const MESSAGES: u8 = 0;
const MODELS: u8 = 3;
const SPEEDS: u8 = 5;
type Day = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> f64;
type Tools = unsafe extern "C" fn(*mut c_void, f64);
type Emit = unsafe extern "C" fn(*mut c_void, u8, f64, *const u8, usize, i64);
type ValidModel = unsafe extern "C" fn(*const u8, usize) -> bool;
type Equal = unsafe extern "C" fn(*const u8, usize, *const u8, usize) -> bool;

#[derive(Clone, Default)]
pub struct Session {
    last_minute: Option<([u8; 16], f64)>,
    last_model: Vec<u8>,
    last_message: Option<Vec<u8>>,
    pending: Vec<(f64, i64)>,
    day_slots: HashMap<u64, usize>,
}

struct Host {
    context: *mut c_void,
    day: Day,
    tools: Tools,
    emit: Emit,
    valid_model: ValidModel,
    equal: Equal,
}

fn string<'a>(line: &'a [u8], marker: &[u8]) -> Option<Cow<'a, [u8]>> {
    value(line, &find_field(line, marker, 0, true), marker)
}

impl Session {
    fn read_day(&mut self, stamp: &[u8], host: &Host) -> f64 {
        let key = ordinary_minute(stamp);
        if let Some((_, day)) = self.last_minute.filter(|(old, _)| Some(*old) == key) {
            return day;
        }
        // SAFETY: the caller lends this resolver for each borrowed timestamp.
        let day = unsafe { (host.day)(host.context, stamp.as_ptr(), stamp.len()) };
        self.last_minute = key.map(|k| (k, day));
        day
    }

    fn send(&mut self, day: f64) {
        // Preserve the first occurrence of each day. No public count changes until an answer or finish.
        let key = if day == 0.0 { 0 } else { day.to_bits() };
        let slot = self.day_slots.entry(key).or_insert_with(|| {
            self.pending.push((day, 0));
            self.pending.len() - 1
        });
        self.pending[*slot].1 += 1;
    }

    fn flush(&mut self, context: *mut c_void, emit: Emit) {
        let model = if self.last_model.is_empty() {
            b"Unknown".as_slice()
        } else {
            &self.last_model
        };
        for (day, count) in self.pending.drain(..) {
            // SAFETY: model is borrowed during this synchronous callback only.
            unsafe { emit(context, MESSAGES, day, model.as_ptr(), model.len(), count) };
        }
        self.day_slots.clear();
    }

    fn consume(&mut self, line: &[u8], host: &Host) {
        let contains = |marker: &[u8]| memmem::find(line, marker).is_some();
        let assistant = contains(br#""type":"assistant""#);
        if !assistant && !contains(br#""type":"user""#) {
            return;
        }
        let Some(stamp) = string(line, br#""timestamp":""#) else {
            return;
        };
        let day = self.read_day(&stamp, host);
        if !day.is_finite() {
            return;
        }
        let sidechain = contains(br#""isSidechain":true"#);
        if !assistant {
            if !sidechain && !contains(br#""tool_result""#) && !contains(br#""isMeta":true"#) {
                self.send(day);
            }
            return;
        }
        if contains(br#""type":"tool_use""#) {
            // Tool counts precede parent-only attribution, including for a subagent record.
            unsafe { (host.tools)(host.context, day) };
        }
        if sidechain {
            return;
        }
        let Some(model) = string(line, br#""model":""#) else {
            return;
        };
        if model.is_empty()
            || if model.is_ascii() {
                model[0] == b'<'
            } else {
                // The host applies Swift Character prefix and UTF-8 replacement semantics.
                !unsafe { (host.valid_model)(model.as_ptr(), model.len()) }
            }
        {
            return;
        }
        if self.last_model != model.as_ref() {
            self.last_model.clear();
            self.last_model.extend_from_slice(&model);
        }
        if !self.pending.is_empty() {
            self.flush(host.context, host.emit);
        }
        let message = string(line, br#""id":"msg_"#);
        if let (Some(next), Some(last)) = (message.as_deref(), self.last_message.as_deref())
            && (next == last
                || (!(next.is_ascii() && last.is_ascii())
                    && unsafe {
                        (host.equal)(next.as_ptr(), next.len(), last.as_ptr(), last.len())
                    }))
        {
            return;
        }
        if let Some(message) = message {
            let last = self.last_message.get_or_insert_with(Vec::new);
            last.clear();
            last.extend_from_slice(&message);
        } else {
            self.last_message = None;
        }
        unsafe { (host.emit)(host.context, MODELS, day, model.as_ptr(), model.len(), 1) };
        if let Some(speed) = string(line, br#""speed":""#) {
            unsafe { (host.emit)(host.context, SPEEDS, day, speed.as_ptr(), speed.len(), 1) };
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_claude_activity_file_new() -> *mut Session {
    Box::into_raw(Box::default())
}

/// # Safety
/// The caller lends a live immutable session and owns its independent copy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_activity_file_copy(session: &Session) -> *mut Session {
    Box::into_raw(Box::new(session.clone()))
}

/// # Safety
/// Release a pointer returned by new or copy exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_activity_file_free(session: *mut Session) {
    if !session.is_null() {
        drop(unsafe { Box::from_raw(session) });
    }
}

/// # Safety
/// Session is exclusively borrowed, input is readable for length bytes and callbacks
/// are synchronous. The host keeps its context live and does not re-enter this session.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_activity_file_consume(
    session: &mut Session,
    line: *const u8,
    length: usize,
    context: *mut c_void,
    day: Day,
    tools: Tools,
    emit: Emit,
    valid_model: ValidModel,
    equal: Equal,
) {
    if line.is_null() || length == 0 || length > isize::MAX as usize {
        return;
    }
    session.consume(
        unsafe { slice::from_raw_parts(line, length) },
        &Host {
            context,
            day,
            tools,
            emit,
            valid_model,
            equal,
        },
    );
}

/// # Safety
/// Caller lends its session exclusively and context and callback for this call only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_claude_activity_file_finish(
    session: &mut Session,
    context: *mut c_void,
    emit: Emit,
) {
    session.flush(context, emit);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_days_coalesce_in_first_seen_order_and_finish_only_once() {
        type Output = Vec<(u8, f64, Vec<u8>, i64)>;
        unsafe extern "C" fn accept(
            ctx: *mut c_void,
            group: u8,
            day: f64,
            ptr: *const u8,
            size: usize,
            n: i64,
        ) {
            // SAFETY: the test lends an Output; the model is valid for this call.
            let out = unsafe { &mut *ctx.cast::<Output>() };
            let label = unsafe { slice::from_raw_parts(ptr, size) };
            out.push((group, day, label.to_vec(), n));
        }
        let mut session = Session::default();
        for day in [86400., 0., 86400., -0.] {
            session.send(day);
        }
        let mut answer = session.clone();
        answer.last_model.extend_from_slice(b"m");
        let mut rows: Output = vec![];
        let ctx = (&raw mut rows).cast();
        answer.flush(ctx, accept);
        answer.flush(ctx, accept);
        session.flush(ctx, accept);
        assert_eq!(
            rows,
            [
                (0, 86400., b"m".to_vec(), 2),
                (0, 0., b"m".to_vec(), 2),
                (0, 86400., b"Unknown".to_vec(), 2),
                (0, 0., b"Unknown".to_vec(), 2)
            ]
        );
    }
}
