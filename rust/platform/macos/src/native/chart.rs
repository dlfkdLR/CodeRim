//! Native chart rendering with one focusable view per interval. Geometry,
//! hit-testing, labels and VoiceOver all refer to the same immutable points.
use coderim_presentation::{
    Chart, DesktopAction, count,
    usage::{self, PlotStyle},
};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSBezierPath, NSColor, NSEvent, NSEventModifierFlags, NSView, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

use super::button::{Button, Click};
use std::cell::Cell;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Axis {
    #[default]
    Tap,
    Across,
    Scroll,
}

impl Axis {
    fn lock(self, dx: f64, dy: f64) -> Self {
        if self != Self::Tap || dx.abs().max(dy.abs()) < 4. {
            return self;
        }
        if dx.abs() > dy.abs() {
            Self::Across
        } else {
            Self::Scroll
        }
    }
}

#[derive(Clone, Copy)]
struct Gesture {
    start: NSPoint,
    scroll_y: f64,
    axis: Axis,
}

fn interval(x: f64, width: f64, n: usize) -> Option<usize> {
    if !x.is_finite() || width <= 0. || !width.is_finite() || n == 0 || !(0. ..=width).contains(&x)
    {
        return None;
    }
    Some(((x / width * n as f64).floor() as usize).min(n - 1))
}

pub(super) fn tint(index: usize) -> Retained<NSColor> {
    match index {
        0 => NSColor::controlAccentColor(),
        1 => NSColor::systemOrangeColor(),
        2 => NSColor::systemGreenColor(),
        3 => NSColor::systemPinkColor(),
        4 => NSColor::systemTealColor(),
        5 => NSColor::systemYellowColor(),
        _ => NSColor::systemGrayColor(),
    }
}

pub(super) fn scale(chart: &usage::Chart) -> (i128, i128) {
    let largest = chart
        .points
        .iter()
        .filter_map(|point| {
            let values = point.values.as_ref()?;
            if chart.style == PlotStyle::Lines {
                values.iter().copied().max()
            } else {
                Some(
                    values
                        .iter()
                        .fold(0_i128, |sum, &value| sum.saturating_add(value)),
                )
            }
        })
        .max()
        .unwrap_or(0)
        .max(1);
    ticks(largest)
}

// Round the interval itself so the grid and the label at every line
// represent exactly the same integer. Keep a baseline for empty days.
fn ticks(largest: i128) -> (i128, i128) {
    let n = largest.max(1);
    let target = (n - 1) / 4 + 1;
    let decade = 10_i128.pow(target.ilog10());
    let step = [
        decade,
        decade.saturating_mul(2),
        decade.saturating_mul(5) / 2,
        decade.saturating_mul(5),
        decade.saturating_mul(10),
    ]
    .into_iter()
    .find(|&v| v >= target)
    .unwrap_or(target);
    let divisions = (n - 1) / step + 1;
    (step.saturating_mul(divisions), divisions)
}

#[test]
fn grid_uses_distinct_integer_intervals_even_when_empty() {
    assert_eq!(ticks(0), (1, 1));
    assert_eq!(ticks(3), (3, 3));
    assert_eq!(ticks(1000), (1000, 4));
    assert_eq!(ticks(1200), (1500, 3));
    assert_eq!(ticks(2000), (2000, 4));
    for n in [
        0,
        1,
        7,
        11,
        85,
        901,
        123456,
        i128::from(i64::MAX),
        i128::MAX,
    ] {
        let (top, steps) = ticks(n);
        assert!(top >= n && top >= steps && (1..=4).contains(&steps));
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn fill(area: NSRect, radius: f64, color: &NSColor) {
    color.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius).fill();
}

pub(super) struct Scene {
    chart: usage::Chart,
    scale: (i128, i128),
    gesture: Cell<Option<Gesture>>,
    preview: Cell<Option<usize>>,
}

impl Scene {
    fn draw(&self, size: NSSize) {
        let chart = &self.chart;
        let points = &chart.points;
        if points.is_empty() {
            return;
        }
        let top = size.height - 8.;
        let step = size.width / points.len() as f64;
        let guide = NSColor::separatorColor();
        let contrast = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
        let (max, divisions) = self.scale;
        for i in 0..=divisions {
            let y = 4. + top * i as f64 / divisions as f64;
            fill(
                rect(0., y.floor(), size.width, if contrast { 1. } else { 0.5 }),
                0.,
                &guide,
            );
        }
        let center = |i: usize| step * (i as f64 + 0.5);
        let height = |value: i128| top * value.max(0) as f64 / max as f64;
        let palette: Vec<_> = if chart.style == PlotStyle::Cost {
            vec![NSColor::systemGreenColor()]
        } else {
            chart.series.iter().map(|s| tint(s.tint)).collect()
        };
        let accent = tint(0);
        let bar_width = (step * 0.55).clamp(0.75, 76.);
        let selected = self
            .preview
            .get()
            .or_else(|| points.iter().position(|p| p.selected));
        for (i, point) in points.iter().enumerate() {
            let x = center(i);
            if selected == Some(i) {
                fill(
                    rect(x - step * 0.5, 1., step, size.height - 2.),
                    3.,
                    &accent.colorWithAlphaComponent(0.13),
                );
            }
            let Some(values) = &point.values else {
                // A missing price is a gap; it must not be drawn as a zero.
                let w = (step * 0.6).min(12.);
                fill(
                    rect(x - w / 2., 7., w, 2.),
                    1.,
                    &NSColor::secondaryLabelColor(),
                );
                continue;
            };
            if chart.style != PlotStyle::Lines {
                let mut y = 4.;
                for (idx, value) in values.iter().enumerate() {
                    if *value <= 0 {
                        continue;
                    }
                    let h = height(*value);
                    let radius = 2_f64.min(bar_width / 2.).min(h / 2.);
                    let color = palette.get(idx).unwrap_or(&accent);
                    let area = rect(x - bar_width * 0.5, y, bar_width, h.max(0.6));
                    fill(area, radius, color);
                    if contrast && y > 4. {
                        fill(
                            rect(area.origin.x, y, bar_width, 1.),
                            0.,
                            &NSColor::windowBackgroundColor(),
                        );
                    }
                    y += h;
                }
            }
            if point.partial {
                fill(rect(x - 2., 0., 4., 3.), 1.5, &NSColor::systemOrangeColor());
            }
        }
        if chart.style == PlotStyle::Lines {
            for (j, color) in palette.iter().enumerate() {
                let path = NSBezierPath::bezierPath();
                path.setLineWidth(if contrast { 2.5 } else { 2. });
                let mut previous = false;
                for (i, point) in points.iter().enumerate() {
                    let Some(&value) = point.values.as_ref().and_then(|v| v.get(j)) else {
                        previous = false;
                        continue;
                    };
                    let pt = NSPoint::new(center(i), height(value) + 4.);
                    if previous {
                        path.lineToPoint(pt);
                    } else {
                        path.moveToPoint(pt);
                    }
                    previous = true;
                    if step > 9. || point.selected {
                        draw_symbol(j, pt, color);
                    }
                }
                color.setStroke();
                path.stroke();
            }
        }
        // Keep the selected date legible over a full-height bar and over
        // a missing price. Its marker does not depend on series colors.
        if let Some(i) = selected {
            let x = center(i);
            let w = if contrast { 2. } else { 1.5 };
            let tint = NSColor::labelColor();
            fill(
                rect(x - w / 2., 1., w, size.height - 2.),
                0.,
                &tint.colorWithAlphaComponent(if contrast { 1. } else { 0.8 }),
            );
            fill(rect(x - 3., size.height - 6., 6., 6.), 3., &tint);
        }
    }
}

fn draw_symbol(index: usize, pt: NSPoint, color: &NSColor) {
    let (x, y) = (pt.x, pt.y);
    let frame = rect(x - 3., y - 3., 6., 6.);
    color.setFill();
    match index % 4 {
        0 => NSBezierPath::bezierPathWithOvalInRect(frame).fill(),
        1 => NSBezierPath::bezierPathWithRect(frame).fill(),
        k => {
            let path = NSBezierPath::bezierPath();
            path.moveToPoint(NSPoint::new(x, y + 3.5));
            let offset = if k == 2 { -3. } else { 0. };
            path.lineToPoint(NSPoint::new(x + 3.5, y + offset));
            if k == 3 {
                path.lineToPoint(NSPoint::new(x, y - 3.5));
            }
            path.lineToPoint(NSPoint::new(x - 3.5, y + offset));
            path.closePath();
            path.fill();
        }
    }
}

define_class!(
    // SAFETY: Immutable per-view values live in the Rust ivar until AppKit
    // releases the graph. drawRect: has NSView's exact signature.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustChart"]
    #[ivars = Box<Scene>]
    pub(super) struct Plot;

    impl Plot {
        #[unsafe(method(keyDown:))]
        fn key(&self,event:&NSEvent) {
            let flags=event.modifierFlags();
            if !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option)
                && matches!(event.keyCode(),123|124) && self.move_interval(event.keyCode()==124) {
                return;
            }
            // SAFETY: Forward an unhandled key to NSView with its original event.
            unsafe {let _:()=msg_send![super(self),keyDown:event];}
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            self.ivars().draw(self.bounds().size);
        }
    }
);

impl Plot {
    pub(super) fn move_interval(&self, forward: bool) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let Some(current) = window
            .firstResponder()
            .and_then(|v| v.downcast::<Button>().ok())
        else {
            return false;
        };
        let controls = self
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<Button>().ok())
            .collect::<Vec<_>>();
        let Some(index) = controls.iter().position(|b| b.same_control(&current)) else {
            return false;
        };
        let next = if forward {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        if let Some(target) = controls.get(next) {
            window.makeFirstResponder(Some(target));
            target.scrollRectToVisible(target.bounds());
        }
        true
    }

    pub fn new(mtm: MainThreadMarker, chart: &Chart, frame: NSRect) -> Retained<Self> {
        let points = chart
            .bars
            .iter()
            .map(|bar| {
                let mut description = format!("{} · {}", bar.label, count(bar.value, false));
                if !bar.detail.is_empty() {
                    description += &format!(" · {}", bar.detail);
                }
                usage::Point {
                    description,
                    axis: bar.label.clone(),
                    values: Some(vec![i128::from(bar.value)]),
                    selected: false,
                    partial: false,
                    action: bar.action.clone().map(DesktopAction::Command),
                }
            })
            .collect();
        Self::usage(
            mtm,
            &usage::Chart {
                title: chart.title.clone(),
                style: PlotStyle::Stacked,
                points,
                series: vec![],
                unit: usage::Unit::Tokens,
                scope: 0,
            },
            frame,
        )
    }

    pub fn usage(mtm: MainThreadMarker, chart: &usage::Chart, frame: NSRect) -> Retained<Self> {
        let object = Self::alloc(mtm).set_ivars(Box::new(Scene {
            scale: scale(chart),
            chart: chart.clone(),
            gesture: Cell::default(),
            preview: Cell::default(),
        }));
        // SAFETY: NSView's designated initializer accepts a single NSRect.
        let plot: Retained<Self> = unsafe { msg_send![super(object), initWithFrame: frame] };
        let width = frame.size.width / chart.points.len().max(1) as f64;
        for (index, point) in chart.points.iter().enumerate() {
            let rect = rect(index as f64 * width, 0., width, frame.size.height);
            let label = NSString::from_str(&point.description);
            if let Some(command) = &point.action {
                let button = Button::new(mtm, "", rect, Click::Send(command.clone()), false);
                button.bind_interval(&plot, chart);
                button.overlay();
                button.setToolTip(Some(&label));
                button.setAccessibilityLabel(Some(&label));
                button.setAccessibilitySelected(point.selected);
                plot.addSubview(&button);
            } else {
                let mark = NSView::initWithFrame(NSView::alloc(mtm), rect);
                mark.setToolTip(Some(&label));
                mark.setAccessibilityElement(true);
                // SAFETY: AppKit exports the immutable static-text role.
                mark.setAccessibilityRole(Some(unsafe {
                    objc2_app_kit::NSAccessibilityStaticTextRole
                }));
                mark.setAccessibilityLabel(Some(&label));
                plot.addSubview(&mark);
            }
        }
        plot
    }
}

impl Plot {
    pub(super) fn begin_tracking(&self, event: &NSEvent) {
        let scene = self.ivars();
        let scroll_y = self
            .enclosingScrollView()
            .map_or(0., |s| s.contentView().bounds().origin.y);
        scene.gesture.set(Some(Gesture {
            start: event.locationInWindow(),
            scroll_y,
            axis: Axis::Tap,
        }));
        self.track(event, false);
    }

    pub(super) fn track(&self, event: &NSEvent, release: bool) {
        let scene = self.ivars();
        let Some(mut gesture) = scene.gesture.take() else {
            return;
        };
        let Some(window) = self.window() else {
            return;
        };
        let point = event.locationInWindow();
        let dx = point.x - gesture.start.x;
        let dy = point.y - gesture.start.y;
        gesture.axis = gesture.axis.lock(dx, dy);
        if !release {
            scene.gesture.set(Some(gesture));
        }
        if gesture.axis == Axis::Scroll {
            // A vertical drag belongs to the flipped Usage document. Lock
            // the axis once so a late sideways drift cannot select a date.
            if let Some(scroll) = self.enclosingScrollView() {
                let clip = scroll.contentView();
                let mut next = clip.bounds();
                next.origin.y = gesture.scroll_y + dy;
                clip.scrollToPoint(clip.constrainBoundsRect(next).origin);
                scroll.reflectScrolledClipView(&clip);
            }
            if scene.preview.take().is_some() {
                self.setNeedsDisplay(true);
            }
            return;
        }
        let local = self.convertPoint_fromView(point, None);
        let size = self.bounds().size;
        let index = interval(local.x, size.width, scene.chart.points.len()).filter(|&i| {
            (0. ..=size.height).contains(&local.y) && scene.chart.points[i].action.is_some()
        });
        let preview = if release { None } else { index };
        if scene.preview.replace(preview) != preview {
            self.setNeedsDisplay(true);
        }
        let Some(index) = index else {
            return;
        };
        let Some(view) = self
            .subviews()
            .objectAtIndex(index)
            .downcast::<Button>()
            .ok()
        else {
            return;
        };
        if gesture.axis == Axis::Across || release {
            window.makeFirstResponder(Some(&view));
        }
        if release {
            // Submit just the last interval. The engine publishes one
            // shared selection for the token and price plots.
            view.accessibilityPerformPress();
        }
    }
}

#[test]
fn interval_drag_locks_axis_and_never_invents_a_bucket() {
    assert_eq!(Axis::Tap.lock(2., -1.), Axis::Tap);
    assert_eq!(Axis::Tap.lock(4., 2.).lock(5., 15.), Axis::Across);
    assert_eq!(Axis::Tap.lock(4., 4.).lock(15., 5.), Axis::Scroll);
    assert_eq!(interval(-0.01, 210., 3), None);
    assert_eq!(interval(0., 210., 3), Some(0));
    assert_eq!(interval(70., 210., 3), Some(1));
    assert_eq!(interval(210., 210., 3), Some(2));
    assert_eq!(interval(211., 210., 3), None);
    assert_eq!(interval(20., 210., 0), None);
}
