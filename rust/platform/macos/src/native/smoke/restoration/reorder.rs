//! Exercise the actual list controls with events delivered to the test window only.
use super::*;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSView};
use objc2_foundation::ns_string;

pub(super) fn exercise(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    let settings = &shell.settings;
    let mut model = DesktopState {
        section: Section::Providers,
        // The middle, filtered service must never become a move target.
        search: "c".into(),
        added_providers: Some(vec!["codex".into(), "ollama".into(), "claude".into()]),
        alerts: true,
        limits_disabled: vec!["claude".into()],
        ..DesktopState::sample()
    };
    let mut other = model.rings[0].clone();
    other.id = "claude".into();
    other.label = "Claude".into();
    other.card.account = Some(Action::OpenAccounts(other.id.clone()));
    model.rows.push(Row {
        title: other.label.clone(),
        detail: other.detail.clone(),
        action: Some(Action::SelectProvider(other.id.clone())),
    });
    model.rings.push(other);
    shell.apply(model.clone());
    settings.window.setContentSize(NSSize::new(464., 380.));
    let document = || {
        settings
            .scroll
            .documentView()
            .ok_or("Missing added providers")
    };
    let browse = document()?;
    super::picker::check_rows(&browse)?;
    let edit = Action::Command("edit-providers".into());
    let stop = Action::Disconnect("codex".into());
    let mute = Action::Command("list-mute/codex".into());
    let reorder = |a: &str, b: &str| Action::Command(format!("reorder/{a}/{b}"));
    require(
        button(&browse, &stop).is_err()
            && button(&browse, &reorder("codex", "claude")).is_err()
            && button(&browse, &Action::Command("list-mute/claude".into())).is_err()
            && button(&browse, &mute)?.accessibilityPerformPress()
            && actions.try_recv() == Ok(mute),
        "Browse exposed edit-only actions, muted the wrong row or offered quota alerts for local-only usage",
    )?;
    let enter = button(&browse, &edit)?;
    require(
        settings.window.makeFirstResponder(Some(&enter))
            && enter.accessibilityPerformPress()
            && actions.try_recv().is_err(),
        "Edit did not stay within the provider list",
    )?;
    let page = document()?;
    super::picker::check_rows(&page)?;
    require(
        button(&page, &edit)?.title().to_string() == "Done"
            && settings
                .window
                .firstResponder()
                .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                .is_some_and(|b| b.sends(&edit))
            && button(&page, &stop)?.accessibilityPerformPress()
            && actions.try_recv() == Ok(stop.clone()),
        "Edit lost focus or did not expose the matching Stop Monitoring action",
    )?;
    capture(
        &*settings.window.contentView().ok_or("Missing content")?,
        "providers-edit-464.png",
    )?;
    for id in ["codex", "claude"] {
        require(
            !button(&page, &reorder(id, id))?.isEnabled(),
            "Enabled boundary move",
        )?;
    }
    let grips = page
        .subviews()
        .iter()
        .filter(|v| {
            v.toolTip()
                .is_some_and(|s| s.to_string() == "Drag to reorder")
        })
        .collect::<Vec<_>>();
    require(grips.len() == 2, "Missing provider drag areas")?;
    let event = |kind, view: &NSView| {
        let size = view.bounds().size;
        let point = view.convertPoint_toView(NSPoint::new(size.width / 2., size.height / 2.), None);
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, point, NSEventModifierFlags::empty(), 0., settings.window.windowNumber(), None, 1, 1, 1.,
        ).ok_or("Missing provider drag event")
    };
    for (i, from, to, label) in [
        (0, "codex", "claude", "Move down"),
        (1, "claude", "codex", "Move up"),
    ] {
        let expected = reorder(from, to);
        let item = button(&page, &expected)?;
        require(
            item.isEnabled()
                && item
                    .accessibilityLabel()
                    .is_some_and(|s| s.to_string().ends_with(label)),
            "Missing accessible reorder control",
        )?;
        // SAFETY: the button and its target are retained by the active settings document.
        unsafe { item.performClick(None) };
        require(
            actions.try_recv() == Ok(expected.clone()),
            "Wrong reorder button action",
        )?;
        let key = |kind, repeat| {
            let space = ns_string!(" ");
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind, NSPoint::ZERO, NSEventModifierFlags::empty(), 0., settings.window.windowNumber(), None, space, space, repeat, 49,
            ).ok_or("Missing reorder key")
        };
        require(
            settings.window.makeFirstResponder(Some(&item)),
            "Cannot focus reorder control",
        )?;
        require(
            settings
                .window
                .firstResponder()
                .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                .is_some_and(|b| b.sends(&expected)),
            "Could not make reorder button first responder",
        )?;
        item.keyDown(&*key(NSEventType::KeyDown, false)?);
        require(
            actions.try_recv() == Ok(expected.clone()),
            "Wrong keyboard reorder action",
        )?;
        item.keyDown(&*key(NSEventType::KeyDown, true)?);
        item.keyUp(&*key(NSEventType::KeyUp, false)?);
        require(
            actions.try_recv().is_err(),
            "Holding Space repeated the reorder action",
        )?;
        settings.window.makeFirstResponder(None);
        let source = &grips[i];
        let target = &grips[1 - i];
        source.mouseDown(&*event(NSEventType::LeftMouseDown, source)?);
        source.mouseDragged(&*event(NSEventType::LeftMouseDragged, target)?);
        source.mouseUp(&*event(NSEventType::LeftMouseUp, target)?);
        require(
            actions.try_recv() == Ok(expected),
            "Drag and move button disagree",
        )?;
    }
    model.rings.swap(0, 1);
    model.rows.swap(0, 1);
    model.added_providers = Some(vec!["claude".into(), "codex".into()]);
    shell.apply(model.clone());
    let reordered = document()?;
    require(
        button(&reordered, &reorder("claude", "codex"))?.isEnabled()
            && button(&reordered, &edit)?.accessibilityPerformPress()
            && button(&*document()?, &stop).is_err()
            && actions.try_recv().is_err(),
        "Edit ended after reordering, or Done failed to close it",
    )?;
    let open = Action::SelectProvider("claude".into());
    let browse = document()?;
    require(
        button(&browse, &open)?.accessibilityPerformPress()
            && actions.try_recv() == Ok(open)
            && button(&browse, &edit)?.accessibilityPerformPress(),
        "Provider detail or Edit is inaccessible",
    )?;
    shell.apply(DesktopState::default());
    shell.apply(model.clone());
    require(
        button(&*document()?, &stop).is_err() && actions.try_recv().is_err(),
        "Edit stayed active after leaving providers",
    )?;
    let menu = shell.notch.make_menu(&model, false);
    require(menu.numberOfItems() == 6, "Missing ordered account actions")?;
    for (index, id) in [(3, "claude"), (4, "codex")] {
        menu.performActionForItemAtIndex(index);
        require(
            actions.try_recv() == Ok(Action::OpenAccounts(id.into())),
            "Wrong quick account order",
        )?;
    }
    println!(
        "PASS AppKit provider arrows, Space and local drags agree in both directions, ordered account menu"
    );
    Ok(())
}
