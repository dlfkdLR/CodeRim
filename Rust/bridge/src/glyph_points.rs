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

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod artwork {
    use super::Point;

    // Each table starts with a u32 point offset, then (first, count) u16 pairs
    // for its marks and contours. The binary64 point pairs are eight-byte aligned.
    const COMMON_MARKS: usize = 2;
    #[repr(align(8))]
    struct Aligned<const N: usize>([u8; N]);
    // dyld protects this segment after loading. Keeping phone art here avoids
    // allocating an additional 16 KiB __TEXT page in the app and the widget.
    #[cfg_attr(target_os = "ios", unsafe(link_section = "__DATA_CONST,__const"))]
    static COMMON: Aligned<{ include_bytes!("glyph_artwork_common.bin").len() }> =
        Aligned(*include_bytes!("glyph_artwork_common.bin"));
    #[cfg(target_os = "macos")]
    static DESKTOP: Aligned<{ include_bytes!("glyph_artwork_desktop.bin").len() }> =
        Aligned(*include_bytes!("glyph_artwork_desktop.bin"));

    struct Glyph {
        table: &'static [u8],
        marks: usize,
        index: usize,
    }

    impl Glyph {
        fn get(glyph: u8) -> Option<Self> {
            let index = usize::from(glyph);
            if index < COMMON_MARKS {
                return Some(Self {
                    table: &COMMON.0,
                    marks: COMMON_MARKS,
                    index,
                });
            }
            #[cfg(target_os = "macos")]
            if index < 11 {
                return Some(Self {
                    table: &DESKTOP.0,
                    marks: 9,
                    index: index - COMMON_MARKS,
                });
            }
            None
        }

        fn entry(&self, index: usize) -> (usize, u16) {
            let i = 4 + index * 4;
            (
                usize::from(u16::from_le_bytes([self.table[i], self.table[i + 1]])),
                u16::from_le_bytes([self.table[i + 2], self.table[i + 3]]),
            )
        }
    }

    #[repr(C)]
    pub struct Contour {
        points: *const Point,
        count: usize,
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn cr_glyph_contour_count(glyph: u8) -> u16 {
        Glyph::get(glyph).map_or(0, |g| g.entry(g.index).1)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn cr_glyph_contour(glyph: u8, contour: u16) -> Contour {
        let empty = Contour {
            points: core::ptr::null(),
            count: 0,
        };
        let Some(g) = Glyph::get(glyph) else {
            return empty;
        };
        let (first, count) = g.entry(g.index);
        if contour >= count {
            return empty;
        }
        let (point, count) = g.entry(g.marks + first + usize::from(contour));
        let base = u32::from_le_bytes([g.table[0], g.table[1], g.table[2], g.table[3]]) as usize;
        let start = base + point * size_of::<Point>();
        let count = usize::from(count);
        let Some(bytes) = g.table.get(start..start + count * size_of::<Point>()) else {
            return empty;
        };
        Contour {
            points: bytes.as_ptr().cast(),
            count,
        }
    }
}
