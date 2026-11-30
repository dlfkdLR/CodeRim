//! Windows provider-ring geometry and color sampling, drawn by the native WPF compositor.
use core::f64::consts::{FRAC_PI_2, TAU};

const STEPS: usize = 120;
const OCEAN: &[u32] = &[0x54d9ff, 0x4a8dff, 0x777bff, 0x54d9ff];
const SUNSET: &[u32] = &[0xffca70, 0xff8c69, 0xf879bd, 0xffca70];
const SPECTRUM: &[u32] = &[0xff7c99, 0xffd46b, 0x77e3a4, 0x67c8ff, 0xb39aff, 0xff7c99];
const DEFAULT: &[u32] = &[0x52e5c5, 0x61a8ff, 0xba88ff, 0x52e5c5];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Stroke {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    kind: u32,
    rgb: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Frame {
    progress: Stroke,
    activity: Stroke,
    activity_opacity: f64,
    gradient_count: u32,
}

fn point(angle: f64, radius: f64) -> (f64, f64) {
    (22.0 + angle.cos() * radius, 22.0 + angle.sin() * radius)
}

fn arc(radius: f64, start: f64, fraction: f64) -> Stroke {
    if fraction <= 0.0 {
        return Stroke::default();
    }
    if fraction >= 1.0 {
        return Stroke {
            kind: 3,
            ..Stroke::default()
        };
    }
    let (x1, y1) = point(start, radius);
    let (x2, y2) = point(start + fraction * TAU, radius);
    Stroke {
        x1,
        y1,
        x2,
        y2,
        kind: if fraction > 0.5 { 2 } else { 1 },
        rgb: 0,
    }
}

fn color(palette: &[u32], position: f64) -> u32 {
    let p = ((position % 1.0 + 1.0) % 1.0) * (palette.len() - 1) as f64;
    let i = p as usize;
    let mix = p - i as f64;
    let component = |shift| {
        let a = ((palette[i] >> shift) & 255u32) as f64;
        let b = ((palette[i + 1] >> shift) & 255u32) as f64;
        (a + (b - a) * mix) as u32
    };
    component(16) << 16 | component(8) << 8 | component(0)
}

/// # Safety
/// Frame points to writable output. For a gradient, segments points to capacity
/// writable non-overlapping Strokes. Neither pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_windows_provider_ring(
    radius: f64,
    activity_radius: f64,
    rotation: f64,
    fraction: f64,
    gradient_phase: f64,
    activity_phase: f64,
    palette: u32,
    activity: u32,
    frame: *mut Frame,
    segments: *mut Stroke,
    capacity: u32,
) -> u8 {
    if frame.is_null()
        || palette > 4
        || activity > 3
        || !(0.0..=1.0).contains(&fraction)
        || ![
            radius,
            activity_radius,
            rotation,
            gradient_phase,
            activity_phase,
        ]
        .iter()
        .all(|v| v.is_finite())
    {
        return 0;
    }
    let n = if palette == 0 {
        0
    } else {
        (fraction * STEPS as f64).ceil() as usize
    };
    if n > 0 && (segments.is_null() || capacity < n as u32) {
        return 0;
    }
    let start = -FRAC_PI_2 + rotation;
    let mut result = Frame {
        gradient_count: n as u32,
        activity_opacity: 1.0,
        ..Frame::default()
    };
    if palette == 0 {
        result.progress = arc(radius, start, fraction);
    } else if n > 0 {
        let colors = match palette {
            2 => OCEAN,
            3 => SUNSET,
            4 => SPECTRUM,
            _ => DEFAULT,
        };
        let (mut x1, mut y1) = point(start, radius);
        for i in 0..n {
            let pos = i as f64 / STEPS as f64;
            let end = start + fraction.min((i + 1) as f64 / STEPS as f64) * TAU;
            let (x2, y2) = point(end, radius);
            let item = Stroke {
                x1,
                y1,
                x2,
                y2,
                kind: 0,
                rgb: color(colors, pos + gradient_phase),
            };
            // SAFETY: n is at most STEPS and no larger than the supplied capacity.
            unsafe {
                segments.add(i).write(item);
            }
            (x1, y1) = (x2, y2);
        }
    }
    match activity {
        1 => result.activity = arc(activity_radius, activity_phase * TAU, 0.25),
        2 | 3 => {
            result.activity.kind = 3;
            if activity == 3 {
                result.activity_opacity = 0.3 + 0.7 * (1.0 + (TAU * activity_phase).cos()) / 2.0;
            }
        }
        _ => {}
    }
    // SAFETY: the caller supplied a valid output and no borrowed data survives this call.
    unsafe {
        frame.write(result);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_gradient_closes_at_its_last_color_and_partial_segments_join() {
        let mut segments = [Stroke::default(); STEPS];
        let mut frame = Frame::default();
        // SAFETY: both outputs refer to live, independent stack buffers.
        let status = unsafe {
            cr_windows_provider_ring(
                20.0,
                14.0,
                0.0,
                1.0,
                0.0,
                0.5,
                3,
                3,
                &mut frame,
                segments.as_mut_ptr(),
                STEPS as u32,
            )
        };
        assert_eq!(status, 1);
        assert_eq!(frame.gradient_count, 120);
        assert_eq!(segments[0].rgb, SUNSET[0]);
        assert_eq!(segments[0].y1, 2.0);
        assert_eq!(frame.activity.kind, 3);
        assert_eq!(frame.activity_opacity, 0.3);
        for pair in segments.windows(2) {
            assert_eq!((pair[0].x2, pair[0].y2), (pair[1].x1, pair[1].y1));
        }
        assert_eq!(color(OCEAN, 1.0), color(OCEAN, 0.0));
        assert_eq!(color(SPECTRUM, -1.0), color(SPECTRUM, 0.0));
    }

    #[test]
    fn invalid_capacity_preserves_the_output_and_solid_does_not_require_a_buffer() {
        let mut frame = Frame {
            gradient_count: 48,
            ..Frame::default()
        };
        // SAFETY: on an invalid or empty gradient the null segment pointer is never dereferenced.
        unsafe {
            assert_eq!(
                cr_windows_provider_ring(
                    2.0,
                    1.0,
                    0.0,
                    1.0,
                    0.0,
                    0.0,
                    1,
                    0,
                    &mut frame,
                    core::ptr::null_mut(),
                    0
                ),
                0
            );
            assert_eq!(frame.gradient_count, 48);
            for (fraction, kind) in [(0.0, 0), (0.5, 1), (0.75, 2), (1.0, 3)] {
                assert_eq!(
                    cr_windows_provider_ring(
                        2.0,
                        1.0,
                        0.0,
                        fraction,
                        0.0,
                        0.0,
                        0,
                        1,
                        &mut frame,
                        core::ptr::null_mut(),
                        0
                    ),
                    1
                );
                assert_eq!(
                    (
                        frame.progress.kind,
                        frame.activity.kind,
                        frame.gradient_count
                    ),
                    (kind, 1, 0)
                );
            }
        }
    }
}
