//! Horizontal geometry for the Windows activity timeline and its independent date axis.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Position {
    x: f64,
    left: f64,
    width: f64,
}

fn project(
    dates: &[i64],
    output: &mut [Position],
    start: i64,
    through: i64,
    width: f64,
    axis: bool,
) {
    let duration = through.abs_diff(start) as f64;
    let x = |date: i64| {
        if through <= start {
            width / 2.0
        } else if date <= start {
            width * 0.0
        } else if date >= through {
            width
        } else {
            width * (date.abs_diff(start) as f64 / duration)
        }
    };
    let Some(&first) = dates.first() else { return };
    let mut current = x(first);
    let mut previous = current;
    for (i, target) in output.iter_mut().enumerate() {
        let next = dates.get(i + 1).copied().map(x);
        let (left, span) = if axis {
            (
                current + 4.0,
                next.map_or(width - current - 4.0, |x| x - current - 8.0),
            )
        } else {
            let left = if i == 0 {
                0.0
            } else {
                (previous + current) / 2.0
            };
            let right = next.map_or(width, |x| (current + x) / 2.0);
            (left, right - left)
        };
        *target = Position {
            x: current,
            left,
            width: span.max(0.0),
        };
        previous = current;
        current = next.unwrap_or(current);
    }
}

/// # Safety
/// The UI thread lends initialized UTC tick values and a separate mutable output
/// buffer, aligned and valid for their declared element counts until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_timeline_positions(
    dates: *const i64,
    count: usize,
    start: i64,
    through: i64,
    width: f64,
    axis: u8,
    positions: *mut Position,
    capacity: usize,
) -> u8 {
    if !width.is_finite()
        || width < 0.0
        || axis > 1
        || capacity < count
        || count > isize::MAX as usize / size_of::<Position>()
    {
        return 0;
    }
    if count == 0 {
        return 1;
    }
    if dates.is_null() || positions.is_null() {
        return 0;
    }
    // SAFETY: length is bounded above, and alignment, validity and non-aliasing are provided by the caller.
    let (dates, output) = unsafe {
        (
            std::slice::from_raw_parts(dates, count),
            std::slice::from_raw_parts_mut(positions, count),
        )
    };
    project(dates, output, start, through, width, axis == 1);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_edges_meet_at_the_midpoint_even_with_missing_days() {
        let mut out = [Position::default(); 4];
        project(&[-1, 0, 8, 12], &mut out, 0, 10, 100.0, false);
        assert_eq!(
            out.map(|r| (r.left, r.width)),
            [(0.0, 0.0), (0.0, 40.0), (40.0, 50.0), (90.0, 10.0)]
        );
    }

    #[test]
    fn rightmost_axis_is_clipped_at_the_endpoint_and_zero_length_centers() {
        let mut out = [Position::default(); 2];
        project(&[0, 5], &mut out, 0, 5, 100.0, true);
        assert_eq!(
            out.map(|r| (r.x, r.left, r.width)),
            [(0.0, 4.0, 92.0), (100.0, 104.0, 0.0)]
        );
        project(&[0, 5], &mut out, 1, 1, 100.0, true);
        assert_eq!(out.map(|r| r.x), [50.0, 50.0]);
    }
}
