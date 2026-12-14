//! Server buckets are unique civil days. Each caller supplies one ordered day
//! scale and the exclusive ends computed by its own calendar.

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bucket {
    day: i64,
    tokens: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bounds {
    as_of: i64,
    week_start: i64,
    week_end: i64,
    month_start: i64,
    month_end: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    today: i64,
    week: i64,
    month: i64,
}

const INVALID: Totals = Totals {
    today: -1,
    week: -1,
    month: -1,
};

// Keep this scratch space off the common path for short or ordered histories.
// Recent DateOnly day numbers fit the bitmap. For sparse inputs or calendar
// seconds, return false to use sorting. A repeated offset means invalid input
// (a duplicate day, or a future date which is invalid in its own right).
#[inline(never)]
fn dense_unique(rows: &[Bucket], as_of: i64) -> Option<bool> {
    let mut seen = [0u64; 512];
    for row in rows {
        let distance = as_of.abs_diff(row.day);
        if distance >= 32_768 {
            return Some(false);
        }
        let bit = 1u64 << (distance % 64);
        let word = &mut seen[(distance / 64) as usize];
        if *word & bit != 0 {
            return None;
        }
        *word |= bit;
    }
    Some(true)
}

fn aggregate(rows: &mut [Bucket], bounds: Bounds) -> Option<Totals> {
    let week = bounds.week_start..bounds.week_end;
    let month = bounds.month_start..bounds.month_end;
    if week.is_empty() || month.is_empty() {
        return None;
    }

    // A checked prefix can be reused. Avoid reordering chronological or reverse runs.
    if !rows.is_sorted_by(|a, b| a.day >= b.day)
        && !rows.is_sorted_by(|a, b| a.day <= b.day)
        && (rows.len() < 256 || !dense_unique(rows, bounds.as_of)?)
    {
        rows.sort_unstable_by_key(|row| row.day);
    }
    let mut previous = None;
    let mut result = Totals::default();
    for &Bucket { day, tokens } in rows.iter() {
        if tokens < 0 || day > bounds.as_of || previous == Some(day) {
            return None;
        }
        previous = Some(day);
        // The server can lag the local week and month.
        if day == bounds.as_of {
            result.today = tokens;
        }
        if week.contains(&day) {
            result.week = result.week.checked_add(tokens)?;
        }
        if month.contains(&day) {
            result.month = result.month.checked_add(tokens)?;
        }
    }
    Some(result)
}

/// # Safety
/// For nonzero count, the caller lends a unique, initialized, aligned array
/// of count buckets until return. Order may change. No pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_profile_usage_v1(
    rows: *mut Bucket,
    count: usize,
    bounds: Bounds,
) -> Totals {
    // Each valid JSON bucket in the bounded 1 MiB response needs over 32 bytes.
    if count > 32_768 || (count != 0 && (rows.is_null() || !rows.is_aligned())) {
        return INVALID;
    }
    let rows = if count == 0 {
        &mut []
    } else {
        // SAFETY: the pinned native buffer is exclusively borrowed for this call.
        unsafe { std::slice::from_raw_parts_mut(rows, count) }
    };
    aggregate(rows, bounds).unwrap_or(INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Bounds = Bounds {
        as_of: 31,
        week_start: 27,
        week_end: 34,
        month_start: 30,
        month_end: 61,
    };

    fn sum(input: &[(i64, i64)], bounds: Bounds) -> Totals {
        let mut rows: Vec<_> = input
            .iter()
            .map(|&(day, tokens)| Bucket { day, tokens })
            .collect();
        unsafe { cr_profile_usage_v1(rows.as_mut_ptr(), rows.len(), bounds) }
    }

    #[test]
    fn independent_periods_and_lagging_account() {
        assert_eq!(
            sum(&[(31, 3), (26, 11), (30, 5), (27, 2)], PERIOD),
            Totals {
                today: 3,
                week: 10,
                month: 8
            }
        );
        assert_eq!(
            sum(
                &[(26, 7)],
                Bounds {
                    as_of: 26,
                    ..PERIOD
                }
            ),
            Totals {
                today: 7,
                week: 0,
                month: 0
            }
        );
        assert_eq!(
            sum(
                &[(34, 1), (61, 8), (33, 5)],
                Bounds {
                    as_of: 62,
                    ..PERIOD
                }
            ),
            Totals {
                today: 0,
                week: 5,
                month: 6
            }
        );
        assert_eq!(
            sum(&[(1, i64::MAX), (2, 1), (31, i64::MAX)], PERIOD),
            Totals {
                today: i64::MAX,
                week: i64::MAX,
                month: i64::MAX
            }
        );
    }

    #[test]
    fn reject_invalid_buckets_even_outside_current_periods() {
        assert_eq!(sum(&[(3, 1), (30, 2), (3, 0)], PERIOD), INVALID);
        assert_eq!(sum(&[(1, -1)], PERIOD), INVALID);
        assert_eq!(sum(&[(32, 0)], PERIOD), INVALID);
        assert_eq!(sum(&[(27, i64::MAX), (28, 1)], PERIOD), INVALID);
        assert_eq!(
            sum(
                &[(34, i64::MAX), (35, 1)],
                Bounds {
                    as_of: 36,
                    ..PERIOD
                }
            ),
            INVALID
        );
        assert_eq!(
            sum(
                &[],
                Bounds {
                    week_start: 34,
                    ..PERIOD
                }
            ),
            INVALID
        );
    }

    #[test]
    fn monotonic_and_mixed_prefixes_preserve_validation() {
        let mut rows: Vec<_> = (0..2048)
            .map(|offset| Bucket {
                day: 31 - offset,
                tokens: 1,
            })
            .collect();
        for count in [64, 128, 256, 512, 1024, 2048] {
            assert_eq!(
                aggregate(&mut rows[..count], PERIOD),
                Some(Totals {
                    today: 1,
                    week: 5,
                    month: 2
                })
            );
            assert_eq!(rows[0].day, 31);
        }
        rows.swap(0, 700);
        rows[300].day = 31 - 32_767;
        assert!(aggregate(&mut rows, PERIOD).is_some());
        assert_eq!(rows[0].day, 31 - 700);
        rows[2000].day = rows[300].day;
        assert!(aggregate(&mut rows, PERIOD).is_none());
        rows[2000].day = 31 - 32_768;
        assert!(aggregate(&mut rows, PERIOD).is_some());
        rows[0].day = i64::MIN;
        rows[1999].day = i64::MIN;
        assert!(aggregate(&mut rows, PERIOD).is_none());
        rows[1999].day = i64::MAX;
        assert!(aggregate(&mut rows, PERIOD).is_none());
    }

    #[test]
    fn bounded_borrow_and_empty_history() {
        unsafe {
            assert_eq!(
                cr_profile_usage_v1(std::ptr::null_mut(), 0, PERIOD),
                Totals::default()
            );
            assert_eq!(
                cr_profile_usage_v1(std::ptr::null_mut(), 1, PERIOD),
                INVALID
            );
        }
        let large: Vec<_> = (0..=32_768).map(|v| (31 - v, 1)).collect();
        assert_eq!(
            sum(&large[..32_768], PERIOD),
            Totals {
                today: 1,
                week: 5,
                month: 2
            }
        );
        assert_eq!(sum(&large, PERIOD), INVALID);
    }
}
