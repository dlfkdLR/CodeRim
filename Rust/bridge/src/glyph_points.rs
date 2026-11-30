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

#[cfg(target_os = "macos")]
mod artwork {
    use super::Point;

    const MARK_COUNT: usize = 11;
    // pack.py stores a u32 point-table offset, a (first,count) u16 pair per
    // glyph and contour, then aligned CGPoint pairs. Supported Macs are little-endian.
    #[repr(align(8))]
    struct Aligned<const N: usize>([u8; N]);
    static DATA: Aligned<{ include_bytes!("glyph_artwork.bin").len() }> =
        Aligned(*include_bytes!("glyph_artwork.bin"));

    fn entry(index: usize) -> (usize, u16) {
        let i = 4 + index * 4;
        (
            usize::from(u16::from_le_bytes([DATA.0[i], DATA.0[i + 1]])),
            u16::from_le_bytes([DATA.0[i + 2], DATA.0[i + 3]]),
        )
    }

    #[repr(C)]
    pub struct Contour {
        points: *const Point,
        count: usize,
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn cr_glyph_contour_count(glyph: u8) -> u16 {
        if usize::from(glyph) >= MARK_COUNT {
            return 0;
        }
        entry(usize::from(glyph)).1
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn cr_glyph_contour(glyph: u8, contour: u16) -> Contour {
        let empty = Contour {
            points: core::ptr::null(),
            count: 0,
        };
        if usize::from(glyph) >= MARK_COUNT {
            return empty;
        }
        let (first, count) = entry(usize::from(glyph));
        if contour >= count {
            return empty;
        }
        let (point, count) = entry(MARK_COUNT + first + usize::from(contour));
        let base = u32::from_le_bytes([DATA.0[0], DATA.0[1], DATA.0[2], DATA.0[3]]) as usize;
        let start = base + point * size_of::<Point>();
        let count = usize::from(count);
        let Some(bytes) = DATA.0.get(start..start + count * size_of::<Point>()) else {
            return empty;
        };
        Contour {
            points: bytes.as_ptr().cast(),
            count,
        }
    }
}
