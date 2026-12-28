//! Off-screen GDI painting, GDI+ antialiased arcs and the native tray icon.
//! All handles are created and released on the UI thread. Stock handles are borrowed.
use super::super::model::{
    Area, ICON, Panel, accent, detail, icon_image, name, percent, scaled, text, wide,
};
use coderim_presentation::{
    ActivityArc, DesktopState, RingActivity, RingGradient, RingSample, RingStyle,
};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{COLORREF, HWND, RECT},
    Graphics::{Gdi::*, GdiPlus as plus},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    },
};
use windows_sys::core::w;

pub(super) struct Graphics(usize);

impl Graphics {
    pub fn start() -> Result<Self, String> {
        let mut token = 0;
        let startup = plus::GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..Default::default()
        };
        // SAFETY: GDI+ only writes the process-local startup token. No callbacks are supplied.
        let status = unsafe { plus::GdiplusStartup(&mut token, &startup, null_mut()) };
        if status == plus::Ok {
            Ok(Self(token))
        } else {
            Err(format!("GdiplusStartup failed ({status})"))
        }
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        // SAFETY: All windows and their graphics resources are destroyed first.
        unsafe { plus::GdiplusShutdown(self.0) };
    }
}

pub(super) struct Icon(pub HICON);
impl Icon {
    pub fn load(size: u32) -> Result<Self, String> {
        let icon = icon_image(ICON, size).ok_or("Invalid CodeRim icon")?;
        // SAFETY: Embedded data was sliced to a complete icon entry. LR_SHARED is
        // absent so this instance belongs to us until all tray/window users stop.
        let handle = unsafe {
            CreateIconFromResourceEx(
                icon.as_ptr(),
                icon.len() as u32,
                1,
                0x0003_0000,
                size as i32,
                size as i32,
                LR_DEFAULTCOLOR,
            )
        };
        if handle.is_null() {
            Err(super::failure("CreateIconFromResourceEx"))
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: This handle was created without LR_SHARED.
        unsafe { DestroyIcon(self.0) };
    }
}

pub(super) struct Object(pub HGDIOBJ);
impl Object {
    pub fn font(height: i32, weight: u32) -> Self {
        // SAFETY: Segoe UI is a terminated static string. The caller restores
        // previous selections before the owned font is dropped.
        Self(unsafe {
            CreateFontW(
                -height.max(1),
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                OUT_DEFAULT_PRECIS.into(),
                CLIP_DEFAULT_PRECIS.into(),
                CLEARTYPE_QUALITY.into(),
                0,
                w!("Segoe UI"),
            )
        })
    }

    pub fn handle(&self) -> HGDIOBJ {
        if self.0.is_null() {
            // SAFETY: Borrowed stock font, never passed to DeleteObject.
            unsafe { GetStockObject(DEFAULT_GUI_FONT) }
        } else {
            self.0
        }
    }
}
impl Drop for Object {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Only owned GDI objects are wrapped, with selections restored first.
            unsafe { DeleteObject(self.0) };
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    background: COLORREF,
    primary: COLORREF,
    secondary: COLORREF,
    track: COLORREF,
    contrast: bool,
}

fn rgb([r, g, b]: [u8; 3]) -> COLORREF {
    u32::from_le_bytes([r, g, b, 0])
}
fn argb(color: COLORREF) -> u32 {
    let [r, g, b, _] = color.to_le_bytes();
    u32::from_be_bytes([255, r, g, b])
}

impl Palette {
    fn system() -> Self {
        let mut flags = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        // SAFETY: SystemParametersInfoW receives storage for the exact structure it requests.
        unsafe {
            if SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                flags.cbSize,
                (&raw mut flags).cast(),
                0,
            ) != 0
                && flags.dwFlags & HCF_HIGHCONTRASTON != 0
            {
                return Self {
                    background: GetSysColor(COLOR_WINDOW),
                    primary: GetSysColor(COLOR_WINDOWTEXT),
                    secondary: GetSysColor(COLOR_WINDOWTEXT),
                    track: GetSysColor(COLOR_GRAYTEXT),
                    contrast: true,
                };
            }
        }
        Self {
            background: rgb([18, 20, 25]),
            primary: rgb([248, 249, 251]),
            secondary: rgb([179, 189, 202]),
            track: rgb([55, 61, 72]),
            contrast: false,
        }
    }
}

pub(super) struct Scene {
    pub state: Rc<DesktopState>,
    pub panel: Panel,
    pub motion: bool,
    pub dpi: u32,
    pub selected: usize,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Scene>>> = const { RefCell::new(None) };
    static PAINTED: Cell<bool> = const { Cell::new(false) };
    static ORIGIN: std::time::Instant = std::time::Instant::now();
}

pub(super) fn animate(state: &DesktopState, panel: Panel) -> bool {
    let gradient = state.ring_style == RingStyle::Gradient && state.animate_gradient;
    if !state.visible
        || state.reduce_motion
        || !state
            .rings
            .iter()
            .skip(panel.first)
            .take(panel.count)
            .any(|r| {
                r.activity != RingActivity::Idle
                    || (gradient && percent(r, state.remaining).is_some_and(|p| p > 0.))
            })
        || Palette::system().contrast
    {
        return false;
    }
    let mut allowed = 0_i32;
    // SAFETY: The system writes a single BOOL into the local variable.
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut allowed).cast(), 0) != 0
            && allowed != 0
    }
}

pub(super) fn present(hwnd: HWND, scene: Option<Scene>) {
    CURRENT.with(|s| *s.borrow_mut() = scene.map(Rc::new));
    PAINTED.set(false);
    // SAFETY: Thread-local window is alive for the whole call.
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

pub(super) fn painted() -> bool {
    PAINTED.get()
}

pub(super) fn paint(hwnd: HWND) {
    let scene = CURRENT.with(|s| s.borrow().clone());
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: This is called from WM_PAINT only. BeginPaint and EndPaint bracket
    // all painting, including the empty scene on initial window creation.
    unsafe {
        let target = BeginPaint(hwnd, &mut paint);
        if !target.is_null() {
            if let Some(scene) = scene {
                PAINTED.set(scene.render(target));
            }
            EndPaint(hwnd, &paint);
        }
    }
}

pub(super) fn label(
    dc: HDC,
    font: &Object,
    area: Area,
    value: &str,
    color: COLORREF,
    center: bool,
) {
    if area.width < 1 || area.height < 1 {
        return;
    }
    let mut rect = RECT {
        left: area.x,
        top: area.y,
        right: area.x + area.width,
        bottom: area.y + area.height,
    };
    let flags = DT_SINGLELINE
        | DT_VCENTER
        | DT_END_ELLIPSIS
        | DT_NOPREFIX
        | if center { DT_CENTER } else { DT_LEFT };
    let units = wide(value);
    // SAFETY: No DT_MODIFYSTRING. DrawTextW consumes the buffer synchronously.
    unsafe {
        let old = SelectObject(dc, font.handle());
        SetTextColor(dc, color);
        DrawTextW(dc, units.as_ptr(), -1, &mut rect, flags);
        SelectObject(dc, old);
    }
}

pub(super) fn draw_preview(dc: HDC, rect: RECT, sample: RingSample) -> bool {
    let palette = Palette::system();
    let side = (rect.bottom - rect.top).min(rect.right - rect.left);
    if side <= 0 {
        return false;
    }
    let area = Area {
        x: rect.left + (rect.right - rect.left - side) / 2,
        y: rect.top + (rect.bottom - rect.top - side) / 2,
        width: side,
        height: side,
    };
    // SAFETY: This DC belongs to the current owner-draw callback. The
    // solid brush lives through the fill and is never selected into the DC.
    unsafe {
        let background = Object(CreateSolidBrush(palette.background));
        if background.0.is_null() || FillRect(dc, &rect, background.0) == 0 {
            return false;
        }
        SetBkMode(dc, TRANSPARENT as i32);
    }
    let color = if palette.contrast {
        palette.primary
    } else {
        rgb(sample.color)
    };
    let gradient = sample
        .gradient
        .filter(|_| !palette.contrast)
        .map(|p| (p, 0.));
    let drawn = arc(
        dc,
        area,
        Some(f64::from(sample.percent)),
        palette.track,
        color,
        gradient,
        None,
    );
    let font = Object::font(side * 18 / 100, FW_SEMIBOLD);
    label(
        dc,
        &font,
        area,
        &format!("{}%", sample.percent),
        palette.primary,
        true,
    );
    drawn
}

fn arc(
    dc: HDC,
    area: Area,
    amount: Option<f64>,
    track: COLORREF,
    accent: COLORREF,
    angle: Option<(RingGradient, f32)>,
    activity: Option<ActivityArc>,
) -> bool {
    let mut graphics = null_mut();
    // SAFETY: All GDI+ handles are local to this call. Raw output handles are
    // only used after the creating function succeeds. No DC operations occur
    // until the associated Graphics has been released.
    unsafe {
        if plus::GdipCreateFromHDC(dc, &mut graphics) != plus::Ok {
            return false;
        }
        plus::GdipSetSmoothingMode(graphics, plus::SmoothingModeAntiAlias);
        let side = area.width as f32;
        let width = (side * 0.068).max(1.0);
        let inset = side * 0.15;
        let (x, y, size) = (
            area.x as f32 + inset,
            area.y as f32 + inset,
            side - inset * 2.0,
        );
        let mut ok = true;
        for (color, percent, gradient) in [(track, Some(100.0), None), (accent, amount, angle)] {
            let Some(percent) = percent.filter(|&p| p > 0.0) else {
                continue;
            };
            let mut pen = null_mut();
            if plus::GdipCreatePen1(argb(color), width, plus::UnitPixel, &mut pen) != plus::Ok {
                ok = false;
                continue;
            }
            if let Some((preset, phase)) = gradient {
                // One pen, clockwise 3-degree strokes. A small overlap keeps
                // antialiased adjacent segments joined on fractional scales.
                let sweep = percent.min(100.) as f32 * 3.6;
                for i in 0..(sweep / 3.).ceil() as u32 {
                    let start = i as f32 * 3.;
                    let tint = preset.sample(start / 360. + phase);
                    ok &= plus::GdipSetPenColor(pen, argb(rgb(tint))) == plus::Ok;
                    ok &= plus::GdipDrawArc(
                        graphics,
                        pen,
                        x,
                        y,
                        size,
                        size,
                        -90. + start,
                        (sweep - start).min(4.),
                    ) == plus::Ok;
                }
            } else if percent >= 100.0 {
                ok &= plus::GdipDrawEllipse(graphics, pen, x, y, size, size) == plus::Ok;
            } else {
                plus::GdipSetPenStartCap(pen, plus::LineCapRound);
                plus::GdipSetPenEndCap(pen, plus::LineCapRound);
                ok &=
                    plus::GdipDrawArc(graphics, pen, x, y, size, size, -90.0, percent as f32 * 3.6)
                        == plus::Ok;
            }
            plus::GdipDeletePen(pen);
        }
        if let Some(frame) = activity {
            let mut pen = null_mut();
            let alpha = (frame.opacity * 255.).round() as u32;
            let [r, g, b] = frame.color;
            let argb = u32::from_be_bytes([alpha as u8, r, g, b]);
            if plus::GdipCreatePen1(argb, (width * 0.5).max(1.), plus::UnitPixel, &mut pen)
                == plus::Ok
            {
                let gap = width * 1.2;
                let diameter = (size - 2. * gap).max(1.);
                if frame.sweep == 360. {
                    ok &=
                        plus::GdipDrawEllipse(graphics, pen, x + gap, y + gap, diameter, diameter)
                            == plus::Ok;
                } else {
                    plus::GdipSetPenStartCap(pen, plus::LineCapRound);
                    plus::GdipSetPenEndCap(pen, plus::LineCapRound);
                    ok &= plus::GdipDrawArc(
                        graphics,
                        pen,
                        x + gap,
                        y + gap,
                        diameter,
                        diameter,
                        frame.start as f32 - 90.,
                        frame.sweep as f32,
                    ) == plus::Ok;
                }
                plus::GdipDeletePen(pen);
            } else {
                ok = false;
            }
        }
        plus::GdipDeleteGraphics(graphics);
        ok
    }
}

impl Scene {
    fn render(&self, target: HDC) -> bool {
        let Area { width, height, .. } = self.panel.bounds;
        // SAFETY: All DCs and the compatible bitmap belong to this paint. We
        // restore the original bitmap before dropping ours. No uninitialized
        // pixel is copied when background filling fails.
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return false;
            }
            let bitmap = Object(CreateCompatibleBitmap(target, width, height));
            if bitmap.0.is_null() {
                DeleteDC(dc);
                return false;
            }
            let previous = SelectObject(dc, bitmap.0);
            let palette = Palette::system();
            let brush = Object(CreateSolidBrush(palette.background));
            let rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let result =
                !previous.is_null() && !brush.0.is_null() && FillRect(dc, &rect, brush.0) != 0;
            let mut ok = result;
            if result {
                SetBkMode(dc, TRANSPARENT as i32);
                ok &= self.draw(dc, palette);
                ok &= BitBlt(target, 0, 0, width, height, dc, 0, 0, SRCCOPY) != 0;
            }
            if !previous.is_null() {
                SelectObject(dc, previous);
            }
            DeleteDC(dc);
            ok
        }
    }

    fn draw(&self, dc: HDC, palette: Palette) -> bool {
        let step = self.panel.step;
        let number = Object::font(step * 23 / 100, FW_SEMIBOLD);
        let compact = Object::font(step * 19 / 100, FW_SEMIBOLD);
        let elapsed =
            (self.motion && !palette.contrast).then(|| ORIGIN.with(|t| t.elapsed().as_secs_f64()));
        let title = Object::font(scaled(14, self.dpi), FW_SEMIBOLD);
        let description = Object::font(scaled(12, self.dpi), FW_NORMAL);
        let margin = scaled(10, self.dpi);
        let mut success = true;
        let angle =
            (!palette.contrast && self.state.ring_style == RingStyle::Gradient).then(|| {
                let phase = if self.state.animate_gradient {
                    (elapsed.unwrap_or(0.) % 3.) as f32 / 3.
                } else {
                    0.
                };
                (self.state.gradient, phase)
            });
        for slot in 0..self.panel.count {
            let area = self.panel.ring_area(slot);
            let index = self.panel.first + slot;
            let ring = self.state.rings.get(index);
            let amount = ring.and_then(|r| percent(r, self.state.remaining));
            let accent = if palette.contrast {
                palette.primary
            } else {
                ring.map_or(palette.primary, |r| rgb(accent(self.state.ring_style, r)))
            };
            let mut activity = ring.and_then(|r| r.activity.arc(elapsed));
            if let Some(frame) = &mut activity
                && palette.contrast
            {
                let [r, g, b, _] = palette.primary.to_le_bytes();
                frame.color = [r, g, b];
            }
            success &= arc(dc, area, amount, palette.track, accent, angle, activity);
            let value = if ring.is_none() {
                "+".to_string()
            } else {
                amount.map_or_else(|| "–".into(), |p| format!("{p:.0}"))
            };
            label(
                dc,
                if activity.is_some() {
                    &compact
                } else {
                    &number
                },
                area,
                &value,
                palette.primary,
                true,
            );
            if !self.panel.expanded || (!self.panel.vertical && index != self.selected) {
                continue;
            }
            let mut rect = self.panel.detail_area(slot);
            rect.x += margin;
            rect.width -= 2 * margin;
            rect.height /= 2;
            let (heading, subheading) = match ring {
                Some(ring) => (name(&self.state, ring), detail(&self.state, ring)),
                None => (
                    "CodeRim".into(),
                    text(self.state.ko, "Connect a provider", "제공업체 연결").into(),
                ),
            };
            label(dc, &title, rect, &heading, palette.primary, false);
            rect.y += rect.height;
            label(
                dc,
                &description,
                rect,
                &subheading,
                palette.secondary,
                false,
            );
        }
        let button = |area: Area, caption: &str| {
            let rect = RECT {
                left: area.x + 2,
                top: area.y + 2,
                right: area.x + area.width - 2,
                bottom: area.y + area.height - 2,
            };
            // SAFETY: This brush and rectangle are used only during synchronous painting.
            let brush = Object(unsafe { CreateSolidBrush(palette.track) });
            if !brush.0.is_null() && !palette.contrast {
                unsafe {
                    FillRect(dc, &rect, brush.0);
                }
            }
            label(dc, &description, area, caption, palette.primary, true);
        };
        if let Some(preview) = self.panel.preview(&self.state, self.selected) {
            let inset = |area: Area| Area {
                x: area.x + margin,
                width: area.width - 2 * margin,
                ..area
            };
            label(
                dc,
                &title,
                inset(preview.title_area),
                &preview.title,
                palette.primary,
                false,
            );
            button(preview.button, preview.button_title);
            for (i, line) in preview.lines.iter().enumerate() {
                let area = inset(self.panel.preview_line(i));
                let color = if i == 0 {
                    palette.secondary
                } else {
                    palette.primary
                };
                label(dc, &description, area, line, color, false);
            }
        }
        if !self.state.privacy {
            for (i, row) in self
                .state
                .activity
                .iter()
                .take(self.panel.activity_count)
                .enumerate()
            {
                let mut area = self.panel.activity_area(i);
                area.x += margin;
                area.width -= 2 * margin;
                area.height /= 2;
                label(dc, &title, area, &row.title, palette.primary, false);
                area.y += area.height;
                label(
                    dc,
                    &description,
                    area,
                    &row.detail,
                    palette.secondary,
                    false,
                );
            }
        }
        for (area, title, _) in self.panel.controls(self.state.ko) {
            button(area, title);
        }
        success
    }
}
