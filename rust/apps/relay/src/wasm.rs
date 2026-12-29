//! Single-threaded synchronous Worker ABI. The host writes the exact input
//! slice returned by reserve, then calls execute. A host callback writes
//! its response into a new reservation. No Rust borrow crosses that call.
use crate::{INTERNAL, Platform, Relay, Result};
use serde_json::{Value, json};
use std::cell::RefCell;
use zeroize::{Zeroize, Zeroizing};

const MAX_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    static DATA:RefCell<Vec<u8>> = const {RefCell::new(Vec::new())};
    static RELAY:RefCell<Relay> = RefCell::new(Relay::new(Worker));
}

#[link(wasm_import_module = "platform")]
unsafe extern "C" {
    fn invoke(ptr: *const u8, length: usize) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn reserve(length: usize) -> *mut u8 {
    if length > MAX_BYTES {
        return std::ptr::null_mut();
    }
    DATA.with_borrow_mut(|buf| {
        buf.zeroize();
        buf.resize(length, 0);
        buf.as_mut_ptr()
    })
}

fn take() -> Zeroizing<Vec<u8>> {
    Zeroizing::new(DATA.take())
}

struct Worker;
impl Platform for Worker {
    fn invoke(&self, op: &'static str, args: Value) -> Result<Value> {
        let bytes = Zeroizing::new(serde_json::to_vec(&(op, args))?);
        // SAFETY: bytes owns an immutable allocation for this synchronous call.
        // The single imported function reads exactly this slice and writes
        // a distinct reply through reserve, never retaining either pointer.
        if bytes.len() > MAX_BYTES || unsafe { invoke(bytes.as_ptr(), bytes.len()) } != 1 {
            return Err(INTERNAL);
        }
        Ok(serde_json::from_slice(&take())?)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn execute() -> u64 {
    let bytes = take();
    let response = match crate::model::parse_json(&bytes) {
        Ok(command) => RELAY.with_borrow_mut(|engine| engine.reply(&command)),
        Err(_) => json!({"error":{"status":500,"code":"internal_error"}}),
    };
    let Ok(output) = serde_json::to_vec(&response) else {
        return 0;
    };
    if output.len() > MAX_BYTES {
        return 0;
    }
    let packed = ((output.as_ptr() as u64) << 32) | output.len() as u64;
    DATA.set(output);
    packed
}
