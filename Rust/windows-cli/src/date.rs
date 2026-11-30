use crate::wire::J;
use std::borrow::Cow;
const TICKS: i64 = 10_000_000;
pub const DAY: i64 = 86400 * TICKS;
pub fn now() -> i64 {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    621355968000000000 + unix.as_secs() as i64 * TICKS + unix.subsec_nanos() as i64 / 100
}
#[cfg(any(windows, target_os = "macos"))]
pub fn utc_now_iso() -> String {
    let ticks = now();
    let elapsed = ticks / DAY;
    let year_start = |year: i64| {
        let prior = year - 1;
        365 * prior + prior / 4 - prior / 100 + prior / 400
    };
    let mut year = elapsed / 365 + 1;
    while year_start(year) > elapsed {
        year -= 1;
    }
    let mut ordinal = elapsed - year_start(year);
    let leap = year_start(year + 1) - year_start(year) == 366;
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for days in months {
        if ordinal < days {
            break;
        }
        ordinal -= days;
        month += 1;
    }
    let second = ticks / TICKS % 86400;
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.{:07}+00:00",
        ordinal + 1,
        second / 3600,
        second / 60 % 60,
        second % 60,
        ticks % TICKS
    )
}
#[derive(Clone)]
pub struct Stamp<'a> {
    pub utc: i64,
    text: Cow<'a, str>,
    zulu: bool,
}
impl Stamp<'_> {
    pub fn json(self) -> J {
        // System.Text.Json serializes DateTimeOffset UTC as +00:00.
        J::Date(if self.zulu {
            format!("{}+00:00", self.text)
        } else {
            self.text.into_owned()
        })
    }
}
fn digits(bytes: &[u8], start: usize, count: usize) -> Option<i64> {
    let part = bytes.get(start..start + count)?;
    part.iter().all(u8::is_ascii_digit).then(|| {
        part.iter()
            .fold(0, |value, digit| value * 10 + i64::from(digit - b'0'))
    })
}

/// Windows stores cost dates as DateOnly and timestamps as DateTimeOffset.
/// Both use the proleptic Gregorian calendar from 0001-01-01.
pub fn days_since_origin(bytes: &[u8]) -> Option<i64> {
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = digits(bytes, 0, 4)?;
    let month = digits(bytes, 5, 2)?;
    let day = digits(bytes, 8, 2)?;
    if year == 0 || !(1..=12).contains(&month) {
        return None;
    }
    let mut month_days = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
        month_days[1] = 29;
    }
    if !(1..=month_days[month as usize - 1]).contains(&day) {
        return None;
    }
    let prior = year - 1;
    Some(
        365 * prior + prior / 4 - prior / 100
            + prior / 400
            + month_days[..month as usize - 1].iter().sum::<i64>()
            + day
            - 1,
    )
}

fn offset_minutes(zone: &[u8]) -> Option<i32> {
    let sign = match zone.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hour = digits(zone, 1, 2)? as i32;
    let minute = match zone.len() {
        3 => 0,
        6 if zone[3] == b':' => digits(zone, 4, 2)? as i32,
        _ => return None,
    };
    (hour <= 14 && minute < 60 && (hour != 14 || minute == 0))
        .then_some(sign * (hour * 60 + minute))
}

pub fn parse_explicit(s: &str) -> Option<Stamp<'_>> {
    let b = s.as_bytes();
    if b.len() < 20 || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let local_days = days_since_origin(b.get(..10)?)?;
    let h = digits(b, 11, 2)?;
    let min = digits(b, 14, 2)?;
    let sec = digits(b, 17, 2)?;
    if h >= 24 || min >= 60 || sec >= 60 {
        return None;
    }
    let mut i = 19;
    let mut frac = 0;
    let zulu = b.last() == Some(&b'Z');
    let mut text_end = 19;
    if b[i] == b'.' {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        let n = i - start;
        if !(1..=16).contains(&n) || (!zulu && (n > 7 || b[i - 1] == b'0')) {
            return None;
        }
        // The managed reader accepts 16 digits and truncates at 100-nanosecond ticks.
        let keep = n.min(7);
        frac = digits(b, start, keep)? * 10_i64.pow((7 - keep) as u32);
        if zulu {
            let fraction = s[start..start + keep].trim_end_matches('0');
            if !fraction.is_empty() {
                text_end = start + fraction.len();
            }
        }
    }
    let off = if zulu {
        if i + 1 != b.len() {
            return None;
        }
        0
    } else {
        let zone = &b[i..];
        if zone.len() != 6 || zone == b"-00:00" {
            return None;
        }
        i64::from(offset_minutes(zone)?)
    };
    let utc = local_days * DAY + ((h * 60 + min - off) * 60 + sec) * TICKS + frac;
    (0..=3155378975999999999).contains(&utc).then_some(Stamp {
        utc,
        text: Cow::Borrowed(if zulu { &s[..text_end] } else { s }),
        zulu,
    })
}
/// Snapshot dates without a zone use the local offset for their civil date.
/// The hook date grammar separately assumes UTC for unqualified text.
pub fn parse(s: &str) -> Option<Stamp<'_>> {
    if let Some(date) = parse_explicit(s) {
        return Some(date);
    }
    // A zone is only valid after hours and minutes. Keep the original
    // canonical path above allocation-free when the writer already supplied it.
    if s.len() > 42 {
        return None;
    }
    let zone_at = s
        .bytes()
        .enumerate()
        .skip(16)
        .find(|(_, byte)| matches!(byte, b'Z' | b'+' | b'-'))
        .map_or(s.len(), |(index, _)| index);
    let (civil, zone) = s.split_at(zone_at);
    // System.Text.Json accepts an empty fractional part only before a zone.
    let civil = if !zone.is_empty() && civil.len() == 20 {
        civil.strip_suffix('.').unwrap_or(civil)
    } else {
        civil
    };
    let b = civil.as_bytes();
    let padding = match b.len() {
        10 if zone.is_empty() => "T00:00:00",
        16 => ":00",
        19 => "",
        21..=36 if b[19] == b'.' && b[20..].iter().all(u8::is_ascii_digit) => "",
        _ => return None,
    };
    let as_utc = format!("{civil}{padding}Z");
    let wall = parse_explicit(&as_utc)?;
    let offset = match zone {
        "" => crate::system::wall_offset(wall.utc)?,
        "Z" => 0,
        _ => offset_minutes(zone.as_bytes())?,
    };
    if !(-840..=840).contains(&offset) {
        return None;
    }
    let utc = wall.utc - i64::from(offset) * 60 * TICKS;
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs();
    (0..=3155378975999999999).contains(&utc).then(|| Stamp {
        utc,
        text: Cow::Owned(format!(
            "{}{sign}{:02}:{:02}",
            wall.text,
            minutes / 60,
            minutes % 60
        )),
        zulu: false,
    })
}

pub fn canonical(value: &J) -> Option<J> {
    if matches!(value, J::Null) {
        Some(J::Null)
    } else {
        Some(parse(value.s()?)?.json())
    }
}
