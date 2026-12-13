//! Token and model stacks used by the Apple and Windows Usage Analytics settings charts.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ChartRow {
    input: i64,
    cached: i64,
    output: i64,
    model_slots: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct ChartStack {
    values: [i64; 6],
    valid: u8,
}

// TokenUsage.adding and totalTokens return Int64.max for either sign of overflow.
fn add(a: i64, b: i64) -> i64 {
    a.checked_add(b).unwrap_or(i64::MAX)
}

fn project(rows: &[ChartRow], mode: u8) -> ChartStack {
    let mut values = [0; 6];
    let (mut input, mut cached, mut output) = (0, 0, 0);
    match mode {
        0 | 1 => {
            for row in rows {
                input = add(input, row.input);
                cached = add(cached, row.cached);
                output = add(output, row.output);
            }
            if mode == 0 {
                values[..2].copy_from_slice(&[input, output]);
            } else {
                let Some(uncached) = input.checked_sub(cached) else {
                    return ChartStack::default();
                };
                values[..3].copy_from_slice(&[uncached.max(0), cached, output]);
            }
        }
        2 => {
            let mut seen = 0;
            for row in rows {
                if row.model_slots == 0 {
                    input = add(input, row.input);
                    output = add(output, row.output);
                } else {
                    // The original series selects the first matching row for each legend entry.
                    let available = row.model_slots & !seen & 0x1f;
                    if available == 0 {
                        continue;
                    }
                    let total = add(row.input, row.output);
                    let mut remaining = available;
                    while remaining != 0 {
                        values[remaining.trailing_zeros() as usize] = total;
                        remaining &= remaining - 1;
                    }
                    seen |= available;
                }
            }
            // Other groups inputs and outputs separately before forming its total.
            values[5] = add(input, output);
        }
        _ => return ChartStack::default(),
    }
    ChartStack { values, valid: 1 }
}

/// # Safety
/// A nonempty input must point to that many aligned, initialized rows in one
/// readable allocation which remains immutable for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_project_chart_stack(
    rows: *const ChartRow,
    count: usize,
    mode: u8,
) -> ChartStack {
    if count == 0 {
        return project(&[], mode);
    }
    if rows.is_null() || count > isize::MAX as usize / size_of::<ChartRow>() {
        return ChartStack::default();
    }
    // SAFETY: validity and exclusive writer exclusion are the caller's contract.
    project(unsafe { std::slice::from_raw_parts(rows, count) }, mode)
}

/// # Safety
/// The host lends count totals, room for min(limit, count) output indices, and
/// an immutable context for the synchronous ID comparisons. The buffers do not alias.
#[cfg(any(target_os = "macos", test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_rank_settings_sessions(
    totals: *const i64,
    count: u32,
    indices: *mut u32,
    limit: u32,
    context: *const std::ffi::c_void,
    compare: Option<unsafe extern "C" fn(*const std::ffi::c_void, u32, u32) -> i32>,
) {
    let keep = limit.min(count) as usize;
    let Some(compare) = compare else { return };
    if keep == 0 || totals.is_null() || indices.is_null() || context.is_null() {
        return;
    }
    // SAFETY: count is bounded by the length of the host's array.
    let totals = unsafe { std::slice::from_raw_parts(totals, count as usize) };
    let order = |a: &u32, b: &u32| {
        totals[*b as usize].cmp(&totals[*a as usize]).then_with(|| {
            // Swift compares the actual IDs, including canonically equivalent Unicode.
            // SAFETY: both original indices and the borrowed context live through this call.
            let names = unsafe { compare(context, *a, *b) };
            names.cmp(&0).then_with(|| a.cmp(b))
        })
    };
    // The compact table needs at most five indices. Scan short blocks from
    // back to front, but each block forwards. This limits repeated shifts
    // and calls into Swift on ordered or rotated runs of equal totals.
    const BLOCK: usize = 32;
    let mut compact = [0_u32, 1, 2, 3, 4];
    let mut all;
    let ranked = if keep <= compact.len() {
        let best = &mut compact;
        best[..keep].sort_unstable_by(order);
        for (block, scores) in totals[keep..].chunks(BLOCK).enumerate().rev() {
            for (offset, &total) in scores.iter().enumerate() {
                let i = (keep + block * BLOCK + offset) as u32;
                let last = best[keep - 1];
                if total < totals[last as usize] || !order(&i, &last).is_lt() {
                    continue;
                }
                let slot = best[..keep - 1]
                    .iter()
                    .position(|other| order(&i, other).is_lt())
                    .unwrap_or(keep - 1);
                // Shift the fixed scratch array, even for a shorter prefix.
                // Only the first keep entries participate in comparisons.
                for j in (slot..best.len() - 1).rev() {
                    best[j + 1] = best[j];
                }
                best[slot] = i;
            }
        }
        &mut best[..keep]
    } else {
        all = (0..count).collect::<Vec<_>>();
        if keep < all.len() {
            all.select_nth_unstable_by(keep, order);
        }
        all[..keep].sort_unstable_by(order);
        &mut all[..keep]
    };
    // SAFETY: the host owns room for exactly this prefix.
    unsafe { std::ptr::copy_nonoverlapping(ranked.as_ptr(), indices, keep) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_leaders_and_separate_component_saturation() {
        let row = |input, output, model_slots| ChartRow {
            input,
            cached: 0,
            output,
            model_slots,
        };
        let rows = [
            row(3, 2, 3),
            row(9, 0, 1),
            row(i64::MAX, -5, 0),
            row(8, 0, 0),
        ];
        assert_eq!(project(&rows, 2).values, [5, 5, 0, 0, 0, i64::MAX - 5]);
    }

    #[test]
    fn cached_tokens_preserve_negative_and_overflow_boundaries() {
        let row = |input, cached| ChartRow {
            input,
            cached,
            output: 3,
            model_slots: 0,
        };
        assert_eq!(project(&[row(3, 8)], 1).values, [0, 8, 3, 0, 0, 0]);
        assert_eq!(project(&[row(i64::MIN, 1)], 1).valid, 0);
        assert_eq!(project(&[row(i64::MIN, 1)], 0).values[0], i64::MIN);
    }

    #[test]
    fn compact_and_expanded_rankings_match_a_full_stable_sort() {
        unsafe extern "C" fn compare(ctx: *const std::ffi::c_void, left: u32, right: u32) -> i32 {
            // SAFETY: each test call borrows the names array for its entire duration.
            let names = unsafe { &*ctx.cast::<[u8; 128]>() };
            i32::from(names[left as usize]) - i32::from(names[right as usize])
        }
        let names: [u8; 128] = std::array::from_fn(|i| ((i * 13) % 7) as u8);
        let mixed = [i64::MIN, -1, 0, 0, i64::MAX, 2, 2, 2];
        for totals in [
            [0; 128],
            std::array::from_fn(|i| i as i64),
            std::array::from_fn(|i| -(i as i64)),
            std::array::from_fn(|i| mixed[i % mixed.len()]),
        ] {
            for count in [
                0, 1, 2, 3, 4, 5, 6, 7, 17, 31, 32, 33, 36, 37, 38, 69, 70, 100, 128,
            ] {
                let mut expected: Vec<u32> = (0..count).collect();
                expected
                    .sort_by_key(|&i| (std::cmp::Reverse(totals[i as usize]), names[i as usize]));
                for limit in [0, 1, 2, 3, 4, 5, 6, 100, u32::MAX] {
                    let mut output = [u32::MAX; 129];
                    // SAFETY: count is bounded by both inputs and output has an extra sentinel.
                    unsafe {
                        cr_rank_settings_sessions(
                            totals.as_ptr(),
                            count,
                            output.as_mut_ptr(),
                            limit,
                            (&raw const names).cast(),
                            Some(compare),
                        );
                    }
                    let n = count.min(limit) as usize;
                    assert_eq!(output[..n], expected[..n]);
                    assert!(output[n..].iter().all(|&i| i == u32::MAX));
                }
            }
        }
    }

    #[test]
    fn displayed_sessions_keep_input_order_for_identical_totals_and_names() {
        unsafe extern "C" fn compare(ctx: *const std::ffi::c_void, left: u32, right: u32) -> i32 {
            // SAFETY: the test lends five names to a call with five rows.
            let names = unsafe { &*ctx.cast::<[u8; 5]>() };
            i32::from(names[left as usize]) - i32::from(names[right as usize])
        }
        let names = [1_u8, 1, 0, 3, 9];
        let totals = [22_i64, 22, 22, i64::MAX, i64::MIN];
        let mut indices = [99_u32; 5];
        // SAFETY: both arrays and the names remain valid until ranking finishes.
        unsafe {
            cr_rank_settings_sessions(
                totals.as_ptr(),
                5,
                indices.as_mut_ptr(),
                3,
                (&raw const names).cast(),
                Some(compare),
            );
        }
        assert_eq!(indices, [3, 2, 0, 99, 99]);
    }
}
