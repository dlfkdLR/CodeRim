//! Feed synthetic events directly to our own AppKit controls. Never move
//! the global pointer, post global events or change any display settings.
use super::{Shell, require, settings};
use crate::native::notch::checks::on_display;
use coderim_presentation::{DesktopAction, DesktopState, Edge, Section};
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSPanel, NSScreen, NSView};
use objc2_foundation::NSPoint;
use std::sync::mpsc;

fn center(panel: &NSPanel, ring: &NSView) -> NSPoint {
    let r = ring.frame();
    panel.convertPointToScreen(NSPoint::new(
        r.origin.x + r.size.width * 0.5,
        r.origin.y + r.size.height * 0.5,
    ))
}

fn event(panel: &NSPanel, kind: NSEventType, point: NSPoint) -> Result<Retained<NSEvent>, String> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        panel.convertPointFromScreen(point),
        NSEventModifierFlags::Option,
        0.,
        panel.windowNumber(),
        None,
        1,
        1,
        1.,
    )
    .ok_or_else(|| "Cannot create local Option-drag event".into())
}

pub(super) fn exercise(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
) -> Result<(), String> {
    let original = shell.model.borrow().clone();
    let screens = NSScreen::screens(shell.notch.panel.mtm());
    require(screens.count() > 0, "Missing placement display")?;
    // The active screen can change while the user works in a different app.
    // Replay the entire gesture against each screen's own coordinate system.
    for screen in screens.iter() {
        on_display(&shell.notch, (&*screen).into(), || {
            drag_on_screen(shell, actions, &screen)
        })?;
    }
    shell.apply(original);
    println!("PASS AppKit 4-edge Option-drag, center, display changes and stable idle controls");
    Ok(())
}

fn drag_on_screen(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
    screen: &NSScreen,
) -> Result<(), String> {
    let notch = &shell.notch;
    let panel = &notch.panel;
    let ring = || notch.surface.subviews().objectAtIndex(0);
    let frame = screen.frame();
    for edge in [Edge::Right, Edge::Left, Edge::Top, Edge::Bottom] {
        let vertical = matches!(edge, Edge::Left | Edge::Right);
        let mut state = DesktopState {
            edge,
            hover: false,
            reduce_motion: true,
            section: Section::Notch,
            ..DesktopState::sample()
        };
        shell.apply(state.clone());
        notch.follow_display(&state);
        let previous = ring();
        notch.follow_display(&state);
        let source = ring();
        require(
            std::ptr::eq(&*previous, &*source),
            "Rebuilt stationary display",
        )?;
        let start = center(panel, &source);
        let deviation = if vertical {
            start.y - frame.origin.y - frame.size.height / 2.
        } else {
            start.x - frame.origin.x - frame.size.width / 2.
        };
        // The body remains screen-centered. A vertical ring is above its
        // label, and the target must now follow the painted ring exactly.
        let layout = notch.layout().ok_or("Missing screen layout")?;
        require(
            layout.display.screen == frame.into(),
            "Drag moved to another display",
        )?;
        let (cx, cy) = layout.ring_center(0, 0.);
        let painted = panel.convertPointToScreen(NSPoint::new(cx, cy));
        let shift = if vertical {
            layout.anchor - layout.ring_along(0)
        } else {
            0.
        };
        require(
            (deviation - shift).abs() <= 1.
                && if vertical {
                    (painted.y - start.y).abs() <= 1.
                } else {
                    (painted.x - start.x).abs() <= 1.
                },
            &format!(
                "Target and painted ring diverged after screen change {edge:?} {start:?} {painted:?} Δ={deviation} shift={shift} {layout:?}"
            ),
        )?;
        source.mouseDown(&*event(panel, NSEventType::LeftMouseDown, start)?);
        let mut point = start;
        for delta in [1., -1., 37.] {
            if vertical {
                point.y = start.y - delta;
            } else {
                point.x = start.x + delta;
            }
            source.mouseDragged(&*event(panel, NSEventType::LeftMouseDragged, point)?);
            // A fresh model while tracking must not detach the mouse-down view.
            state.status = format!("Move {delta}");
            shell.apply(state.clone());
            let actual = center(panel, &source);
            require(
                std::ptr::eq(&*source, &*ring())
                    && (actual.x - point.x).abs() <= 1.
                    && (actual.y - point.y).abs() <= 1.
                    && actions.try_recv().is_err(),
                "Option-drag lost the ring or saved an intermediate position",
            )?;
        }
        source.mouseUp(&*event(panel, NSEventType::LeftMouseUp, point)?);
        let Ok(DesktopAction::SetMacOffset(points)) = actions.try_recv() else {
            return Err("Option-drag did not send a position".into());
        };
        require((points - 37.).abs() <= 1., "Wrong AppKit point offset")?;
        state.macos_offset_points = Some(points);
        shell.apply(state.clone());
        let saved = center(panel, &ring());
        require(
            (saved.x - point.x).abs() <= 1. && (saved.y - point.y).abs() <= 1.,
            "Ring jumped after mouse-up",
        )?;
        let page = shell
            .settings
            .scroll
            .documentView()
            .ok_or("Missing placement controls")?;
        let reset = DesktopAction::SetOffset(0.);
        let button = settings::button(&page, &reset)?;
        // SAFETY: This is our own NSControl bound to codeRimPress:.
        unsafe { button.performClick(None) };
        require(actions.try_recv() == Ok(reset), "Center button action")?;
        state.macos_offset_points = None;
        shell.apply(state);
        require(
            center(panel, &ring()) == start,
            "Center did not restore ring",
        )?;
    }
    // The user keeps dragging past the far end and releases outside the
    // clamped panel. Reconcile hover here without a second mouse-exit event.
    let mut state = DesktopState::sample();
    state.edge = Edge::Right;
    state.reduce_motion = true;
    shell.apply(state.clone());
    notch.hover(true, &state);
    let source = ring();
    let start = center(panel, &source);
    let outside = NSPoint::new(start.x, start.y - frame.size.height * 2.);
    source.mouseDown(&*event(panel, NSEventType::LeftMouseDown, start)?);
    source.mouseDragged(&*event(panel, NSEventType::LeftMouseDragged, outside)?);
    source.mouseUp(&*event(panel, NSEventType::LeftMouseUp, outside)?);
    let Ok(DesktopAction::SetMacOffset(points)) = actions.try_recv() else {
        return Err("Option-drag past screen boundary did not settle".into());
    };
    require(
        points > 0.
            && points < frame.size.height / 2.
            && !notch.hovering.get()
            && notch.surface.subviews().count() == 1,
        "Option-drag outside screen left a stuck or off-screen panel",
    )?;
    state.visible = false;
    shell.apply(state.clone());
    notch.follow_display(&state);
    require(
        !panel.isVisible() && actions.try_recv().is_err(),
        "Hidden display check",
    )?;
    Ok(())
}
