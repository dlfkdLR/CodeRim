//! Read only the offscreen AppKit backing bitmap, never the desktop.
//! Use the same 1° ring samples and 128/255 icon threshold as macOS-recheck.
use super::*;
use coderim_presentation::RingGradient;
use objc2_app_kit::{NSBitmapImageRep, NSColorRenderingIntent, NSColorSpace};

struct Bitmap {
    image: Retained<NSBitmapImageRep>,
    scale: f64,
}
impl Bitmap {
    fn new(view: &NSView) -> Result<Self, String> {
        Self::capture(view, None)
    }

    fn capture(view: &NSView, requested: Option<f64>) -> Result<Self, String> {
        let rect = view.bounds();
        let mut bitmap_rect = rect;
        if let Some(scale) = requested {
            // AppKit allocates pixels at the window's backing scale. Keep the
            // view's point size so AppKit draws the symbol at the requested density.
            let backing = view
                .window()
                .ok_or("Missing control window")?
                .backingScaleFactor();
            let ratio = scale / backing;
            bitmap_rect.size.width *= ratio;
            bitmap_rect.size.height *= ratio;
        }
        let image = view
            .bitmapImageRepForCachingDisplayInRect(bitmap_rect)
            .ok_or("No NSBitmapImageRep")?;
        if let Some(scale) = requested {
            require(
                image.pixelsWide() as f64 == rect.size.width * scale
                    && image.pixelsHigh() as f64 == rect.size.height * scale,
                &format!("Expected {scale}x control bitmap"),
            )?;
            image.setSize(rect.size);
        }
        view.cacheDisplayInRect_toBitmapImageRep(rect, &image);
        let image = image
            .bitmapImageRepByConvertingToColorSpace_renderingIntent(
                &NSColorSpace::sRGBColorSpace(),
                NSColorRenderingIntent::Default,
            )
            .ok_or("Could not read sRGB bitmap")?;
        require(
            image.bitsPerSample() == 8 && matches!(image.samplesPerPixel(), 3 | 4),
            "Expected 8-bit RGB",
        )?;
        let scale = image.pixelsWide() as f64 / rect.size.width;
        Ok(Self { image, scale })
    }
    fn rgb(&self, (x, y): (f64, f64)) -> [i32; 3] {
        let x = (x * self.scale).floor() as isize;
        let y = self.image.pixelsHigh() - 1 - (y * self.scale).floor() as isize;
        if x < 0 || x >= self.image.pixelsWide() || y < 0 || y >= self.image.pixelsHigh() {
            return [0; 3];
        }
        let mut pixel = [0usize; 4];
        // SAFETY: The sRGB bitmap was validated to have at most four
        // channels. Coordinates are in bounds and the array is writable.
        unsafe {
            self.image
                .getPixel_atX_y(std::ptr::NonNull::from(&mut pixel[0]), x, y)
        };
        [pixel[0] as i32, pixel[1] as i32, pixel[2] as i32]
    }
    fn band(&self, layout: Layout) -> Band {
        let (x, y) = layout.ring_center(0, 0.);
        let r = 19.075 * layout.scale;
        std::array::from_fn(|i| {
            let a = (i as f64).to_radians();
            self.rgb((x + r * a.sin(), y + r * a.cos()))
        })
    }
}
type Band = [[i32; 3]; 360];
fn phase(a: &Band, b: &Band) -> usize {
    (0..360)
        .min_by_key(|&offset| {
            let mut distance = 0;
            for (i, left) in a.iter().enumerate() {
                let right = b[(i + offset) % 360];
                for c in 0..3 {
                    distance += (left[c] - right[c]).pow(2);
                }
            }
            distance
        })
        .unwrap_or(0)
}
fn gradient(shell: &Shell, state: &mut DesktopState) -> Result<(), String> {
    let n = &shell.notch;
    state.ring_style = RingStyle::Gradient;
    state.animate_gradient = true;
    state.rings[0].used_percent = Some(100.);
    state.remaining = false;
    let reduced = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    for palette in [
        RingGradient::Aurora,
        RingGradient::Ocean,
        RingGradient::Sunset,
        RingGradient::Spectrum,
    ] {
        state.gradient = palette;
        shell.apply(DesktopState {
            visible: false,
            ..state.clone()
        });
        shell.apply(state.clone());
        let p = n.layout().ok_or("No gradient frame")?;
        let reference: Band =
            std::array::from_fn(|i| palette.sample(i as f32 / 360.).map(i32::from));
        let mut band = None;
        let mut phases = Vec::new();
        for step in 0..=6 {
            n.present_frame(step as f64 * 0.5);
            let sample = autoreleasepool(|_| Bitmap::new(&n.surface).map(|b| b.band(p)))?;
            let first = band.get_or_insert(sample);
            let rotation = phase(first, &sample);
            phases.push(rotation);
            let expected = if reduced { 0 } else { step * 60 };
            let error = (rotation + 360 - expected) % 360;
            require(
                error.min(360 - error) <= 2,
                &format!("{palette:?} offset {rotation} at step {step}"),
            )?;
        }
        let offset = phase(&reference, &band.ok_or("No gradient samples")?);
        println!("PASS {palette:?} phases {phases:?} origin {offset}°");
        require(
            offset.min(360 - offset) <= 2,
            "Gradient origin or color order",
        )?;
    }
    Ok(())
}
pub(super) fn check(shell: &Shell) -> Result<(), String> {
    let mut state = DesktopState {
        edge: Edge::Right,
        size: Size::Medium,
        hover: false,
        reduce_motion: false,
        ..trio()
    };
    gradient(shell, &mut state)?;
    crate::native::notch::checks::links(shell, &state)?;
    controls(shell, &mut state)?;
    confirmed_labels(shell, &mut state)
}

fn controls(shell: &Shell, state: &mut DesktopState) -> Result<(), String> {
    let n = &shell.notch;
    state.ring_style = RingStyle::Usage;
    state.animate_gradient = false;
    state.controls = Controls::Trailing;
    shell.apply(DesktopState {
        visible: false,
        ..state.clone()
    });
    shell.apply(state.clone());
    let p = n.layout().ok_or("Missing control scene")?;
    let (along, inward) = p.orb(p.leading);
    let gear = point(p.point(along, inward));
    let account = point(p.control(p.leading, true).mid());
    let side = p.control(p.leading, false).width / 2.;
    let corner = point(p.point(along + side - 1., inward + side - 1.));
    n.inspect(corner, state);
    require(
        n.panel.ignoresMouseEvents() && n.surface.hitTest(corner).is_none(),
        "Gear corner claimed pointer input",
    )?;
    n.inspect(gear, state);
    let t = n
        .surface
        .ivars()
        .borrow()
        .as_ref()
        .ok_or("No controls")?
        .time;
    if !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        n.present_frame(t + 0.079);
        require(
            n.surface.hitTest(account).is_none()
                && target(shell, "Accounts and providers").is_err(),
            "Transparent delayed account control became clickable",
        )?;
        n.inspect(account, state);
        require(
            n.panel.ignoresMouseEvents(),
            "Surface accepted transparent account control",
        )?;
        n.inspect(gear, state);
    }
    n.present_frame(t + 0.71);
    require(
        n.surface.hitTest(account).is_some() && target(shell, "Accounts and providers").is_ok(),
        "Exposed account control missing",
    )?;
    for scale in [1., 2.] {
        let bitmap = Bitmap::capture(&n.surface, Some(scale))?;
        let widths = control_widths(&bitmap, p);
        require(
            widths.iter().all(|&w| (17.5 - w).abs() <= 1.),
            &format!("Settled medium gear/account widths {widths:?} at {scale}x"),
        )?;
        println!(
            "PASS gear/account widths {widths:?}pt at {scale}x, delayed account and transparent corner"
        );
    }
    Ok(())
}

fn control_widths(bitmap: &Bitmap, p: Layout) -> [f64; 2] {
    [(180, 218), (218, 270)].map(|(start, end)| {
        let mut min = 112;
        let mut max = 0;
        for u in start * 2..end * 2 {
            for v in 42..112 {
                let at = p.point(
                    p.anchor + (f64::from(u) + 0.5) / 2.,
                    (f64::from(v) + 0.5) / 2.,
                );
                if bitmap.rgb(at).into_iter().all(|c| c >= 128) {
                    min = min.min(v);
                    max = max.max(v);
                }
            }
        }
        f64::from((max - min + 1).max(0)) / 2.
    })
}

fn confirmed_labels(shell: &Shell, state: &mut DesktopState) -> Result<(), String> {
    let n = &shell.notch;
    let label_mask = |p: Layout| -> Result<Vec<bool>, String> {
        let bitmap = Bitmap::new(&n.surface)?;
        let (x, y) = p.ring_center(0, 0.);
        let mut mask = Vec::new();
        for row in 50..112 {
            for column in -62..62 {
                let at = (
                    x + (f64::from(column) + 0.5) / 2.,
                    y - (f64::from(row) + 0.5) / 2.,
                );
                mask.push(bitmap.rgb(at).into_iter().all(|v| v >= 128));
            }
        }
        Ok(mask)
    };
    for (value, elapsed) in [(90., 0.2244), (0., 0.4283)] {
        state.rings[0].used_percent = Some(60.);
        shell.apply(DesktopState {
            visible: false,
            ..state.clone()
        });
        shell.apply(state.clone());
        let p = n.layout().ok_or("No reading layout")?;
        let before = label_mask(p)?;
        let ring = &mut state.rings[0];
        ring.used_percent = Some(value);
        ring.detail = format!("{value}% used");
        ring.card.limits[0].used_percent = Some(value);
        ring.card.limits[0].reading = coderim_presentation::notch::percent_pair(value, false);
        shell.apply(state.clone());
        let t = n
            .surface
            .ivars()
            .borrow()
            .as_ref()
            .ok_or("No reading scene")?
            .time;
        n.present_frame(t + elapsed);
        let middle = label_mask(p)?;
        let _ = target(shell, &format!("{value}% used"))?;
        n.present_frame(t + 2.);
        let settled = label_mask(p)?;
        require(
            middle != before && middle == settled && middle.iter().any(|&v| v),
            &format!("Interpolated digits at {elapsed}s on the way to {value}%"),
        )?;
    }
    println!("PASS confirmed 90% at 224.4ms and 0% at 428.3ms, pixel masks and accessibility");
    Ok(())
}
