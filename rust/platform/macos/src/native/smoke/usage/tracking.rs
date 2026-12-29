//! Drive the actual chart buttons with local AppKit input, never global events.
use super::*;
use coderim_presentation::usage::{self as model, Metric, Point, UsagePage};
use objc2::rc::Retained;
use objc2_app_kit::NSWindow;

fn fixture(total: i64, selected: usize) -> DesktopState {
    chart_fixture(total, selected, false)
}

fn chart_fixture(total: i64, selected: usize, lines: bool) -> DesktopState {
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
    let mut charts = vec![
        (PlotStyle::Stacked, Unit::Tokens, "Tokens"),
        (PlotStyle::Cost, Unit::UsdNanos, "Cost"),
    ];
    if lines {
        charts.push((PlotStyle::Lines, Unit::Tokens, "Model"));
    }
    for (style, unit, title) in charts {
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
            series: vec![model::Series {
                title: title.into(),
                count: 21,
                share: None,
                tint: 0,
                action: None,
                selected: false,
            }],
            scope: 55,
        }));
    }
    DesktopState {
        section: Section::Usage,
        visible: false,
        usage: Some(UsagePage {
            sections: vec![block],
            destination: 17,
            origins: vec![17],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn interval(shell: &Shell, plot: usize, day: usize) -> Result<Retained<NSView>, String> {
    shell
        .settings
        .scroll
        .documentView()
        .ok_or("Missing Usage document")?
        .subviews()
        .iter()
        .filter_map(|v| v.downcast::<Plot>().ok())
        .nth(plot)
        .and_then(|chart| chart.subviews().iter().nth(day))
        .ok_or_else(|| format!("Missing chart {plot} day {day}"))
}

fn focused(window: &NSWindow, target: &NSView) -> bool {
    window
        .firstResponder()
        .and_then(|v| v.downcast::<NSView>().ok())
        .as_deref()
        == Some(target)
}

fn interval_focus(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    let window = &shell.settings.window;
    let scroll = &shell.settings.scroll;
    let previous = window.contentView().ok_or("Missing content")?.bounds().size;
    window.setContentSize(NSSize::new(464., 380.));
    let start = chart_fixture(1200, 1, true);
    let select = |plot| -> Result<(), String> {
        shell.apply(start.clone());
        let mark = interval(shell, plot, 3)?;
        mark.scrollRectToVisible(mark.bounds());
        require(window.makeFirstResponder(Some(&mark)), "Cannot focus day")?;
        mark.keyDown(&*key(window, 36)?);
        require(
            actions.try_recv() == Ok(DesktopAction::Command("bucket/3".into())),
            "Return did not select the focused day",
        )
    };
    // Querying the interval replaces the charts with a loading page before
    // presenting the selected day. A settled frame alone skips this step.
    let mut busy = start.clone();
    let page = busy.usage.as_mut().ok_or("Missing loading page")?;
    page.busy = true;
    let range = model::Choice::command("Last 7 days", "usage/range/7", false);
    let links = Item::Links(vec![range.clone()]);
    page.sections[0].content = vec![links.clone()];
    let mut ready = chart_fixture(1200, 3, true);
    let content = &mut ready.usage.as_mut().ok_or("Missing usage page")?.sections[0].content;
    content.insert(0, links);
    content.insert(1, Item::Warning("Dec 25 includes partial data.".into()));
    for (plot, name) in ["Token", "Cost", "Line"].iter().enumerate() {
        select(plot)?;
        shell.apply(busy.clone());
        shell.apply(ready.clone());
        let selected = interval(shell, plot, 3)?;
        require(
            focused(window, &selected)
                && selected.isAccessibilitySelected()
                && selected.visibleRect().size.height > 0.,
            &format!("{name} interval lost keyboard focus across the loading page"),
        )?;
        selected.keyDown(&*key(window, 124)?);
        let next = interval(shell, plot, 4)?;
        require(
            focused(window, &next) && actions.try_recv().is_err(),
            &format!("Right arrow after selection left the {name} chart"),
        )?;
    }

    // A tab move during loading must win even if the report redraws again.
    select(2)?;
    shell.apply(busy.clone());
    let range_button = || {
        settings::button(
            &*scroll.documentView().ok_or("Missing usage page")?,
            &range.action,
        )
    };
    require(
        window.makeFirstResponder(Some(&*range_button()?)),
        "Cannot focus range",
    )?;
    let mut progress = busy.clone();
    progress
        .usage
        .as_mut()
        .ok_or("Missing loading page")?
        .sections[0]
        .content
        .push(Item::Text("Loading…".into()));
    shell.apply(progress);
    shell.apply(ready.clone());
    require(
        focused(window, &*range_button()?),
        "Reload stole keyboard focus from the chosen control",
    )?;

    // Moving focus to the sidebar does not navigate yet. Rebuilding
    // the sidebar must not give focus back to the old chart.
    select(2)?;
    shell.apply(busy.clone());
    let general = || {
        settings::button(
            &shell.settings.sidebar,
            &DesktopAction::OpenSection(Section::General),
        )
    };
    require(
        window.makeFirstResponder(Some(&*general()?)) && focused(window, &*general()?),
        "Cannot focus the sidebar while loading",
    )?;
    shell.apply(ready.clone());
    require(
        focused(window, &*general()?) && actions.try_recv().is_err(),
        "Reload stole sidebar focus or selected a section",
    )?;

    // Scroll without changing focus on a loading page long enough to move.
    let mut long = busy.clone();
    long.usage.as_mut().ok_or("Missing loading page")?.sections[0]
        .content
        .extend((0..35).map(|_| Item::Text("Loading…".into())));
    select(2)?;
    shell.apply(long);
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0., 52.));
    scroll.reflectScrolledClipView(&clip);
    let y = scroll.documentVisibleRect().origin.y;
    shell.apply(ready.clone());
    require(
        y > 0.
            && (scroll.documentVisibleRect().origin.y - y).abs() < 1.
            && !focused(window, &*interval(shell, 2, 3)?),
        "Reload undid a manual scroll on the loading page",
    )?;

    // A new account or date range can expose the same bucket command.
    select(1)?;
    shell.apply(busy.clone());
    let mut retired = ready.clone();
    retired.task_revision += 1;
    shell.apply(retired);
    require(
        !focused(window, &*interval(shell, 1, 3)?),
        "Reload reused an interval after account retirement",
    )?;

    select(1)?;
    shell.apply(busy);
    for item in &mut ready.usage.as_mut().ok_or("Missing usage page")?.sections[0].content {
        if let Item::Chart(chart) = item {
            chart.scope += 1;
        }
    }
    shell.apply(ready);
    for plot in 0..3 {
        require(
            !focused(window, &*interval(shell, plot, 3)?),
            "Reload reused an interval from a different scope",
        )?;
    }
    window.setContentSize(previous);
    require(
        actions.try_recv().is_err(),
        "Restoring focus issued a command",
    )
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
    interval_focus(shell, actions)?;
    window.close();
    println!(
        "PASS token/cost drag, vertical cancellation, Return, VoiceOver, confirmed totals and scoped token/cost/line focus through loading, sidebar focus, manual navigation and account change"
    );
    Ok(())
}
