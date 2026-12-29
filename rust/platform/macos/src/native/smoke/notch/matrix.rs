//! Drive the real nonactivating panel and accessibility overlays. The only
//! virtual input is elapsed time, so no wall-clock waits or global events
//! are needed. Exercise both visibility and control placement independently.
use super::*;
use crate::layout::{Bounds, Display, Layout};
use coderim_presentation::Size;
use objc2::{DefinedClass, rc::autoreleasepool};

fn time(shell: &Shell) -> Result<f64, String> {
    shell
        .notch
        .surface
        .ivars()
        .borrow()
        .as_ref()
        .map(|d| d.time)
        .ok_or_else(|| "No scene".into())
}

fn settle(shell: &Shell) -> Result<(), String> {
    let notch = &shell.notch;
    if notch.animating() {
        notch.present_frame(time(shell)? + 2.);
    }
    require(!notch.animating(), "Idle strip still requesting animation")
}

fn verify_targets(shell: &Shell, p: Layout) -> Result<(), String> {
    let surface = &shell.notch.surface;
    let bounds = Bounds::from(surface.bounds());
    for child in surface
        .subviews()
        .iter()
        .filter(|c| !c.isHiddenOrHasHiddenAncestor())
    {
        let f = Bounds::from(child.frame());
        require(
            f.x >= -0.5
                && f.y >= -0.5
                && f.width > 0.
                && f.height > 0.
                && f.right() <= bounds.right() + 0.5
                && f.top() <= bounds.top() + 0.5,
            &format!(
                "Clipped target {:?} in {bounds:?}, {:?}",
                child.accessibilityLabel(),
                p.edge
            ),
        )?;
        require(
            child.isAccessibilityElement()
                && child.accessibilityLabel().is_some_and(|s| !s.is_empty()),
            "Missing AX name",
        )?;
    }
    Ok(())
}

fn hit(shell: &Shell, at: (f64, f64), label: &str) -> Result<(), String> {
    let hit = shell.notch.surface.hitTest(point(at));
    require(
        hit.as_ref()
            .and_then(|v| v.accessibilityLabel())
            .is_some_and(|s| s.to_string().contains(label)),
        &format!(
            "Hit test at {at:?} missed {label} and found {:?}",
            hit.and_then(|v| v.accessibilityLabel())
        ),
    )
}

fn opening_targets(shell: &Shell, p: Layout, t: f64) -> Result<(), String> {
    let notch = &shell.notch;
    notch.present_frame(t);
    let shape = p.shape(
        notch
            .surface
            .ivars()
            .borrow()
            .as_ref()
            .unwrap()
            .fold
            .value(t),
    );
    // The full stack keeps its leading padding as the outline expands. The
    // trailing rings can still be outside the clip and must not take clicks.
    let padding = p.length / 2. + p.ring_along(0) - p.anchor - p.spacing / 2.;
    let buttons = notch.surface.subviews();
    let first = buttons.firstObject().ok_or("Missing opening ring")?;
    let frame = Bounds::from(first.frame());
    let (x, y) = frame.mid();
    let (u, v) = p.stack(x, y);
    let (along, across) = if p.vertical() {
        (frame.height, frame.width)
    } else {
        (frame.width, frame.height)
    };
    require(
        !first.isHidden()
            && (u - along / 2. - shape.start - padding.max(0.)).abs() < 0.05
            && (v + across / 2. - shape.depth).abs() < 0.05,
        &format!("Opening target detached from edge {frame:?}, {shape:?}"),
    )?;
    hit(shell, (x, y), "60% used")?;
    let last = p.count - 1;
    if padding + last as f64 * p.spacing >= shape.length {
        require(
            buttons.objectAtIndex(last).isHidden(),
            "Clipped trailing ring accepted input",
        )?;
    }
    verify_targets(shell, p)
}

fn scenario(
    shell: &Shell,
    mut state: DesktopState,
    n: usize,
    capacity: usize,
    moving: bool,
    key: &str,
) -> Result<(), String> {
    let notch = &shell.notch;
    let panel = &notch.panel;
    state.rings.truncate(n);
    state.visible = false;
    notch.render(&state);
    require(
        !panel.isVisible()
            && panel.ignoresMouseEvents()
            && !notch.animating()
            && notch.layout().is_none()
            && notch.surface.subviews().is_empty(),
        "Hidden strip leaked an input target or animation",
    )?;
    state.visible = true;
    state.hover = true;
    notch.render(&state);
    let closed = notch.layout().ok_or("Folded layout missing")?;
    let frame = panel.frame();
    require(
        !closed.open
            && !notch.animating()
            && panel.isVisible()
            && !panel.isKeyWindow()
            && notch.surface.subviews().count() == 1,
        "Folded state failed",
    )?;
    let center = closed.point(closed.anchor, closed.folded.1 / 2.);
    let wake = if closed.inset > 0. {
        require(
            notch.surface.hitTest(point(center)).is_none(),
            "Camera accepted input",
        )?;
        closed.handle().mid()
    } else {
        hit(shell, center, "Expand notch")?;
        center
    };
    let timeline = moving
        && n == 1
        && state.edge == Edge::Right
        && state.size == Size::Medium
        && state.controls == Controls::Automatic;
    if timeline {
        capture(&notch.surface, &format!("notch-{key}-folded.png"))?;
    }
    notch.inspect(point(wake), &state);
    let p = notch.layout().ok_or("Open layout missing")?;
    require(
        p.open
            && p.count == n.min(capacity).max(1)
            && p.first == 0
            && p.edge == state.edge
            && panel.frame() == frame
            && !panel.isKeyWindow()
            && panel.ignoresMouseEvents() == (closed.inset > 0. && moving)
            && notch.animating() == moving,
        "Unexpected position, trigger, page count or animation policy",
    )?;
    require(
        match state.controls {
            Controls::Leading => p.leading,
            Controls::Trailing => !p.leading,
            Controls::Automatic => true,
        },
        "Control end mismatch",
    )?;
    if moving {
        let t = time(shell)?;
        notch.present_frame(t + 0.080);
        let f = notch
            .surface
            .ivars()
            .borrow()
            .as_ref()
            .unwrap()
            .fold
            .unit(t + 0.080);
        require(
            f > 0. && f < 1. && notch.animating(),
            "Spring lost intermediate frames",
        )?;
        if n == 1 && state.controls == Controls::Automatic {
            capture(&notch.surface, &format!("notch-{key}-80ms.png"))?;
        }
        if n > 0 {
            opening_targets(shell, p, t + 0.125)?;
        }
        if timeline {
            // Sample the spring's first peak and its settle before showing
            // the card, using the same clock as the 80 ms reveal.
            for ms in [336, 700] {
                notch.present_frame(t + f64::from(ms) / 1000.);
                capture(&notch.surface, &format!("notch-{key}-{ms}ms.png"))?;
            }
        }
    }
    settle(shell)?;
    verify_targets(shell, p)?;
    let center = p.ring_center(0, 0.);
    hit(
        shell,
        center,
        if n == 0 { "Add a provider" } else { "60% used" },
    )?;
    if n > capacity {
        let last = p.ring_center(p.count - 1, 0.);
        hit(shell, last, "Providers 1–")?;
        notch.page_by(true, &state);
        settle(shell)?;
        let page = notch.layout().ok_or("Missing overflow page")?;
        require(
            page.first == capacity && page.count == (n - capacity).min(capacity),
            "Wrong page boundary",
        )?;
        verify_targets(shell, page)?;
        notch.page_by(false, &state);
        settle(shell)?;
    }
    if n == 1 {
        notch.inspect(point(center), &state);
        settle(shell)?;
        let _ = target(shell, "Provider details")?;
        verify_targets(shell, p)?;
        capture(&notch.surface, &format!("notch-{key}.png"))?;
        let gear = p.control(p.leading, false).mid();
        hit(shell, gear, "Notch settings")?;
        notch.inspect(point(gear), &state);
        settle(shell)?;
        hit(
            shell,
            p.control(p.leading, true).mid(),
            "Accounts and providers",
        )?;
        verify_targets(shell, p)?;
    }
    notch.inspect(NSPoint::new(-2., -2.), &state);
    require(
        panel.ignoresMouseEvents() && notch.layout().is_some_and(|v| v.open),
        "Missed pass-through or hover grace",
    )?;
    state.hover = false;
    notch.render(&state);
    settle(shell)?;
    require(
        notch.layout().is_some_and(|v| v.open) && !panel.isKeyWindow() && panel.frame() == frame,
        &format!(
            "Always-visible panel: open={:?}, key={}, frame {frame:?} -> {:?}",
            notch.layout().map(|v| v.open),
            panel.isKeyWindow(),
            panel.frame(),
        ),
    )?;
    verify_targets(shell, p)?;
    Ok(())
}

pub(super) fn check(shell: &Shell, sample: &DesktopState) -> Result<(), String> {
    crate::native::notch::checks::measurements()?;
    crate::native::notch::checks::cursors(shell.notch.panel.mtm())?;
    let main = NSScreen::mainScreen(shell.notch.panel.mtm()).ok_or("Main screen missing")?;
    let display = Display::from(&*main);
    // Use one real screen snapshot for both the expected capacity and all
    // render passes. A Dock or active-display change can otherwise move the
    // panel between the hover and always-visible frames of the same case.
    crate::native::notch::checks::on_display(&shell.notch, display, || {
        scenarios(shell, sample, display)
    })
}

fn scenarios(shell: &Shell, sample: &DesktopState, display: Display) -> Result<(), String> {
    let system_reduce = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    let mut many = sample.clone();
    for i in 1..70 {
        let mut ring = sample.rings[0].clone();
        ring.label = format!("Service {i}");
        ring.id = format!("service-{i}");
        many.rings.push(ring);
    }
    let (mut cases, mut counts) = (0, 0);
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        for size in [Size::Small, Size::Medium, Size::Large] {
            for controls in [Controls::Automatic, Controls::Leading, Controls::Trailing] {
                for reduce_motion in [false, true] {
                    let state = DesktopState {
                        edge,
                        size,
                        controls,
                        reduce_motion,
                        ..many.clone()
                    };
                    let capacity = Layout::on_display(display, &state, true, 0).capacity;
                    let mode = if reduce_motion { "reduced" } else { "standard" };
                    let key = format!("{edge:?}-{size:?}-{controls:?}-{mode}").to_ascii_lowercase();
                    for n in [0, 1, capacity, capacity + 1, 70]
                        .into_iter()
                        .filter(|n| *n <= 70)
                    {
                        autoreleasepool(|_| {
                            scenario(
                                shell,
                                state.clone(),
                                n,
                                capacity,
                                !reduce_motion && !system_reduce,
                                &key,
                            )
                        })
                        .map_err(|e| format!("{key} ({n} services) {e}"))?;
                        counts += 1;
                    }
                    cases += 1;
                }
            }
        }
    }
    // At 700 usable points the large vertical rail must paginate 2 + 1.
    // Also exercise this case on development displays that fit all three.
    let compact = DesktopState {
        edge: Edge::Right,
        size: Size::Large,
        reduce_motion: true,
        ..many
    };
    crate::native::notch::checks::on_viewport(&shell.notch, 1024., 700., || {
        scenario(shell, compact, 3, 2, false, "compact-right-large")
    })?;
    println!("PASS compact 1024×700 notch paging with three large rings");
    println!(
        "PASS {cases} notch configurations, {counts} provider counts × hidden/hover/always, AppKit hit tests, AX, page boundaries, pass-through and motion (system reduce {system_reduce})"
    );
    Ok(())
}
