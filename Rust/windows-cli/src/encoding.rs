use std::borrow::Cow;

#[path = "../../wide_json.rs"]
mod wide_json;

/// StreamReader's explicit preambles, including the overlapping UTF-32LE/UTF-16LE
/// prefix. Incomplete code units and malformed Unicode remain with the original
/// .NET replacement decoder; Windows does not infer a wide encoding without a BOM.
pub(super) fn json_utf8(bytes: &[u8]) -> Option<Cow<'_, [u8]>> {
    let (bytes, width, little) = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => return Some(Cow::Borrowed(rest)),
        [0xff, 0xfe, 0, 0, rest @ ..] => (rest, 4, true),
        [0, 0, 0xfe, 0xff, rest @ ..] => (rest, 4, false),
        [0xff, 0xfe, rest @ ..] => (rest, 2, true),
        [0xfe, 0xff, rest @ ..] => (rest, 2, false),
        _ => return Some(Cow::Borrowed(bytes)),
    };
    wide_json::decode(bytes, width, little, String::with_capacity).map(Cow::Owned)
}
