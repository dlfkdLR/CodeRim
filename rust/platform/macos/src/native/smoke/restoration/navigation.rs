//! Native view history is independent of the engine's filters and pages.
use super::*;
use crate::native::button::Button;
use coderim_presentation::usage::{Item, Rank, Section as Block, UsagePage};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

fn row(index: u64, generation: u64) -> Action {
    Action::Command(format!("usage/expand/session/{index}/{generation}"))
}

fn model(index: u64, generation: u64) -> DesktopState {
    let items = (0..18)
        .map(|i| Rank {
            identity: if generation == 2 && matches!(i, 10 | 11) {
                21 - i
            } else {
                i
            },
            title: format!("Row {i}"),
            subtitle: "Synthetic".into(),
            count: 1200,
            share: 0.2,
            tint: None,
            expanded: Some(false),
            action: Some(row(i, generation)),
            detail: vec![],
        })
        .collect();
    DesktopState {
        section: Section::Usage,
        usage_details: true,
        reduce_motion: true,
        usage: Some(UsagePage {
            destination: index,
            origins: (index.saturating_sub(64)..=index).collect(),
            sections: vec![Block {
                title: "Sessions".into(),
                content: vec![Item::Ranking(items)],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn sidebar(shell: &Shell) -> Result<(), String> {
    let s = &shell.settings;
    let state = model(0, 0);
    shell.apply(state.clone());
    s.window.setContentSize(NSSize::new(980., 628.));
    let root = s.window.contentView().ok_or("No frame")?;
    let grip = root
        .subviews()
        .iter()
        .find(|v| v.frame().size.width == 6. && v.frame().origin.x == 213.)
        .ok_or("Missing sidebar grip")?;
    let selected = Action::OpenSection(Section::Usage);
    require(
        s.window
            .makeFirstResponder(Some(&*button(&s.sidebar, &selected)?)),
        "Cannot focus selected sidebar section",
    )?;
    for (point, expected) in [(140., 200.), (241., 241.), (291., 260.)] {
        for kind in [NSEventType::LeftMouseDragged, NSEventType::LeftMouseUp] {
            let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, NSPoint::new(point,200.), NSEventModifierFlags::empty(), 0., s.window.windowNumber(),None,1,1,1.,
            ).ok_or("Missing resize event")?;
            if kind == NSEventType::LeftMouseDragged {
                grip.mouseDragged(&ev);
            } else {
                grip.mouseUp(&ev);
            }
        }
        require(
            s.scroll.frame().origin.x == expected
                && button(&s.sidebar, &selected)?.isAccessibilitySelected()
                && s.window
                    .firstResponder()
                    .and_then(|r| r.downcast::<Button>().ok())
                    .is_some_and(|b| b.sends(&selected)),
            "Drag changed selected section or focus",
        )?;
    }
    s.toggle_sidebar(&state, &shell.delegate);
    require(
        s.sidebar.isHidden() && grip.isHidden() && s.scroll.frame().origin.x == 0.,
        "Manual sidebar hide failed",
    )?;
    s.toggle_sidebar(&state, &shell.delegate);
    require(
        s.scroll.frame().origin.x == 260. && !grip.isHidden(),
        "Manual sidebar show lost adjusted width",
    )?;
    s.window.setContentSize(NSSize::new(667., 508.));
    require(
        s.scroll.frame().origin.x == 54. && !s.sidebar.isHidden() && grip.isHidden(),
        "Compact and hidden sidebar conflated",
    )?;
    s.window.setContentSize(NSSize::new(980., 628.));
    require(
        s.scroll.frame().origin.x == 260.
            && button(&s.sidebar, &selected)?.isAccessibilitySelected(),
        "Expanded width or selection lost",
    )?;
    let reset=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseDragged,NSPoint::new(216.,120.),NSEventModifierFlags::empty(),0.,s.window.windowNumber(),None,2,1,1.,
    ).ok_or("Missing reset event")?;
    grip.mouseDragged(&reset);
    require(
        s.scroll.frame().origin.x == 216.,
        "Sidebar width did not reset",
    )?;
    println!("PASS sidebar drags 200/241/260, focus, manual hide, icon mode and width restoration");
    Ok(())
}

pub(super) fn exercise(shell: &Shell) -> Result<(), String> {
    sidebar(shell)?;
    let s = &shell.settings;
    s.window.setContentSize(NSSize::new(840., 508.));
    let select = |index: u64, generation: u64, top: f64| -> Result<(), String> {
        let view = s.scroll.documentView().ok_or("Missing ranking")?;
        let target = button(&view, &row(index, generation))?;
        let clip = s.scroll.contentView();
        clip.scrollToPoint(NSPoint::new(0., top));
        s.scroll.reflectScrolledClipView(&clip);
        require(
            s.window.makeFirstResponder(Some(&target)) && target.visibleRect().size.height > 0.,
            "Cannot focus test ranking",
        )
    };
    let restored = |index: u64, generation: u64, top: f64| -> Result<(), String> {
        require(
            (s.scroll.documentVisibleRect().origin.y - top).abs() < 0.5
                && s.window
                    .firstResponder()
                    .and_then(|r| r.downcast::<Button>().ok())
                    .is_some_and(|b| b.sends(&row(index, generation))),
            &format!(
                "History restoration lost scroll or control at {top}, actual {}",
                s.scroll.documentVisibleRect().origin.y
            ),
        )
    };
    for i in 0..=65 {
        shell.apply(model(i, 1));
        select(10, 1, 200. + i as f64)?;
    }
    for i in (1..65).rev() {
        let mut busy = model(i, 2);
        let page = busy.usage.as_mut().unwrap();
        page.busy = true;
        page.sections.clear();
        shell.apply(busy);
        shell.apply(model(i, 2));
        restored(11, 2, 200. + i as f64)?;
    }
    shell.apply(model(0, 1));
    require(
        s.scroll.documentVisibleRect().origin.y.abs() < 0.5,
        "Expired position restored",
    )?;
    select(10, 1, 250.)?;
    s.find();
    require(s.search.currentEditor().is_some(), "Missing search focus")?;
    let mut query = model(1, 1);
    query.search = "Orion".into();
    shell.apply(query);
    shell.apply(model(0, 2));
    restored(11, 2, 250.)?;
    let mut other = model(1, 1);
    other.usage.as_mut().unwrap().navigation_epoch = 1;
    shell.apply(other);
    shell.apply(model(0, 2));
    require(
        s.scroll.documentVisibleRect().origin.y.abs() < 0.5,
        "Restored stale location across scopes",
    )?;
    println!(
        "PASS history 1/32/33/64/65, busy to settled focus by identity, search cancellation, expired and revoked scopes"
    );
    Ok(())
}
