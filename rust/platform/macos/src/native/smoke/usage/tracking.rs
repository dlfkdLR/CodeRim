//! Drive the actual chart buttons with local AppKit input, never global events.
use super::*;
use coderim_presentation::usage::{self as model, Metric, Point, UsagePage};
use objc2::rc::Retained;
use objc2_app_kit::NSWindow;

fn fixture(total: i64, selected: usize) -> DesktopState {
    let metric = |name: &str, value| Metric {
        title: name.into(),
        value: Some(value),
        compact: false,
        note: String::new(),
        action: None,
    };
    let mut block = model::Section {
        title: "Daily usage".into(),
        card: true,
        ..Default::default()
    };
    block.content.push(Item::Today(
        metric("Tokens", total),
        vec![metric("Input", total / 2)],
    ));
    for (style, unit, title) in [
        (PlotStyle::Stacked, Unit::Tokens, "Tokens"),
        (PlotStyle::Cost, Unit::UsdNanos, "Cost"),
    ] {
        let points = (0..7)
            .map(|i| Point {
                axis: format!("Dec {}", i + 22),
                description: format!("Dec {} · {title} · {i}", i + 22),
                values: Some(vec![i as i128]),
                partial: false,
                selected: i == selected,
                action: Some(DesktopAction::Command(format!("bucket/{i}"))),
            })
            .collect();
        block.content.push(Item::Chart(model::Chart {
            title: title.into(),
            style,
            unit,
            points,
            series: vec![],
            scope: 55,
        }));
    }
    DesktopState {
        visible: false,
        usage: Some(UsagePage {
            sections: vec![block],
            destination: 17,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn mouse(window: &NSWindow, at: NSPoint, kind: NSEventType) -> Result<Retained<NSEvent>, String> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,at,NSEventModifierFlags::empty(),0.,window.windowNumber(),None,1,1,1.,
    ).ok_or_else(||"Cannot create chart event".to_owned())
}

fn key(window: &NSWindow, keycode: u16) -> Result<Retained<NSEvent>, String> {
    let symbol = if keycode == 124 {
        ns_string!("\u{f703}")
    } else {
        ns_string!("\r")
    };
    NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,NSPoint::ZERO,NSEventModifierFlags::empty(),0.,window.windowNumber(),None,
        symbol,symbol,false,keycode,
    ).ok_or_else(||"Cannot create local chart key".into())
}

pub(in crate::native::smoke) fn tracking(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
) -> Result<(), String> {
    let window = &shell.settings.window;
    let document = || {
        shell
            .settings
            .scroll
            .documentView()
            .ok_or("Missing chart document")
    };
    shell.apply(fixture(1200, 1));
    shell.show_settings();
    let plots = document()?
        .subviews()
        .iter()
        .filter_map(|v| v.downcast::<Plot>().ok())
        .collect::<Vec<_>>();
    require(plots.len() == 2, "Missing cost/token charts")?;
    for plot in &plots {
        plot.scrollRectToVisible(plot.bounds());
        let marks = plot.subviews();
        let start = marks.objectAtIndex(0);
        let at = |i| {
            let size = plot.bounds().size;
            plot.convertPoint_toView(
                NSPoint::new((i as f64 + 0.5) * size.width / 7., size.height / 2.),
                None,
            )
        };
        let expected = DesktopAction::Command("bucket/3".into());
        start.mouseDown(&*mouse(window, at(0), NSEventType::LeftMouseDown)?);
        for i in 1..=3 {
            start.mouseDragged(&*mouse(window, at(i), NSEventType::LeftMouseDragged)?);
        }
        require(
            actions.try_recv().is_err(),
            "Chart drag submitted intermediate values",
        )?;
        start.mouseUp(&*mouse(window, at(3), NSEventType::LeftMouseUp)?);
        require(
            actions.try_recv() == Ok(expected.clone()),
            "Horizontal chart drag selected the wrong day",
        )?;
        let mut vertical = at(0);
        start.mouseDown(&*mouse(window, vertical, NSEventType::LeftMouseDown)?);
        vertical.y -= 16.;
        start.mouseDragged(&*mouse(window, vertical, NSEventType::LeftMouseDragged)?);
        vertical.x += 80.;
        start.mouseUp(&*mouse(window, vertical, NSEventType::LeftMouseUp)?);
        require(
            actions.try_recv().is_err(),
            "Chart selected a day during vertical scroll",
        )?;
        let third = marks.objectAtIndex(2);
        require(
            window.makeFirstResponder(Some(&third)),
            "Cannot focus the third day",
        )?;
        third.keyDown(&*key(window, 124)?);
        let focus = window
            .firstResponder()
            .and_then(|v| v.downcast::<NSView>().ok())
            .ok_or("Missing interval focus")?;
        require(
            focus == marks.objectAtIndex(3),
            "Right arrow left the active chart",
        )?;
        focus.keyDown(&*key(window, 36)?);
        require(
            actions.try_recv() == Ok(expected.clone())
                && focus.accessibilityPerformPress()
                && actions.try_recv() == Ok(expected)
                && actions.try_recv().is_err(),
            "Chart drag, Return and VoiceOver selected different intervals",
        )?;
    }
    shell.apply(fixture(8800, 3));
    for (tag, value) in [(-1001, 8800), (-2001, 4400)] {
        let field = document()?
            .viewWithTag(tag)
            .and_then(|v| v.downcast::<NSTextField>().ok())
            .ok_or("Missing final numeric field")?;
        let shown = model::tokens(value, false);
        require(
            field.stringValue().to_string() == shown
                && field
                    .accessibilityLabel()
                    .is_some_and(|s| s.to_string().contains(&shown)),
            "A transient count replaced the confirmed value",
        )?;
    }
    for plot in document()?
        .subviews()
        .iter()
        .filter_map(|v| v.downcast::<Plot>().ok())
    {
        let mark = plot.subviews().objectAtIndex(3);
        require(
            mark.isAccessibilitySelected()
                && mark.toolTip() == mark.accessibilityLabel()
                && mark
                    .toolTip()
                    .is_some_and(|t| t.to_string().contains("Dec 25")),
            "Selection, tooltip, date or AX description diverged",
        )?;
    }
    let mut replacement = fixture(90, 0);
    replacement.task_revision += 1;
    replacement.reduce_motion = true;
    shell.apply(replacement);
    let stale = plots[0].subviews().objectAtIndex(3);
    require(
        !stale.accessibilityPerformPress() && actions.try_recv().is_err(),
        "Detached plot dispatched a bucket",
    )?;
    capture(&*document()?, "usage-input-after-account-change.png")?;
    window.close();
    println!(
        "PASS token/cost three-interval drag, vertical cancellation, focus, Return, VoiceOver and confirmed totals"
    );
    Ok(())
}
