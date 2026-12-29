use super::*;

fn start(shell: &Shell, state: &DesktopState) -> Result<(NSPoint, f64), String> {
    shell.apply(DesktopState {
        visible: false,
        expand_serial: None,
        ..state.clone()
    });
    shell.apply(state.clone());
    let n = &shell.notch;
    let scene = n.surface.ivars().borrow();
    let d = scene.as_ref().ok_or("No active notch")?;
    Ok((point(d.layout.ring_center(0, 0.)), d.time))
}

pub(super) fn check(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    let n = &shell.notch;
    let mut state = DesktopState {
        edge: Edge::Right,
        size: Size::Medium,
        reduce_motion: false,
        ..trio()
    };
    let system_reduced = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    if !system_reduced {
        let (p, _) = open(shell, &state, 120)?;
        let at = point(p.ring_center(1, 0.));
        verify_hit(shell, at, Some(0), &state)?;
        let sender = press(shell, at)?;
        let t = n
            .surface
            .ivars()
            .borrow()
            .as_ref()
            .ok_or("Missing opening scene")?
            .time;
        n.present_frame(t + 0.7);
        n.inspect_frame(&state);
        verify_hit(shell, at, Some(1), &state)?;
        release(shell, at, &sender)?;
        require(
            actions.try_recv().is_err(),
            "Moving ring retargeted the held press",
        )?;

        let old = press(shell, at)?;
        state.edge = Edge::Top;
        shell.apply(state.clone());
        require(
            n.panel.ignoresMouseEvents()
                && n.surface.hitTest(at).is_none()
                && !old.accessibilityPerformPress(),
            "Old edge still has a control during the fade",
        )?;
        state.edge = Edge::Left;
        shell.apply(state.clone());
        release(shell, at, &old)?;
        n.present_frame(t + 2.);
        require(
            n.layout().is_some_and(|p| p.edge == Edge::Left && !p.open)
                && n.choice.borrow().is_none()
                && actions.try_recv().is_err(),
            "Edge race landed at a stale target or restored ordinary hover",
        )?;
    }
    state.edge = Edge::Right;
    state.reduce_motion = true;
    state.hover = false;
    let (at, _) = start(shell, &state)?;
    let key = objc2_foundation::ns_string!("\r");
    let enter=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,at,NSEventModifierFlags::empty(),0.,n.panel.windowNumber(),None,
        key,key,false,36,
    ).ok_or("No local Return key")?;
    let previous = n.surface.hitTest(at).ok_or("No keyboard target")?;
    previous.keyDown(&enter);
    require(
        actions.try_recv().ok() == state.rings[0].card.refresh,
        "Return missed scoped refresh",
    )?;
    let stale = n.make_menu(&state, false);
    let hidden = DesktopState {
        privacy: true,
        ..state.clone()
    };
    shell.apply(hidden.clone());
    let private = n.make_menu(&hidden, false);
    stale.performActionForItemAtIndex(3);
    previous.keyDown(&enter);
    require(
        private.numberOfItems() == 4 && actions.try_recv().is_err(),
        "Superseded keyboard or menu target remained actionable",
    )?;
    for case in 0..8 {
        let (at, _) = start(shell, &state)?;
        let sender = press(shell, at)?;
        let mut next = state.clone();
        match case {
            0 => next.rings[0].card.scope += 1,
            1 => next.rings.swap(0, 1),
            2 => {
                next.rings.remove(0);
            }
            3 => next.privacy = true,
            4 => next.task_revision += 1,
            5 => next.rings[0].card.refreshing = true,
            6 => next.rings[0].card.refresh = None,
            _ => next.edge = Edge::Bottom,
        }
        shell.apply(next);
        if case == 3 {
            shell.apply(state.clone());
        }
        release(shell, at, &sender)?;
        require(
            actions.try_recv().is_err(),
            &format!("Press survived an invalidating update {case}"),
        )?;
    }
    let (at, _) = start(shell, &state)?;
    n.inspect(at, &state);
    let old = target(shell, "Refresh all")?;
    let p = n.layout().ok_or("No card")?;
    n.inspect(point(p.ring_center(1, 0.)), &state);
    let _ = old.accessibilityPerformPress();
    require(
        old.window().is_none() && actions.try_recv().is_err(),
        "Old card retained a link across provider changes",
    )?;

    let (at, t) = start(shell, &state)?;
    for (delta, fire) in [(0., true), (0.949, false), (0.951, true)] {
        n.begin_press_at(at, shell, t + delta);
        n.end_press_at(at, shell, t + delta);
        let want = if fire {
            state.rings[0].card.refresh.clone()
        } else {
            None
        };
        require(
            actions.try_recv().ok() == want && actions.try_recv().is_err(),
            "Refresh cooldown misfired",
        )?;
    }
    let mut paid = state.clone();
    paid.rings[0].card.refresh = None;
    let (at, _) = start(shell, &paid)?;
    let sender = press(shell, at)?;
    release(shell, at, &sender)?;
    require(
        n.choice.borrow().as_deref() == Some("codex") && actions.try_recv().is_err(),
        "Paid ring bypassed approval or failed to open its card",
    )?;

    for (serial, down, up) in [
        (10, 4.9, 4.9),
        (11, 5.1, 5.1),
        (12, 6.9, 6.9),
        (13, 7.1, 7.1),
        (14, 6.9, 7.1),
    ] {
        state.expand_serial = Some(serial);
        let (at, t) = start(shell, &state)?;
        n.begin_press_at(at, shell, t + down);
        n.end_press_at(at, shell, t + up);
        let expected = if down != up {
            None
        } else if up < 7. {
            Some(DesktopAction::FocusSession(serial))
        } else {
            state.rings[0].card.refresh.clone()
        };
        require(
            actions.try_recv().ok() == expected && actions.try_recv().is_err(),
            &format!("Return/refresh route at {down}–{up}s"),
        )?;
    }
    state.expand_serial = Some(20);
    let (at, t) = start(shell, &state)?;
    n.begin_press_at(at, shell, t + 1.);
    state.expand_serial = Some(21);
    shell.apply(state.clone());
    n.end_press_at(at, shell, t + 1.);
    require(
        n.expansion.get() == Some(21) && actions.try_recv().is_err(),
        "Return serial changed under a held press",
    )?;
    n.begin_press_at(at, shell, t + 1.);
    state.expand_serial = None;
    shell.apply(state.clone());
    n.end_press_at(at, shell, t + 1.);
    require(
        n.expansion.get().is_none()
            && n.layout().is_some_and(|p| p.open)
            && actions.try_recv().is_err(),
        "Withdrawn offer became a refresh",
    )?;
    println!(
        "PASS held press cancellation, replaced card and offer, paid ring, 950ms cooldown, 4.9/5.1/6.9/7.1s return routes"
    );
    Ok(())
}
