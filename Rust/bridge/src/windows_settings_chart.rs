//! WPF Settings chart coordinates. Input and output cells have day-major order.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Day {
    left: f64,
    center: f64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Tick {
    value: f64,
    y: f64,
    label_top: f64,
}

#[repr(C)]
#[derive(Default)]
pub struct Measure {
    slot: f64,
    bar_width: f64,
    tick_count: u32,
}

/// # Safety
/// Input, day, cell, tick, and measure storage must be valid for their declared
/// lengths and must not overlap. Null pointers are permitted only for empty slices.
/// The function is synchronous and retains no storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_settings_chart(
    tokens: *const i64,
    cell_count: u32,
    day_count: u32,
    series_count: u32,
    line: u8,
    width: f64,
    height: f64,
    days: *mut Day,
    cells: *mut f64,
    ticks: *mut Tick,
    tick_capacity: u32,
    output: *mut Measure,
) -> u8 {
    if day_count.checked_mul(series_count) != Some(cell_count)
        || (cell_count != 0 && (tokens.is_null() || cells.is_null()))
        || (day_count != 0 && days.is_null())
        || ticks.is_null()
        || tick_capacity < 5
        || output.is_null()
        || line > 1
        || !width.is_finite()
        || !height.is_finite()
        || width < 0.0
        || height < 0.0
    {
        return 0;
    }
    // SAFETY: these validity requirements are documented for the caller.
    let values = if cell_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(tokens, cell_count as usize) }
    };
    let cols = series_count as usize;
    let mut maximum = 0.0_f64;
    if line != 0 {
        for &v in values {
            maximum = maximum.max(v as f64);
        }
    } else if cols != 0 {
        for row in values.chunks_exact(cols) {
            maximum = maximum.max(row.iter().map(|v| *v as f64).sum());
        }
    }
    let rough = maximum.max(1.0) / 3.0;
    let power = 10.0_f64.powf(rough.log10().floor());
    let factor = rough / power;
    let step = (if factor <= 1.0 {
        1.0
    } else if factor <= 2.0 {
        2.0
    } else if factor <= 5.0 {
        5.0
    } else {
        10.0
    }) * power;
    let top = step.max((maximum / step).ceil() * step);
    let slot = width / f64::from(day_count.max(1));
    let mut tick = 0.0;
    let mut n = 0;
    while tick <= top + step * 0.001 {
        let y = height * (1.0 - tick / top);
        // The nice-step scale yields at most five ticks, including the origin.
        if n >= tick_capacity {
            return 0;
        }
        unsafe {
            ticks.add(n as usize).write(Tick {
                value: tick,
                y,
                label_top: (y - 7.0).clamp(0.0, (height - 14.0).max(0.0)),
            });
        }
        n += 1;
        tick += step;
    }
    for i in 0..day_count {
        unsafe {
            days.add(i as usize).write(Day {
                left: f64::from(i) * slot,
                center: (f64::from(i) + 0.5) * slot,
            });
        }
    }
    for (i, v) in values.iter().enumerate() {
        let y = if line != 0 {
            height * (1.0 - *v as f64 / top)
        } else {
            height * (*v as f64) / top
        };
        unsafe {
            cells.add(i).write(y);
        }
    }
    unsafe {
        output.write(Measure {
            slot,
            bar_width: (slot * 0.55).max(0.0),
            tick_count: n,
        });
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_totals_and_independent_series_produce_distinct_scales() {
        let data = [10, 25, 4, 3];
        let mut days = [Day::default(); 2];
        let mut cells = [0.0; 4];
        let mut ticks = [Tick::default(); 5];
        let mut result = Measure::default();
        for line in [0, 1] {
            // SAFETY: every mutable output has the dimension described by the call.
            let ok = unsafe {
                cr_windows_settings_chart(
                    data.as_ptr(),
                    4,
                    2,
                    2,
                    line,
                    23.0,
                    11.0,
                    days.as_mut_ptr(),
                    cells.as_mut_ptr(),
                    ticks.as_mut_ptr(),
                    5,
                    &mut result,
                )
            };
            assert_eq!(ok, 1);
            assert_eq!(result.slot, 11.5);
            assert_eq!(
                (days[0].center, days[1].left, days[1].center),
                (5.75, 11.5, 17.25)
            );
            let end = ticks[result.tick_count as usize - 1];
            assert_eq!(
                (end.value, end.y, end.label_top),
                (if line == 1 { 30.0 } else { 40.0 }, 0.0, 0.0)
            );
            assert_eq!(
                cells[1],
                if line == 1 {
                    11.0 * (1.0 - 25.0 / 30.0)
                } else {
                    11.0 * 25.0 / 40.0
                }
            );
        }
    }

    #[test]
    fn supports_empty_rows_and_refuses_inconsistent_cell_counts() {
        let mut ticks = [Tick::default(); 5];
        let mut result = Measure::default();
        // SAFETY: the empty slices may be null, and shorter output is rejected before any write.
        unsafe {
            assert_eq!(
                cr_windows_settings_chart(
                    core::ptr::null(),
                    0,
                    0,
                    3,
                    1,
                    0.0,
                    0.0,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    ticks.as_mut_ptr(),
                    5,
                    &mut result
                ),
                1
            );
            assert_eq!(result.tick_count, 2);
            assert_eq!(
                cr_windows_settings_chart(
                    core::ptr::null(),
                    1,
                    0,
                    3,
                    1,
                    0.0,
                    0.0,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    ticks.as_mut_ptr(),
                    5,
                    &mut result
                ),
                0
            );
        }
    }
}
