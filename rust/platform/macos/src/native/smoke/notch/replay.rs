//! Replay macOS-recheck/motion/hits.csv, then press each moving center.
//! No event is posted to another window or to the global queue.
use super::*;
mod cancel;
mod visual;
use crate::layout::Layout;
use crate::native::notch::Area;
use coderim_presentation::{
    Size,
    notch::motion::{self, Motion},
};
use objc2::{DefinedClass, rc::autoreleasepool};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

fn event(shell: &Shell, at: NSPoint, kind: NSEventType) -> Result<Retained<NSEvent>, String> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind, at, NSEventModifierFlags::empty(), 0., shell.notch.panel.windowNumber(), None, 1,1,1.,
    ).ok_or_else(||"Could not construct an AppKit mouse event".into())
}

fn press(shell: &Shell, at: NSPoint) -> Result<Retained<NSView>, String> {
    let n = &shell.notch;
    let view = n
        .surface
        .hitTest(at)
        .ok_or("No input view at visible center")?;
    view.mouseDown(&*event(shell, at, NSEventType::LeftMouseDown)?);
    Ok(view)
}

fn release(shell: &Shell, at: NSPoint, view: &NSView) -> Result<(), String> {
    view.mouseUp(&*event(shell, at, NSEventType::LeftMouseUp)?);
    Ok(())
}

fn trio() -> DesktopState {
    let mut state = DesktopState::sample();
    let sample = &state.rings[0];
    state.rings = [
        ("codex", "Codex", 60.),
        ("claude", "Claude", 20.),
        ("cursor", "Cursor", 80.),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (id, name, used))| {
        let mut r = sample.clone();
        r.id = id.into();
        r.label = name.into();
        r.used_percent = Some(used);
        r.detail = format!("{used}% used");
        r.card.scope = 10 + i as u64;
        r.card.refresh = Some(DesktopAction::Command(format!(
            "ring-refresh/{id}/{}",
            r.card.scope
        )));
        r
    })
    .collect();
    state
}

fn verify_hit(
    shell: &Shell,
    point: NSPoint,
    expected: Option<usize>,
    state: &DesktopState,
) -> Result<(), String> {
    let n = &shell.notch;
    let item = n.surface.hitTest(point);
    let actual = item
        .and_then(|v| v.accessibilityIdentifier())
        .map(|s| s.to_string());
    let expected_id = expected.map(|index| format!("notch.ring.{}", state.rings[index].id));
    let hit = n
        .surface
        .ivars()
        .borrow()
        .as_ref()
        .ok_or("Missing scene")?
        .hit(point);
    let area = match hit.area {
        Some(Area::Ring(index)) => Some(index),
        _ => None,
    };
    require(
        area == expected && actual == expected_id,
        &format!("Expected {expected_id:?}, got {actual:?} and {hit:?} at {point:?}"),
    )
}

fn open(shell: &Shell, state: &DesktopState, ms: u32) -> Result<(Layout, Layout), String> {
    let n = &shell.notch;
    shell.apply(DesktopState {
        visible: false,
        ..state.clone()
    });
    shell.apply(state.clone());
    let folded = n.layout().ok_or("Missing handle")?;
    let depth = if folded.inset > 0. {
        folded.inset + 1.
    } else {
        folded.folded.1 / 2.
    };
    n.inspect(point(folded.point(folded.anchor, depth)), state);
    let p = n.layout().ok_or("Missing open layout")?;
    let t = n.surface.ivars().borrow().as_ref().ok_or("No scene")?.time + f64::from(ms) / 1000.;
    n.present_frame(t);
    n.inspect_frame(state);
    let shape = n
        .surface
        .ivars()
        .borrow()
        .as_ref()
        .ok_or("No open scene")?
        .fold
        .value(t);
    let mut stack = p;
    stack.anchor += (p.length - p.shape(shape).length) / 2.;
    Ok((p, stack))
}

#[derive(Default)]
struct Counts {
    probes: usize,
    visible: usize,
    clipped: usize,
}

fn opening(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
    state: &DesktopState,
    ms: u32,
    counts: &mut Counts,
) -> Result<(), String> {
    let (p, stack) = open(shell, state, ms)?;
    require(
        p.count == 3,
        "Three-ring replay needs room for three services",
    )?;
    let n = &shell.notch;
    if ms == 700 {
        require(
            n.choice.borrow().as_deref() == Some("claude"),
            "Stationary pointer did not follow final ring",
        )?;
        for k in 0..2 {
            let mid = (p.ring_along(k) + p.ring_along(k + 1)) / 2.;
            for step in -30..=30 {
                let at = point(p.point(mid + f64::from(step) * 0.5, (p.depth + p.inset) / 2.));
                verify_hit(shell, at, Some(k + usize::from(step >= 0)), state)?;
                if k == 0 {
                    counts.probes += 1;
                }
            }
        }
    }
    let elapsed = f64::from(ms) / 1000.;
    let mut fold = Motion::at(0.);
    fold.set(0., 1., motion::FOLD, 0., state.reduce_motion);
    let shape = p.shape(fold.value(elapsed));
    let mut visible = [false; 3];
    let center = |i| {
        let mut show = Motion::at(0.);
        show.set(
            0.,
            1.,
            motion::CELL,
            motion::stagger(i),
            state.reduce_motion,
        );
        let opacity = show.unit(elapsed);
        let at = point(stack.ring_center(i, crate::layout::px(28.) * p.scale * (1. - opacity)));
        (at, opacity)
    };
    for (i, allowed) in visible.iter_mut().enumerate() {
        let (at, opacity) = center(i);
        let (u, v) = p.stack(at.x, at.y);
        *allowed = opacity > 0.35 && shape.contains(u, v) && v >= p.inset;
    }
    for i in 0..3 {
        let at = point(p.ring_center(i, 0.));
        let (u, v) = p.stack(at.x, at.y);
        let expected = (0..3).find(|&j| {
            visible[j] && (stack.ring_along(j) - u).abs() < p.spacing / 2. && shape.contains(u, v)
        });
        verify_hit(shell, at, expected, state)?;
        counts.probes += 1;
    }
    for (i, &allowed) in visible.iter().enumerate() {
        let at = center(i).0;
        verify_hit(shell, at, allowed.then_some(i), state)?;
        let expected = &state.rings[i];
        if allowed {
            n.inspect(at, state);
            require(
                n.choice.borrow().as_ref() == Some(&expected.id),
                "Hover picked a different ring",
            )?;
            let button = press(shell, at)?;
            require(actions.try_recv().is_err(), "Mouse down dispatched early")?;
            release(shell, at, &button)?;
            require(
                actions.try_recv().ok() == expected.card.refresh && actions.try_recv().is_err(),
                "Wrong or duplicate scoped command",
            )?;
            counts.visible += 1;
        } else {
            let views = n.surface.subviews();
            let ring = views.objectAtIndex(i);
            require(
                ring.isHidden() && !ring.accessibilityPerformPress() && actions.try_recv().is_err(),
                "Unexposed ring accepted a press",
            )?;
            counts.clipped += 1;
        }
    }
    Ok(())
}

pub(super) fn check(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    // This trace includes both boundaries between three simultaneous rings.
    // The real monitor and compact pagination are exercised by matrix::check.
    crate::native::notch::checks::on_viewport(&shell.notch, 1440., 900., || replay(shell, actions))
}

fn replay(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    let mut state = trio();
    state.reduce_motion = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    let mut counts = Counts::default();
    for edge in [Edge::Right, Edge::Left, Edge::Top, Edge::Bottom] {
        for size in [Size::Small, Size::Medium, Size::Large] {
            state.edge = edge;
            state.size = size;
            for ms in [40, 80, 100, 120, 140, 160, 180, 200, 336, 700] {
                autoreleasepool(|_| opening(shell, actions, &state, ms, &mut counts))
                    .map_err(|e| format!("{edge:?} {size:?} {ms}ms {e}"))?;
            }
        }
    }
    require(
        counts.probes == 1092 && counts.visible + counts.clipped == 360,
        "Missing notch replay cases",
    )?;
    println!(
        "PASS {} probe points, {} moving presses and {} clipped buttons, 12 stationary pointers, both midpoints",
        counts.probes, counts.visible, counts.clipped
    );
    cancel::check(shell, actions)?;
    visual::check(shell)?;
    Ok(())
}
