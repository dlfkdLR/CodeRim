//! Calendar buckets keep their real half-open time boundaries separate from
//! axis text. A repeated local hour has two different UTC offsets and keys.
use super::{Analysis, Bucket, Error, Grain, IntervalStyle, Range, Selection};
use coderim_domain::periods::Period;
use jiff::{Timestamp, ToSpan, Zoned, civil::Date};
use std::collections::BTreeMap;

fn choose(first: Date, last: Date, style: IntervalStyle) -> Result<Grain, Error> {
    if style == IntervalStyle::Calendar {
        let months = (i32::from(last.year()) - i32::from(first.year())) * 12
            + i32::from(last.month())
            - i32::from(first.month());
        return Ok(if months > 120 {
            Grain::Year
        } else {
            Grain::Month
        });
    }
    let days = first.until(last)?.get_days();
    Ok(if days > 365 * 3 {
        Grain::Year
    } else if days > 62 {
        Grain::Month
    } else {
        Grain::Day
    })
}

fn hours(values: &Analysis, now: &Zoned, start: i64) -> Result<Vec<Bucket>, Error> {
    let mut cursor = start;
    let day_end = now
        .date()
        .tomorrow()?
        .to_zoned(now.time_zone().clone())?
        .timestamp()
        .as_millisecond();
    let mut result = Vec::new();
    let through = now.timestamp().as_millisecond();
    while cursor <= through && cursor < day_end {
        let clock = Timestamp::from_millisecond(cursor)?.to_zoned(now.time_zone().clone());
        let end_ms = (cursor + 3_600_000).min(day_end);
        result.push(Bucket {
            start_ms: cursor,
            end_ms,
            grain: Grain::Hour,
            label: clock.strftime("%Y-%m-%d %H:%M %:z").to_string(),
            ..Bucket::default()
        });
        cursor = end_ms;
    }
    for group in &values.groups {
        let at = group.key.parse::<i64>().map_err(|_| Error::Invalid)?;
        let item = result
            .get_mut(((at - start) / 3_600_000) as usize)
            .filter(|b| b.start_ms == at)
            .ok_or(Error::Invalid)?;
        item.add(group);
    }
    Ok(result)
}

pub(super) fn buckets(
    values: &Analysis,
    now: &Zoned,
    start: i64,
    selection: &Selection,
) -> Result<Vec<Bucket>, Error> {
    if selection.range == Range::Calendar(Period::Today) {
        return hours(values, now, start);
    }
    let all = start == i64::MIN;
    let zone = now.time_zone().clone();
    let first = if all {
        values
            .groups
            .iter()
            .map(|g| &g.key)
            .min()
            .map(|key| key.parse::<Date>())
            .transpose()?
            .unwrap_or(now.date())
    } else {
        Timestamp::from_millisecond(start)?
            .to_zoned(zone.clone())
            .date()
    };
    let grain = if all {
        choose(first, now.date(), selection.intervals)?
    } else {
        Grain::Day
    };
    let (mut date, width, step) = match grain {
        Grain::Year => (first.first_of_year(), 4, 1.year()),
        Grain::Month => (first.first_of_month(), 7, 1.month()),
        _ => (first, 10, 1.day()),
    };
    let mut keys = BTreeMap::new();
    while date <= now.date() {
        let next = date.checked_add(step)?;
        let start_ms = date.to_zoned(zone.clone())?.timestamp().as_millisecond();
        let end_ms = next.to_zoned(zone.clone())?.timestamp().as_millisecond();
        // Some historic zone transitions skipped an entire calendar day.
        if start_ms < end_ms {
            let label = date.to_string().chars().take(width).collect::<String>();
            keys.insert(
                label.clone(),
                Bucket {
                    label,
                    grain,
                    start_ms,
                    end_ms,
                    ..Bucket::default()
                },
            );
        }
        date = next;
    }
    for group in &values.groups {
        let key = group.key.chars().take(width).collect::<String>();
        keys.get_mut(&key).ok_or(Error::Invalid)?.add(group);
    }
    Ok(keys.into_values().collect())
}

/// A date from a finer-grained chart can still be active after narrowing a
/// model or project. Validate these keys independently of the new chart.
pub(super) fn bounds(key: &str, now: &Zoned, series: &[Bucket]) -> Result<(i64, i64), Error> {
    if let Some(bucket) = series.iter().find(|bucket| bucket.label == key) {
        return Ok((bucket.start_ms, bucket.end_ms));
    }
    let (first, step) = match key.len() {
        4 => (format!("{key}-01-01"), 1.year()),
        7 => (format!("{key}-01"), 1.month()),
        10 => (key.to_owned(), 1.day()),
        _ if key.len() == 23 => {
            // A previously selected hour can roll out of today's range.
            let stamp = Timestamp::strptime("%Y-%m-%d %H:%M %:z", key)?.as_millisecond();
            return Ok((stamp, stamp + 3_600_000));
        }
        _ => return Err(Error::Invalid),
    };
    let day = first.parse::<Date>()?;
    if day.to_string() != first {
        return Err(Error::Invalid);
    }
    let zone = now.time_zone().clone();
    Ok((
        day.to_zoned(zone.clone())?.timestamp().as_millisecond(),
        day.checked_add(step)?
            .to_zoned(zone)?
            .timestamp()
            .as_millisecond(),
    ))
}
