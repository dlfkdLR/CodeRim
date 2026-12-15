//! Summarize one model's requests for Windows Analytics. The host prices both
//! tiers in their original order with its existing decimal arithmetic.
use crate::RawUsage;
use coderim_usage_core::TokenUsage;

const STANDARD: u32 = 1;
const HIGH: u32 = 2;
const FIRST_HIGH: u32 = 4;
const INVALID_USAGE: u32 = 8;
const UNKNOWN_CONTEXT: u32 = 16;

#[repr(C)]
struct Event {
    usage: RawUsage,
    context: i32, // -1 absent, 0 standard, 1 high, 2 unrecognized
}

#[repr(C)]
struct ModelEvent {
    usage: RawUsage,
    context: i32,
    model: i32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Summary {
    total: RawUsage,
    standard: RawUsage,
    high: RawUsage,
    flags: u32,
}

impl Summary {
    fn add(&mut self, raw: RawUsage, context: i32, high_context_threshold: i64) {
        let usage = TokenUsage::from(raw);
        if self.flags == 0 {
            // Adding to ZERO preserves every count, including an unknown cache write.
            // Convert through TokenUsage to canonicalize the optional field.
            self.total = usage.into();
            let zero = TokenUsage::ZERO.into();
            (self.standard, self.high, self.flags) = if context == 1 {
                (zero, self.total, HIGH | FIRST_HIGH)
            } else {
                (self.total, zero, STANDARD)
            };
        } else {
            self.total = TokenUsage::from(self.total).adding(usage).into();
            let tier = if context == 1 {
                self.flags |= HIGH;
                &mut self.high
            } else {
                self.flags |= STANDARD;
                &mut self.standard
            };
            *tier = TokenUsage::from(*tier).adding(usage).into();
        }
        if !usage.is_valid() {
            self.flags |= INVALID_USAGE;
        }
        if context == -1 && usage.input > high_context_threshold || !(-1..=1).contains(&context) {
            self.flags |= UNKNOWN_CONTEXT;
        }
    }
}

/// # Safety
/// The caller pins a writable, zero-initialized or previously returned summary
/// and a disjoint readable span of `count` initialized events for this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn cr_windows_model_cost_v1(
    summary: *mut Summary,
    events: *const Event,
    count: usize,
    high_context_threshold: i64,
) -> i32 {
    if !(1..=128).contains(&count) {
        return 0;
    }
    let (Some(output), Some(input)) = (span(summary, 1), span(events, count)) else {
        return 0;
    };
    if overlap(&output, &input) {
        return 0;
    }
    let summary = unsafe { &mut *summary };
    let rows = unsafe { std::slice::from_raw_parts(events, count) };
    for row in rows {
        summary.add(row.usage, row.context, high_context_threshold);
    }
    1
}

/// Fold events in their input order without retaining a host collection for each model.
///
/// # Safety
/// The caller owns the zero-initialized or previously returned summaries and pins
/// them separately from the initialized event block for the duration of this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn cr_windows_model_cost_table_v1(
    summaries: *mut Summary,
    models: usize,
    events: *const ModelEvent,
    count: usize,
    high_context_threshold: i64,
) -> i32 {
    unsafe {
        fold_models(
            summaries,
            models,
            events,
            count,
            high_context_threshold,
            std::ptr::null_mut(),
        )
    }
}

/// Include the chronological token total as well as each model's pricing tiers.
/// Folding across all models in event order preserves signed overflow behavior.
///
/// # Safety
/// Same span requirements as cr_windows_model_cost_table_v1. The initialized total
/// is exclusive and disjoint from both spans for this synchronous call.
#[unsafe(no_mangle)]
unsafe extern "C" fn cr_windows_timeline_model_cost(
    summaries: *mut Summary,
    models: usize,
    events: *const ModelEvent,
    count: usize,
    threshold: i64,
    total: *mut RawUsage,
) -> i32 {
    if total.is_null() {
        return 0;
    }
    unsafe { fold_models(summaries, models, events, count, threshold, total) }
}

fn span<T>(pointer: *const T, length: usize) -> Option<std::ops::Range<usize>> {
    if pointer.is_null() || !pointer.is_aligned() {
        return None;
    }
    let start = pointer.addr();
    Some(start..start.checked_add(length.checked_mul(size_of::<T>())?)?)
}

fn overlap(left: &std::ops::Range<usize>, right: &std::ops::Range<usize>) -> bool {
    left.start < right.end && right.start < left.end
}

unsafe fn fold_models(
    summaries: *mut Summary,
    models: usize,
    events: *const ModelEvent,
    count: usize,
    high_context_threshold: i64,
    total: *mut RawUsage,
) -> i32 {
    if !(1..=128).contains(&count) || !(1..=1_000_000).contains(&models) {
        return 0;
    }
    let (Some(output), Some(input)) = (span(summaries, models), span(events, count)) else {
        return 0;
    };
    if overlap(&output, &input) {
        return 0;
    }
    if !total.is_null() {
        let Some(tally) = span(total, 1) else {
            return 0;
        };
        if overlap(&tally, &input) || overlap(&tally, &output) {
            return 0;
        }
    }
    let rows = unsafe { std::slice::from_raw_parts(events, count) };
    if rows.iter().any(|row| row.model as usize >= models) {
        return 0;
    }
    let groups = unsafe { std::slice::from_raw_parts_mut(summaries, models) };
    if let Some(total) = unsafe { total.as_mut() } {
        let mut usage = TokenUsage::from(*total);
        for row in rows {
            groups[row.model as usize].add(row.usage, row.context, high_context_threshold);
            usage = usage.adding(row.usage.into());
        }
        *total = usage.into();
    } else {
        for row in rows {
            groups[row.model as usize].add(row.usage, row.context, high_context_threshold);
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(input: i64, cached: i64, written: Option<i64>, context: i32) -> Event {
        Event {
            usage: TokenUsage {
                input,
                cached,
                output: 0,
                written,
            }
            .into(),
            context,
        }
    }

    #[test]
    fn preserves_tier_order_unknown_writes_and_coverage_across_blocks() {
        let mut output = Summary::default();
        let high = [event(4, 0, Some(4), 1), event(10, 11, Some(0), 1)];
        let other = [event(272_000, 0, None, -1), event(272_001, 0, Some(0), -1)];
        unsafe {
            assert_eq!(
                cr_windows_model_cost_v1(&mut output, high.as_ptr(), high.len(), 272_000),
                1
            );
            assert_eq!(output.flags, HIGH | FIRST_HIGH | INVALID_USAGE);
            assert_eq!(
                cr_windows_model_cost_v1(&mut output, other.as_ptr(), other.len(), 272_000),
                1
            );
        }
        assert_eq!(
            output.flags,
            STANDARD | HIGH | FIRST_HIGH | INVALID_USAGE | UNKNOWN_CONTEXT
        );
        assert_eq!(TokenUsage::from(output.total).written, None);
        assert_eq!(TokenUsage::from(output.high).written, Some(4));
        assert_eq!(output.standard.input, 544_001);
    }

    #[test]
    fn bucket_sums_in_time_order_and_rejects_invalid_blocks_before_writing() {
        let mut groups = [Summary::default(); 2];
        let make = |input, model| ModelEvent {
            usage: event(input, 0, Some(0), 0).usage,
            context: 0,
            model,
        };
        let rows = [make(i64::MAX, 0), make(1, 1), make(-5, 0)];
        let mut total: RawUsage = TokenUsage::ZERO.into();
        unsafe {
            assert_eq!(
                cr_windows_timeline_model_cost(
                    groups.as_mut_ptr(),
                    2,
                    rows.as_ptr(),
                    3,
                    272_000,
                    &mut total
                ),
                1
            );
            assert_eq!(total.input, i64::MAX - 5);
            assert_eq!(groups[0].total.input, i64::MAX - 5);
            assert_eq!(groups[1].total.input, 1);
            let prior = total.input;
            let bad = [make(300, 0), make(200, 3)];
            assert_eq!(
                cr_windows_timeline_model_cost(
                    groups.as_mut_ptr(),
                    2,
                    bad.as_ptr(),
                    2,
                    272_000,
                    &mut total
                ),
                0
            );
            let cursor = groups.as_mut_ptr();
            assert_eq!(
                cr_windows_timeline_model_cost(cursor, 2, rows.as_ptr(), 3, 272_000, cursor.cast()),
                0
            );
            assert_eq!(
                cr_windows_timeline_model_cost(
                    cursor,
                    2,
                    rows.as_ptr(),
                    usize::MAX,
                    272_000,
                    &mut total
                ),
                0
            );
            assert_eq!(total.input, prior);
            assert_eq!(groups[1].total.input, 1);
        }
    }

    #[test]
    fn unsorted_models_keep_independent_first_tiers_and_reject_invalid_indices() {
        let mut groups = [Summary::default(); 2];
        let mut rows = [
            ModelEvent {
                usage: event(272_001, 0, None, -1).usage,
                context: -1,
                model: 1,
            },
            ModelEvent {
                usage: event(8, 0, Some(0), 1).usage,
                context: 1,
                model: 0,
            },
            ModelEvent {
                usage: event(2, 0, Some(0), 0).usage,
                context: 0,
                model: 0,
            },
        ];
        unsafe {
            assert_eq!(
                cr_windows_model_cost_table_v1(groups.as_mut_ptr(), 2, rows.as_ptr(), 3, 272_000),
                1
            );
        }
        assert_eq!(
            (groups[0].total.input, groups[1].total.input),
            (10, 272_001)
        );
        assert_eq!(groups[0].flags, FIRST_HIGH | HIGH | STANDARD);
        assert_eq!(groups[1].flags, STANDARD | UNKNOWN_CONTEXT);
        rows[2].model = 2;
        unsafe {
            assert_eq!(
                cr_windows_model_cost_table_v1(groups.as_mut_ptr(), 2, rows.as_ptr(), 3, 272_000),
                0
            );
        }
        assert_eq!(
            (groups[0].total.input, groups[1].total.input),
            (10, 272_001)
        );
    }

    #[test]
    fn rejects_misaligned_or_overlapping_model_buffers_before_writing() {
        let row = event(1, 0, Some(0), 0);
        let mut output = Summary::default();
        output.add(event(7, 1, None, 1).usage, 1, 272_000);
        let out = &raw mut output;
        let input = &raw const row;
        for (target, source) in [
            (out, out.cast::<Event>().cast_const()),
            (out, out.cast::<Event>().wrapping_add(1).cast_const()),
            (out, input.wrapping_byte_add(1)),
            (out.wrapping_byte_add(1), input),
        ] {
            unsafe {
                assert_eq!(cr_windows_model_cost_v1(target, source, 1, 272_000), 0);
            }
            assert_eq!(output.flags, HIGH | FIRST_HIGH);
            assert_eq!(output.total.input, 7);
            assert_eq!(output.high.input, 7);
            assert_eq!(output.standard.input, 0);
        }
    }

    #[test]
    fn rejects_missing_buffers_and_out_of_range_lengths_without_writing() {
        let row = event(1, 0, Some(0), 0);
        let mut output = Summary::default();
        unsafe {
            for count in [0, 129, usize::MAX] {
                assert_eq!(
                    cr_windows_model_cost_v1(&mut output, &row, count, 272_000),
                    0
                );
            }
            assert_eq!(
                cr_windows_model_cost_v1(std::ptr::null_mut(), &row, 1, 272_000),
                0
            );
            assert_eq!(
                cr_windows_model_cost_v1(&mut output, std::ptr::null(), 1, 272_000),
                0
            );
        }
        assert_eq!(output.flags, 0);
    }
}
