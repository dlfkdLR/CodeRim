use std::borrow::Cow;

#[path = "../../wide_json.rs"]
mod wide_json;

// JSONDecoder accepts UTF-8, UTF-16 and UTF-32. A JSON document begins with
// ASCII punctuation or whitespace, allowing endian detection without a BOM.
pub fn utf8(data: &[u8]) -> Option<Cow<'_, [u8]>> {
    let (data, width, little) = match data {
        [0xef, 0xbb, 0xbf, rest @ ..] => return Some(Cow::Borrowed(rest)),
        [0xff, 0xfe, rest @ ..] => (rest, 2, true),
        [0xfe, 0xff, rest @ ..] => (rest, 2, false),
        [0, 0, 0xfe, 0xff, rest @ ..] => (rest, 4, false),
        [0, 0, 0, _, ..] => (data, 4, false),
        [_, 0, 0, 0, ..] => (data, 4, true),
        [0, _, ..] => (data, 2, false),
        [_, 0, ..] => (data, 2, true),
        _ => return Some(Cow::Borrowed(data)),
    };
    wide_json::decode(data, width, little, |_| String::new()).map(Cow::Owned)
}
