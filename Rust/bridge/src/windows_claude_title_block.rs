//! Find all complete, unambiguous title records in one borrowed file read.
//! Stop before a compatibility record so the host can preserve its exact JSON
//! exception and cursor state. Only the last nonblank update of each kind is needed.
use crate::claude_title_record::{MARKER, project};
use memchr::{memchr, memmem, memrchr};
use std::slice;

#[repr(C)]
#[derive(Default)]
pub struct Block {
    consumed: u32,
    custom_start: u32,
    custom_length: u32,
    generated_start: u32,
    generated_length: u32,
}

fn scan(data: &[u8]) -> Block {
    let mut result = Block::default();
    let Some(last) = memrchr(b'\n', data) else {
        return result;
    };
    let complete = &data[..=last];
    result.consumed = complete.len() as u32;
    let finder = memmem::Finder::new(MARKER);
    let mut pos = 0;
    while let Some(relative) = finder.find(&complete[pos..]) {
        let hit = pos + relative;
        let start = memrchr(b'\n', &complete[pos..hit]).map_or(pos, |i| pos + i + 1);
        let end = hit + memchr(b'\n', &complete[hit..]).expect("completed title record");
        match project(&complete[start..end]) {
            Some((0, _)) => {
                result.consumed = start as u32;
                break;
            }
            Some((kind, value)) => {
                // A projected value is borrowed valid UTF-8. Rust and .NET Trim
                // share the Unicode White_Space set; empty titles do not clear a slot.
                let text = str::from_utf8(value).expect("checked title UTF-8").trim();
                if !text.is_empty() {
                    let offset = (text.as_ptr() as usize - data.as_ptr() as usize) as u32;
                    let length = text.len() as u32;
                    if kind == 1 {
                        result.custom_start = offset;
                        result.custom_length = length;
                    } else {
                        result.generated_start = offset;
                        result.generated_length = length;
                    }
                }
            }
            None => {}
        }
        pos = end + 1;
    }
    result
}

/// # Safety
/// The input must be readable for `length` bytes. Returned offsets refer only to
/// this input. No reference or allocation crosses the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_claude_title_block(data: *const u8, length: usize) -> Block {
    if data.is_null() || length > 64 * 1024 {
        return Block::default();
    }
    scan(unsafe { slice::from_raw_parts(data, length) })
}
