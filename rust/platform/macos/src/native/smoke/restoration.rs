//! Regression 020. Recreate the actual sorted catalog and its long service
//! descriptions, including transitions while the old clip view is scrolled.
use super::{Shell, capture, require, settings::button};
use coderim_presentation::{DesktopAction as Action, DesktopState, Options, Row, Section};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSAccessibility, NSControl, NSPopUpButton, NSSegmentedControl, NSSwitch};
use objc2_foundation::{NSPoint, NSSize};
use std::sync::mpsc::Receiver;
mod navigation;
mod picker;
mod reorder;

pub(super) fn exercise(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    let w = &shell.settings;
    let scroll = &w.scroll;
    let content = w.window.contentView().ok_or("Settings window missing")?;
    let model = DesktopState {
        section: Section::Providers,
        rows: coderim_contracts::catalog()
            .iter()
            .map(|p| Row {
                title: p.display_name().into(),
                detail: p.guide.clone(),
                action: Some(Action::SelectProvider(p.id.clone())),
            })
            .collect(),
        ..DesktopState::default()
    };
    let ids = [
        "ibmbob",
        "bedrock",
        "azureopenai",
        "doubao",
        "openrouter",
        "groq",
        "gemini",
    ];
    autoreleasepool(|_| picker::exercise(shell, actions, &model, ids))?;
    let mut passed = 0;
    for (width, height) in [(464., 380.), (872., 604.), (980., 680.)] {
        w.window.setContentSize(NSSize::new(width, height));
        shell.apply(model.clone());
        for id in ids {
            let action = Action::SelectProvider(id.into());
            let row = button(
                &*scroll.documentView().ok_or("Missing provider list")?,
                &action,
            )?;
            row.scrollRectToVisible(row.bounds());
            let pos = scroll.documentVisibleRect().origin.y;
            require(
                w.window.makeFirstResponder(Some(&row))
                    && row.accessibilityPerformPress()
                    && actions.try_recv() == Ok(action.clone()),
                "List row failed to activate provider detail",
            )?;
            let p = coderim_contracts::provider(id).ok_or("Unknown service")?;
            let mut detail = DesktopState {
                section: Section::Providers,
                selected_provider: Some(id.into()),
                ..Default::default()
            };
            detail.rows.push(Row {
                title: "All providers".into(),
                detail: "70 providers".into(),
                action: Some(Action::OpenSection(Section::Providers)),
            });
            detail.rows.push(Row {
                title: p.display_name().into(),
                detail: p.guide.clone(),
                action: None,
            });
            for _ in 0..12 {
                detail.rows.push(Row {
                    title: "Connection".into(),
                    detail: p.guide.clone(),
                    action: None,
                });
            }
            detail.rows.push(Row {
                title: "Connect".into(),
                detail: String::new(),
                action: Some(Action::Connect(id.into())),
            });
            shell.apply(detail.clone());
            content.layoutSubtreeIfNeeded();
            let top = scroll.documentVisibleRect().origin.y;
            require(
                top.abs() < 0.01,
                &format!("{id} detail starts at {top} on {width}"),
            )?;
            if id == "bedrock" {
                capture(&content, &format!("bedrock-{width}.png"))?;
            }
            let clip = scroll.contentView();
            clip.scrollToPoint(NSPoint::new(0., 108.));
            scroll.reflectScrolledClipView(&clip);
            let before = scroll.documentVisibleRect().origin.y;
            detail.status = "Refreshing".into();
            shell.apply(detail);
            require(
                (scroll.documentVisibleRect().origin.y - before).abs() < 1.,
                "Detail jumped on refresh",
            )?;
            let back = Action::OpenSection(Section::Providers);
            let back_button = button(
                &*scroll.documentView().ok_or("Missing provider detail")?,
                &back,
            )?;
            require(
                back_button.accessibilityPerformPress() && actions.try_recv() == Ok(back),
                "Back button action failed",
            )?;
            shell.apply(model.clone());
            require(
                (scroll.documentVisibleRect().origin.y - pos).abs() < 1.
                    && w.window
                        .firstResponder()
                        .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                        .is_some_and(|b| b.sends(&action)),
                "Back lost provider position or focus",
            )?;
            passed += 1;
        }
    }
    println!(
        "PASS {passed} provider transitions at 464x380, 872x604, 980x680, top 0, refresh and Back"
    );
    let mut state = DesktopState {
        section: Section::General,
        ..Default::default()
    };
    for (i, key) in ["cached", "week", "cadence"].into_iter().enumerate() {
        state.rows.push(Row {
            title: key.to_owned(),
            detail: "Fixture".into(),
            action: Some(Action::Command(key.into())),
        });
        if i == 0 {
            state.form.switches.insert(i, true);
        } else {
            state.form.menus.insert(
                i,
                Options {
                    selection: 0,
                    labels: vec!["A".into(), "B".into()],
                    segmented: i == 1,
                },
            );
        }
    }
    shell.apply(state);
    let page = scroll
        .documentView()
        .ok_or("Missing native settings form")?;
    for item in page
        .subviews()
        .iter()
        .filter_map(|v| v.downcast::<NSControl>().ok())
    {
        let expected = if let Some(p) = item.downcast_ref::<NSPopUpButton>() {
            p.selectItemAtIndex(1);
            "choose/cadence/1"
        } else if let Some(s) = item.downcast_ref::<NSSegmentedControl>() {
            s.setSelectedSegment(1);
            "choose/week/1"
        } else if let Some(s) = item.downcast_ref::<NSSwitch>() {
            require(s.state() == 1, "Wrong switch value")?;
            s.setState(0);
            "cached"
        } else {
            continue;
        };
        require(
            item.accessibilityLabel().is_some_and(|s| s.length() > 0),
            "Missing form label",
        )?;
        // SAFETY: each control is bound by the test window's live document.
        unsafe {
            item.sendAction_to(item.action(), item.target().as_deref());
        }
        require(
            actions.try_recv() == Ok(Action::Command(expected.into())),
            "Wrong explicit form choice",
        )?;
        passed += 1;
    }
    require(passed == 24, "Switch, popup or segmented control missing")?;
    println!("PASS AppKit typed switch, menu and segmented control values and actions");
    let entry = button(&w.sidebar, &Action::OpenSection(Section::Usage))?;
    let frame = entry.frame();
    entry.hover_fill(true);
    entry.hover_fill(false);
    require(
        entry.frame() == frame && actions.try_recv().is_err(),
        "Hover changed layout or selection",
    )?;
    println!("PASS setting hover enter and exit without layout or activation");
    reorder::exercise(shell, actions)?;
    autoreleasepool(|_| navigation::exercise(shell))?;
    session_copy_targets(shell)?;
    account_window(shell, actions)?;
    Ok(())
}

fn session_copy_targets(shell: &Shell) -> Result<(), String> {
    use coderim_presentation::usage::{Item, Section as Block, UsagePage};
    use objc2_app_kit::NSTextField;
    let ids = ["example-session-root", "example-session-child"];
    shell.apply(DesktopState {
        section: Section::Usage,
        usage: Some(UsagePage {
            sections: vec![Block {
                title: "Sessions".into(),
                content: ids
                    .iter()
                    .map(|id| Item::Identifier((*id).into()))
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    let page = shell
        .settings
        .scroll
        .documentView()
        .ok_or("Missing session document")?;
    // Resolve the two buttons to their fields without writing the system pasteboard.
    for (tag, id) in [-3001, -3002].into_iter().zip(ids) {
        let copy = button(&page, &Action::Command(format!("copy-usage-id/{tag}")))?;
        let field = page
            .viewWithTag(tag)
            .and_then(|v| v.downcast::<NSTextField>().ok())
            .ok_or("Missing session ID")?;
        require(
            copy.isEnabled() && field.isSelectable() && field.stringValue().to_string() == id,
            "Wrong session ID copy target",
        )?;
    }
    println!("PASS separate AppKit copy targets for two session identifiers");
    Ok(())
}

fn account_window(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    let accounts = &shell.account_window;
    let window = &accounts.window;
    let view = window.contentView().ok_or("No account root")?;
    let mut sample = DesktopState {
        section: Section::Usage,
        status: "Profile references stay in this Mac’s Keychain.".into(),
        ..Default::default()
    };
    let mut rows = Vec::new();
    let choice = |title: &str, detail: &str, id: &str| Row {
        title: title.into(),
        detail: detail.into(),
        action: Some(Action::Command(id.into())),
    };
    for index in 0..12 {
        for name in [
            "account-launch",
            "account-login",
            "account-view",
            "account-switch",
            "account-remove",
        ] {
            rows.push(choice(
                name,
                &format!("Sample user · Workspace {}", index + 1),
                &format!("{name}/{index}"),
            ));
        }
    }
    rows.push(choice("Save", "Verify before saving", "account-save"));
    rows.push(choice("Sign in", "Official CLI", "account-new"));
    rows.push(choice("Add profile", "CODEX_HOME", "account-add"));
    sample.accounts = Some(coderim_presentation::AccountPanel {
        provider: "codex".into(),
        rows,
        busy: false,
        reviewing: false,
    });
    shell.apply(sample.clone());
    require(
        window.contentMinSize() == NSSize::new(500., 300.),
        "Account minimum size",
    )?;
    for (w, h) in [(560., 400.), (500., 300.)] {
        window.setContentSize(NSSize::new(w, h));
        for count in [0usize, 1] {
            let mut subset = sample.clone();
            subset.accounts.as_mut().unwrap().rows.drain(count * 5..60);
            accounts.render(&subset, true);
            view.layoutSubtreeIfNeeded();
            let page = accounts
                .scroll
                .documentView()
                .ok_or("Missing empty account list")?;
            require(
                button(&view, &Action::Command("account-close".into()))?.isEnabled()
                    && button(&page, &Action::Command("account-view/0".into())).is_ok()
                        == (count == 1)
                    && button(&page, &Action::Command("account-view/1".into())).is_err(),
                "Incorrect empty or single-account window",
            )?;
        }
        accounts.render(&sample, true);
        view.layoutSubtreeIfNeeded();
        require(
            window.isVisible()
                && button(&view, &Action::Command("account-save".into()))?.isEnabled()
                && button(&view, &Action::Command("account-new".into()))?.isEnabled(),
            "Account window did not open",
        )?;
        let page = accounts
            .scroll
            .documentView()
            .ok_or("Missing account list")?;
        for account in 0..12 {
            for choice in [
                "account-launch",
                "account-switch",
                "account-view",
                "account-login",
                "account-remove",
            ] {
                let control = button(&page, &Action::Command(format!("{choice}/{account}")))?;
                require(
                    control.accessibilityLabel().is_some_and(|s| {
                        s.to_string()
                            .contains(&format!("Workspace {}", account + 1))
                    }),
                    "Account control is missing its workspace",
                )?;
                let f = control.frame();
                require(
                    f.origin.x >= 0.
                        && f.origin.x + f.size.width <= page.bounds().size.width + 0.5
                        && f.origin.y + f.size.height <= page.bounds().size.height + 0.5,
                    "Account action clipped",
                )?;
            }
        }
        require(
            page.bounds().size.height > accounts.scroll.bounds().size.height,
            "Expected scrolling account list",
        )?;
        capture(&view, &format!("accounts-{w}.png"))?;
        let action = Action::Command("account-view/11".into());
        let last = button(&page, &action)?;
        last.scrollRectToVisible(last.bounds());
        require(
            last.accessibilityPerformPress() && actions.try_recv() == Ok(action),
            "Wrong account action",
        )?;
        let end = button(&page, &Action::Command("account-remove/11".into()))?;
        require(
            window.makeFirstResponder(Some(&end)),
            "Cannot focus 12th account",
        )?;
        let done = button(&view, &Action::Command("account-close".into()))?;
        let mut reached = false;
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
        let tab = objc2_foundation::ns_string!("\t");
        let key=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0., window.windowNumber(), None,tab,tab,false,48
        ).ok_or("Missing account Tab event")?;
        for _ in 0..4 {
            window
                .firstResponder()
                .ok_or("No focused account control")?
                .keyDown(&key);
            let target = window
                .firstResponder()
                .and_then(|r| r.downcast::<crate::native::button::Button>().ok());
            if target.is_some_and(|b| b.same_control(&done)) {
                reached = true;
                break;
            }
        }
        require(reached, "Tab from the last account did not reach Done")?;
        require(
            accounts.scroll.documentVisibleRect().origin.y > 0.
                && button(&view, &Action::Command("account-add".into()))?
                    .visibleRect()
                    .size
                    .height
                    > 0.,
            "Account footer scrolled",
        )?;
    }
    window.close();
    require(
        actions.try_recv() == Ok(Action::Command("account-close".into()))
            && accounts.scroll.documentView().is_none(),
        "Close did not scrub account window",
    )?;
    shell.apply(DesktopState::default());
    shell.apply(sample);
    shell.dispatch(Action::SetPrivacy(true));
    require(
        actions.try_recv() == Ok(Action::SetPrivacy(true))
            && !window.isVisible()
            && accounts.scroll.documentView().is_none(),
        "Privacy left saved accounts visible",
    )?;
    shell.apply(DesktopState {
        privacy: true,
        ..Default::default()
    });
    shell.apply(DesktopState::default());
    println!(
        "PASS 0, 1, 12 saved accounts, same name in different workspaces, Tab to Done, close, reopen and privacy at both sizes"
    );
    Ok(())
}
