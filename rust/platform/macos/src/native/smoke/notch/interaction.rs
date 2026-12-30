//! Simulate stationary-pointer polls and mid-gesture accessibility changes
//! with local events only. No host preference or foreground window changes.
use super::*;
use crate::native::notch::checks::reading_without_pointer;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::ns_string;

pub(super) fn exercise(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
    pair: &DesktopState,
) -> Result<(), String> {
    let n = &shell.notch;
    let hidden = DesktopState {
        visible: false,
        ..pair.clone()
    };
    for (ko, hover) in [(true, true), (false, false)] {
        let mut state = DesktopState {
            ko,
            hover,
            reduce_motion: true,
            ..pair.clone()
        };
        shell.apply(hidden.clone());
        shell.apply(state.clone());
        let outside = NSPoint::new(-50., -50.);
        n.inspect(outside, &state);
        if hover {
            let handle = target(shell, "노치 펼치기")?;
            let space = ns_string!(" ");
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.,
                n.panel.windowNumber(),None,space,space,false,49,
            ).ok_or("Missing Space event")?;
            handle.keyDown(&event);
            n.inspect(outside, &state);
            require(
                reading_without_pointer(n),
                "Outside poll folded a keyboard expansion",
            )?;
        }
        let p = n
            .layout()
            .filter(|p| p.open && p.count >= 2)
            .ok_or("Missing two accessible rings")?;
        let first = n.surface.subviews().objectAtIndex(0);
        let show = if ko {
            "세부 정보 표시"
        } else {
            "Show details"
        };
        let dismiss = if ko { "닫기" } else { "Dismiss" };
        let title = if ko {
            "Codex · 제공업체 상세"
        } else {
            "Codex · Provider details"
        };
        voiceover(&first, show)?;
        let detail = target(shell, title)?;
        for point in [outside, NSPoint::new(-55., -55.), outside] {
            n.inspect(point, &state);
            require(
                reading_without_pointer(n)
                    && n.panel.ignoresMouseEvents()
                    && !n.panel.isKeyWindow()
                    && n.choice.borrow().as_deref() == Some("codex")
                    && std::ptr::eq(&*detail, &*target(shell, title)?),
                "Outside poll displaced VoiceOver or intercepted mouse input",
            )?;
        }
        voiceover(&first, dismiss)?;
        require(
            n.choice.borrow().is_none()
                && detail.window().is_none()
                && n.layout().is_some_and(|p| p.open != hover),
            "VoiceOver dismissal ignored the configured hover policy",
        )?;

        let other = point(p.ring_center(1, 0.));
        if hover {
            n.inspect(point(p.handle().mid()), &state);
        }
        n.inspect(other, &state);
        let first = n.surface.subviews().objectAtIndex(0);
        voiceover(&first, show)?;
        n.inspect(other, &state);
        require(
            reading_without_pointer(n) && n.choice.borrow().as_deref() == Some("codex"),
            "A stationary pointer over another service replaced VoiceOver details",
        )?;
        n.inspect(NSPoint::new(other.x + 1., other.y), &state);
        require(
            !reading_without_pointer(n) && n.choice.borrow().as_deref() == Some("claude"),
            "Deliberate mouse navigation did not take over",
        )?;
        voiceover(&first, show)?;
        let old = target(shell, title)?;
        state.rings[0].card.scope += 1;
        shell.apply(state);
        require(
            !reading_without_pointer(n)
                && !old.accessibilityPerformPress()
                && actions.try_recv().is_err(),
            "VoiceOver kept a previous account alive",
        )?;
    }
    shell.apply(hidden.clone());
    let mut state = DesktopState {
        reduce_motion: false,
        ..pair.clone()
    };
    shell.apply(state.clone());
    let before = n.animating();
    let source = n.surface.subviews().objectAtIndex(0);
    let first = point(n.layout().ok_or("Missing drag layout")?.ring_center(0, 0.));
    let event = |kind, at| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,at,NSEventModifierFlags::Option,0.,n.panel.windowNumber(),None,1,1,1.,
        ).ok_or("Missing local drag event")
    };
    source.mouseDown(&*event(NSEventType::LeftMouseDown, first)?);
    state.reduce_motion = true;
    shell.apply(state.clone());
    source.mouseDragged(&*event(
        NSEventType::LeftMouseDragged,
        NSPoint::new(first.x, first.y - 24.),
    )?);
    require(
        !n.animating()
            && std::ptr::eq(&*source, &*n.surface.subviews().objectAtIndex(0))
            && actions.try_recv().is_err(),
        "Reduce Motion disrupted the captured drag or left an animation running",
    )?;
    state.reduce_motion = false;
    shell.apply(state);
    require(
        n.animating() == before && actions.try_recv().is_err(),
        "Activity failed to resume under the current system motion policy",
    )?;
    source.mouseUp(&*event(NSEventType::LeftMouseUp, first)?);
    require(
        matches!(actions.try_recv(), Ok(DesktopAction::SetMacOffset(v)) if (v-24.).abs()<1.)
            && actions.try_recv().is_err(),
        "Updating motion sent an intermediate or duplicate offset",
    )?;
    shell.apply(hidden);
    println!(
        "PASS stationary pointer during VoiceOver, Space, dismissal, scope reset and live Reduce Motion during drag"
    );
    Ok(())
}
