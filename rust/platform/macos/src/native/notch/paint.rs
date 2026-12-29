use super::*;
use objc2_app_kit::{
    NSCompositingOperation, NSImage, NSStringDrawingOptions, NSStringNSExtendedStringDrawing,
};
use objc2_core_graphics::{
    CGBlendMode, CGColorSpace, CGGradient, CGLineCap, kCGColorSpaceLinearSRGB,
};

fn gradient(
    arc: &NSBezierPath,
    center: NSPoint,
    line: f64,
    preset: RingGradient,
    angle: f64,
) -> bool {
    let Some(graphics) = NSGraphicsContext::currentContext() else {
        return false;
    };
    // SAFETY: Core Graphics provides an immutable, process-wide sRGB name.
    // The source hex values have that profile even on a Display P3 screen.
    let Some(space) = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceLinearSRGB })) else {
        return false;
    };
    // SwiftUI mixes gradient stops in linear light.
    let linear = |v: u8| {
        let encoded = f64::from(v) / 255.;
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
    };
    let stops = preset.stops();
    let mut components = [[0_f64; 4]; 6];
    // AppKit's positive angles run counterclockwise from three o'clock.
    // Apply the single conversion here for the live ring and the preview.
    for (point, rgb) in components.iter_mut().zip(stops.iter().rev()) {
        *point = [linear(rgb[0]), linear(rgb[1]), linear(rgb[2]), 1.];
    }
    // SAFETY: Each preset has at most six RGBA stops. Core Graphics reads
    // the stated number of complete, contiguous quadruples at construction.
    let Some(gradient) = (unsafe {
        CGGradient::with_color_components(
            Some(&space),
            components.as_flattened().as_ptr(),
            std::ptr::null(),
            stops.len().min(components.len()),
        )
    }) else {
        return false;
    };
    let context = graphics.CGContext();
    let c = Some(&*context);
    CGContext::save_g_state(c);
    CGContext::begin_path(c);
    CGContext::set_line_width(c, line);
    CGContext::set_line_cap(c, CGLineCap::Round);
    CGContext::add_path(c, Some(&arc.CGPath()));
    CGContext::replace_path_with_stroked_path(c);
    CGContext::clip(c);
    context.draw_conic_gradient(Some(&gradient), center, std::f64::consts::FRAC_PI_2 - angle);
    CGContext::restore_g_state(c);
    true
}

pub(super) fn circle(center: NSPoint, radius: f64, line: f64, color: &NSColor) {
    let rect = Bounds::new(
        center.x - radius,
        center.y - radius,
        radius * 2.,
        radius * 2.,
    );
    let path = NSBezierPath::bezierPathWithOvalInRect(rect.into());
    path.setLineWidth(line);
    color.setStroke();
    path.stroke();
}

pub(super) fn draw_centered(value: &str, point: NSPoint, diameter: f64) {
    let text = NSString::from_str(value);
    let color = NSColor::whiteColor();
    let scale = if value.len() >= 4 { 0.23 } else { 0.28 };
    let font = NSFont::monospacedDigitSystemFontOfSize_weight((diameter * scale).max(8.), 0.23);
    // SAFETY: The only attributes are NSFont and NSColor, paired with their
    // documented keys. Both objects live until after the synchronous draw.
    unsafe {
        let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName],
            &[&font, &color],
        );
        let size = text.sizeWithAttributes(Some(&attributes));
        let pos = NSPoint::new(point.x - size.width * 0.5, point.y - size.height * 0.5);
        text.drawAtPoint_withAttributes(pos, Some(&attributes));
    }
}

pub(in crate::native) struct PreviewState {
    samples: [RingSample; 3],
    animate: bool,
    stopped: Cell<bool>,
    link: RefCell<Option<Retained<CADisplayLink>>>,
    #[cfg(debug_assertions)]
    pub(super) visibility_events: Cell<u64>,
}

define_class!(
    // SAFETY: Drawing takes place only on the AppKit thread. The sample
    // values are immutable and contain no reference to the actual accounts.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustRingPreview"]
    #[ivars = PreviewState]
    pub(in crate::native) struct Preview;

    impl Preview {
        #[unsafe(method(viewDidMoveToWindow))]
        fn moved(&self) {
            // SAFETY: Let NSView finish the move before changing observers.
            unsafe { let _:()=msg_send![super(self),viewDidMoveToWindow]; }
            self.observe_visibility();
        }
        #[unsafe(method(codeRimPreviewVisibility:))]
        fn visibility(&self, _: &objc2_foundation::NSNotification) {
            #[cfg(debug_assertions)]
            self.ivars().visibility_events.update(|n| n.wrapping_add(1));
            self.update_link();
        }
        #[unsafe(method(codeRimPreviewFrame:))]
        fn frame_tick(&self,link:&CADisplayLink) {
            if self.ivars().link.borrow().as_deref()==Some(link) {
                self.update_link();
                self.setNeedsDisplay(true);
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let rect=self.bounds();
            NSColor::blackColor().setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect,10.,10.).fill();
            let cell=rect.size.width/3.;
            let diameter=(rect.size.height-14.).min(cell-8.).max(1.);
            let line=diameter*15.5/117.;
            let radius=(diameter-line)/2.;
            let track=NSColor::colorWithWhite_alpha(0.21,1.);
            let phase = if self.ivars().link.borrow().is_some() {motion::gradient_phase(now())} else {0.};
            for (i, sample) in self.ivars().samples.iter().enumerate() {
                let point=NSPoint::new(cell*(i as f64+0.5),rect.size.height/2.);
                let [r,g,b]=sample.color.map(|c|f64::from(c)/255.);
                let tint=NSColor::colorWithSRGBRed_green_blue_alpha(r,g,b,1.);
                circle(point,radius,line,&track);
                arc(point,radius,diameter*8./117.,0.,f64::from(sample.percent)*3.6,&tint,sample.gradient.map(|g|(g,phase)));
                draw_centered(&format!("{}%",sample.percent),point,diameter);
            }
        }
    }
);

impl Preview {
    pub(in crate::native) fn new(
        mtm: MainThreadMarker,
        frame: NSRect,
        state: &DesktopState,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PreviewState {
            samples: state.ring_samples(),
            animate: state.animate_gradient && state.ring_style == RingStyle::Gradient,
            stopped: Cell::new(state.reduce_motion),
            link: RefCell::default(),
            #[cfg(debug_assertions)]
            visibility_events: Cell::default(),
        });
        // SAFETY: Designated NSView initializer with an in-bounds NSRect.
        let view: Retained<Self> = unsafe { msg_send![super(this),initWithFrame:frame] };
        view.setAccessibilityElement(true);
        view.setAccessibilityRole(Some(ns_string!("AXImage")));
        view.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{} · 25%, 60%, 90%",
            state.sample_title()
        ))));
        view
    }
}

pub(super) fn point((x, y): (f64, f64)) -> NSPoint {
    NSPoint::new(x, y)
}
pub(super) fn color(bytes: [u8; 3]) -> Retained<NSColor> {
    let [r, g, b] = bytes.map(|n| f64::from(n) / 255.);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.)
}
pub(super) fn white(alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(1., alpha)
}
pub(super) fn rounded(rect: Bounds, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect.into(), radius, radius)
}
pub(super) fn paint(alpha: f64, body: impl FnOnce(&CGContext)) {
    if alpha <= 0.001 {
        return;
    }
    if let Some(graphics) = NSGraphicsContext::currentContext() {
        let ctx = graphics.CGContext();
        CGContext::save_g_state(Some(&ctx));
        CGContext::set_alpha(Some(&ctx), alpha.min(1.));
        body(&ctx);
        CGContext::restore_g_state(Some(&ctx));
    }
}

pub(super) fn arc(
    center: NSPoint,
    radius: f64,
    line: f64,
    start: f64,
    sweep: f64,
    tint: &NSColor,
    gradient_style: Option<(RingGradient, f64)>,
) {
    if sweep <= 0. || radius <= 0. {
        return;
    }
    let arc = NSBezierPath::bezierPath();
    arc.setLineWidth(line);
    arc.setLineCapStyle(NSLineCapStyle::Round);
    arc.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
        center,
        radius,
        90. - start,
        90. - start - sweep.min(360.),
        true,
    );
    if !gradient_style.is_some_and(|(preset, angle)| gradient(&arc, center, line, preset, angle)) {
        tint.setStroke();
        arc.stroke();
    }
}

/// Tint only the drawn image's alpha mask. A template SVG is usually black
/// and would otherwise disappear when drawn directly onto a black rail.
pub(super) fn image(mark: &NSImage, center: NSPoint, diameter: f64, angle: f64) {
    let Some(graphics) = NSGraphicsContext::currentContext() else {
        return;
    };
    let ctx = graphics.CGContext();
    let c = Some(&*ctx);
    let size = mark.size();
    let factor = diameter / size.width.max(size.height).max(1.);
    let (w, h) = (size.width * factor, size.height * factor);
    let frame = Bounds::new(-w / 2., -h / 2., w, h);
    CGContext::save_g_state(c);
    CGContext::translate_ctm(c, center.x, center.y);
    CGContext::rotate_ctm(c, angle);
    // SAFETY: A synchronous isolated layer with no auxiliary dictionary.
    unsafe {
        CGContext::begin_transparency_layer_with_rect(c, frame.into(), None);
    }
    mark.drawInRect_fromRect_operation_fraction(
        frame.into(),
        NSRect::ZERO,
        NSCompositingOperation::SourceOver,
        1.,
    );
    CGContext::set_blend_mode(c, CGBlendMode::SourceIn);
    NSColor::whiteColor().setFill();
    NSBezierPath::fillRect(frame.into());
    CGContext::end_transparency_layer(c);
    CGContext::restore_g_state(c);
}
pub(super) fn symbol(name: &str, center: NSPoint, size: f64, angle: f64) {
    if let Some(mark) =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
    {
        image(&mark, center, size, angle);
    }
}
pub(super) fn logo(mtm: MainThreadMarker, id: &str, center: NSPoint, diameter: f64) {
    // Fetch one template per design size, never per animation frame.
    if let Some(mark) = super::super::brand::logo(mtm, id, 24) {
        image(&mark, center, diameter, 0.);
    } else {
        let letter = id.chars().next().unwrap_or('+').to_uppercase().to_string();
        draw_centered(&letter, center, diameter * 2.7);
    }
}

#[derive(PartialEq)]
pub(super) struct Text {
    string: Retained<NSString>,
    attrs: Retained<NSDictionary<NSString, AnyObject>>,
}
impl Text {
    pub fn new(title: &str, size: f64, weight: f64, tint: &NSColor, numeric: bool) -> Self {
        let font = if numeric {
            NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)
        } else {
            NSFont::systemFontOfSize_weight(size, weight)
        };
        // SAFETY: Both AppKit attribute values match their declared keys and
        // the dictionary retains the font and color throughout drawing.
        let attrs = unsafe {
            NSDictionary::<NSString, AnyObject>::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[&font, tint],
            )
        };
        Self {
            string: NSString::from_str(title),
            attrs,
        }
    }
    fn options() -> NSStringDrawingOptions {
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::UsesFontLeading
    }
    pub fn size(&self) -> NSSize {
        // SAFETY: The immutable attribute set was built by Text::new.
        unsafe { self.string.sizeWithAttributes(Some(&self.attrs)) }
    }
    pub fn height(&self, width: f64) -> f64 {
        // SAFETY: Identical font, line fragments and width as in draw().
        unsafe {
            self.string
                .boundingRectWithSize_options_attributes_context(
                    NSSize::new(width.max(1.), 1e6),
                    Self::options(),
                    Some(&self.attrs),
                    None,
                )
                .size
                .height
                .ceil()
        }
    }
    pub fn draw(&self, frame: Bounds) {
        // SAFETY: Same immutable attributed text used for measurement.
        unsafe {
            self.string.drawWithRect_options_attributes_context(
                frame.into(),
                Self::options() | NSStringDrawingOptions::TruncatesLastVisibleLine,
                Some(&self.attrs),
                None,
            );
        }
    }
    pub fn centered(&self, x: f64, y: f64, max_width: f64) {
        let size = self.size();
        let scale = (max_width / size.width.max(1.)).min(1.);
        let Some(graphics) = NSGraphicsContext::currentContext() else {
            return;
        };
        let ctx = graphics.CGContext();
        let c = Some(&*ctx);
        CGContext::save_g_state(c);
        CGContext::translate_ctm(c, x, y);
        CGContext::scale_ctm(c, scale, scale);
        // SAFETY: AppKit owns the font and color inside the dictionary.
        unsafe {
            self.string.drawAtPoint_withAttributes(
                NSPoint::new(-size.width / 2., -size.height / 2.),
                Some(&self.attrs),
            );
        }
        CGContext::restore_g_state(c);
    }
}

/// Canonical path in stack coordinates. k is the cubic quarter-circle
/// approximation. The inverse flare remains tangent to the screen bezel.
pub(super) fn silhouette(p: Layout, s: Shape) -> Retained<NSBezierPath> {
    let path = NSBezierPath::bezierPath();
    let pt = |u: f64, v: f64| point(p.point(s.start + u, v));
    let (l, d, c, r) = (s.length, s.depth, s.curl, s.corner);
    let k = 0.5522847498307936;
    path.moveToPoint(pt(0., 0.));
    path.curveToPoint_controlPoint1_controlPoint2(pt(c, c), pt(k * c, 0.), pt(c, c - k * c));
    path.lineToPoint(pt(c, d - r));
    path.curveToPoint_controlPoint1_controlPoint2(
        pt(c + r, d),
        pt(c, d - r + k * r),
        pt(c + r - k * r, d),
    );
    path.lineToPoint(pt(l - c - r, d));
    path.curveToPoint_controlPoint1_controlPoint2(
        pt(l - c, d - r),
        pt(l - c - r + k * r, d),
        pt(l - c, d - r + k * r),
    );
    path.lineToPoint(pt(l - c, c));
    path.curveToPoint_controlPoint1_controlPoint2(
        pt(l, 0.),
        pt(l - c, c - k * c),
        pt(l - k * c, 0.),
    );
    path.closePath();
    path
}

impl Preview {
    pub(super) fn running(&self) -> bool {
        self.ivars().link.borrow().is_some()
    }

    pub(in crate::native) fn set_motion_stopped(&self, stop: bool) {
        if self.ivars().stopped.replace(stop) != stop {
            self.observe_visibility();
        } else {
            self.update_link();
        }
        self.setNeedsDisplay(true);
    }

    fn observe_visibility(&self) {
        let center = objc2_foundation::NSNotificationCenter::defaultCenter();
        // SAFETY: Both notification senders are main-thread AppKit views.
        // Detachment or suspension removes both registrations. Occlusion
        // and scrolling stop only the link so visibility can recover.
        unsafe {
            center.removeObserver(self);
            if self.ivars().animate
                && !self.ivars().stopped.get()
                && let Some(window) = self.window()
            {
                center.addObserver_selector_name_object(
                    self,
                    sel!(codeRimPreviewVisibility:),
                    Some(objc2_app_kit::NSWindowDidChangeOcclusionStateNotification),
                    Some(&window),
                );
                if let Some(scroll) = self.enclosingScrollView() {
                    let clip = scroll.contentView();
                    clip.setPostsBoundsChangedNotifications(true);
                    center.addObserver_selector_name_object(
                        self,
                        sel!(codeRimPreviewVisibility:),
                        Some(objc2_app_kit::NSViewBoundsDidChangeNotification),
                        Some(&clip),
                    );
                }
            }
        }
        self.update_link();
    }

    fn update_link(&self) {
        let exposed = self.window().is_some_and(|w| {
            w.isVisible()
                && w.occlusionState()
                    .contains(objc2_app_kit::NSWindowOcclusionState::Visible)
        });
        self.apply_visibility(exposed);
    }

    pub(super) fn apply_visibility(&self, exposed: bool) {
        let state = self.ivars();
        let running = exposed
            && state.animate
            && !state.stopped.get()
            && !self.isHiddenOrHasHiddenAncestor()
            // An unclipped NSView can report a nonempty visibleRect entirely
            // outside its own bounds after scrolling past the preview.
            && Bounds::from(self.visibleRect()).intersection(self.bounds().into()).is_some()
            && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        if !running {
            if let Some(link) = state.link.take() {
                link.invalidate();
            }
        } else if state.link.borrow().is_none() {
            // SAFETY: Selector and link both belong to this NSView. Visibility
            // observers above cancel it whenever the preview leaves the screen.
            unsafe {
                let link = self.displayLinkWithTarget_selector(self, sel!(codeRimPreviewFrame:));
                link.setPreferredFrameRateRange(CAFrameRateRange {
                    minimum: 30.,
                    maximum: 30.,
                    preferred: 30.,
                });
                link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
                state.link.replace(Some(link));
            }
        }
    }
}
