//! JSON helpers. Decoders borrow raw sub-objects until their discriminator
//! shows they are accounting rows. Unknown fields are skipped by serde.

use crate::Platform;
use jiff::Timestamp;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, value::RawValue};

pub(crate) const MAX_COMPONENT: i64 = 1_000_000_000_000;

/// Optional cache fields distinguish an absent property from explicit null.
pub(crate) fn present<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

pub(crate) fn integer(value: &Value, platform: Platform) -> Option<i64> {
    let count = if let Value::String(text) = value {
        if text.len() > 16
            || (platform == Platform::Windows && !text.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        text.parse().ok()?
    } else {
        value.as_i64()?
    };
    (0..=MAX_COMPONENT).contains(&count).then_some(count)
}

pub(crate) fn timestamp(value: &Value, platform: Platform) -> Option<Timestamp> {
    let text = value.as_str()?;
    if text.len() > 64 {
        return None;
    }
    let stamp = text.parse::<Timestamp>().ok().or_else(|| {
        // DateTimeOffset assumes UTC for an offset-free Windows log.
        if platform != Platform::Windows || text.len() < 16 {
            return None;
        }
        let dt = text.parse::<jiff::civil::DateTime>().ok()?;
        dt.to_zoned(jiff::tz::TimeZone::UTC)
            .ok()
            .map(|z| z.timestamp())
    })?;
    // Windows DateTimeOffset stores integral 100 ns ticks. Resolve ties
    // toward the even tick and carry into the next second if necessary.
    let stamp = if platform == Platform::Windows {
        let ns = stamp.as_nanosecond();
        let ticks = ns.div_euclid(100);
        let fraction = ns.rem_euclid(100);
        let up = fraction > 50 || (fraction == 50 && ticks % 2 != 0);
        Timestamp::from_nanosecond((ticks + i128::from(up)) * 100).ok()?
    } else {
        stamp
    };
    // Legacy stores represent dates in years 0001 through 9999.
    (stamp.as_second() >= -62_135_596_800).then_some(stamp)
}

/// Image identity in the Windows store uses DateTimeOffset's round-trip
/// format, which retains the original offset. Token identity uses UTC ticks.
pub(crate) fn image_time(stamp: Timestamp, raw: &Value, platform: Platform) -> Option<String> {
    let offset = raw.as_str()?.rfind(['+', '-']).filter(|&i| i > 10);
    let (minutes, sign) = match (platform, offset) {
        (Platform::Windows, Some(index)) => {
            let suffix = &raw.as_str()?[index..];
            let digits = suffix[1..].replace(':', "");
            let (hours, minutes) = digits.split_at_checked(2)?;
            let hours: i32 = hours.parse().ok()?;
            let minutes = if minutes.is_empty() {
                0
            } else {
                minutes.parse::<i32>().ok()?
            };
            let total = hours * 60 + minutes;
            if total > 14 * 60 || minutes > 59 {
                return None;
            }
            (
                total,
                if suffix.starts_with('-') && total != 0 {
                    -1
                } else {
                    1
                },
            )
        }
        _ => (0, 1),
    };
    let local = Timestamp::from_nanosecond(
        stamp.as_nanosecond() + i128::from(minutes * sign) * 60_000_000_000,
    )
    .ok()?;
    let sign = if sign < 0 { '-' } else { '+' };
    let mut text = format!("{local:.7}");
    text.pop();
    Some(format!(
        "{text}{sign}{:02}:{:02}",
        minutes / 60,
        minutes % 60
    ))
}

pub(crate) fn milliseconds(stamp: Timestamp) -> i64 {
    stamp.as_nanosecond().div_euclid(1_000_000) as i64
}

pub(crate) fn sub_ms_ns(stamp: Timestamp) -> u32 {
    stamp.as_nanosecond().rem_euclid(1_000_000) as u32
}

pub(crate) fn decode<'a, T: Deserialize<'a>>(value: Option<&'a RawValue>) -> Option<T> {
    let raw = value?.get();
    if !raw.starts_with('{') {
        return None;
    }
    serde_json::from_str(raw).ok()
}

/// Serde can populate structs from positional arrays. JSONL records must
/// use named object fields even when an array happens to have the right shape.
pub(crate) fn is_object(line: &[u8]) -> bool {
    line.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{')
}
