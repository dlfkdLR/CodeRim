//! Canonical Gregorian date fields shared by Windows CLI bytes and managed UTF-16 history.

pub(crate) fn digits<T: Copy + Into<u32>>(bytes: &[T], start: usize, count: usize) -> Option<i64> {
    let part = bytes.get(start..start + count)?;
    part.iter().try_fold(0, |value, &unit| {
        let digit = unit.into().checked_sub(u32::from(b'0'))?;
        (digit < 10).then(|| value * 10 + i64::from(digit))
    })
}

/// Windows stores cost dates as DateOnly and timestamps as DateTimeOffset.
/// Both use the proleptic Gregorian calendar from 0001-01-01.
pub(crate) fn days_since_origin<T: Copy + Into<u32>>(bytes: &[T]) -> Option<i64> {
    if bytes.len() != 10 || bytes[4].into() != u32::from(b'-') || bytes[7].into() != u32::from(b'-')
    {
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
