//! Project traced Apple artwork into a native SwiftUI shape rectangle.
use core::slice;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    x: f64,
    y: f64,
}

/// # Safety
/// The host supplies separate, aligned point arrays with exactly count slots.
/// The destination may be uninitialized and becomes fully initialized on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_project_glyph_points(
    points: *const Point,
    output: *mut Point,
    count: usize,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> u8 {
    if points.is_null() || output.is_null() || !(1..=8192).contains(&count) {
        return 0;
    }
    let source = unsafe { slice::from_raw_parts(points, count) };
    for (index, p) in source.iter().enumerate() {
        // SAFETY: the unique output buffer has count slots; every iteration writes one.
        unsafe {
            output.add(index).write(Point {
                x: x + p.x * w,
                y: y + p.y * h,
            })
        };
    }
    1
}
