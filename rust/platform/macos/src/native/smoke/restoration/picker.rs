//! Exercise actual sheet controls in an isolated shell. The engine tests
//! independently verify saves, duplicate presses and account-scoped retries.
use super::*;
use crate::native::button::Button;
use coderim_presentation::provider::{Choice, Status};
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSView, NSWindow};
use objc2_foundation::NSString;

fn cards(shell: &Shell) -> Result<Retained<NSView>, String> {
    shell
        .picker
        .borrow()
        .as_ref()
        .and_then(|p| p.scroll.documentView())
        .ok_or_else(|| "No picker document".into())
}

fn search(shell: &Shell, text: &str) -> Result<(), String> {
    let search = shell
        .picker
        .borrow()
        .as_ref()
        .ok_or("No picker")?
        .search
        .clone();
    search.setStringValue(&NSString::from_str(text));
    // SAFETY: The control and its delegate live for this test invocation.
    let sent = unsafe { search.sendAction_to(search.action(), search.target().as_deref()) };
    require(sent, "Picker search was detached")
}

fn press(shell: &Shell, actions: &Receiver<Action>, action: Action) -> Result<(), String> {
    let item = button(&*cards(shell)?, &action)?;
    item.scrollRectToVisible(item.bounds());
    require(
        item.accessibilityPerformPress() && actions.try_recv() == Ok(action),
        "Wrong sheet target",
    )
}

fn focused(window: &NSWindow, action: &Action) -> bool {
    window
        .firstResponder()
        .and_then(|v| v.downcast::<Button>().ok())
        .is_some_and(|v| v.sends(action))
}

pub(super) fn exercise(
    shell: &Shell,
    actions: &Receiver<Action>,
    rows: &DesktopState,
    ids: [&str; 7],
) -> Result<(), String> {
    let w = &shell.settings;
    let mut model = rows.clone();
    model.added_providers = Some(vec![]);
    model.provider_choices = coderim_contracts::catalog()
        .iter()
        .map(|d| Choice {
            id: d.id.clone(),
            status: if matches!(d.id.as_str(), "codex" | "ollama-local") {
                Status::Ready
            } else {
                Status::Setup
            },
            detail: "Synthetic connection".into(),
            retry: None,
        })
        .collect();
    w.window.setContentSize(NSSize::new(980., 680.));
    shell.apply(model.clone());
    shell.open_picker();
    require(
        shell.picker.borrow().as_ref().is_some_and(|p| {
            w.window.attachedSheet().as_ref() == Some(&p.panel) && p.panel.alphaValue() == 0.
        }),
        "AppKit sheet not attached invisibly",
    )?;
    let shortcut = objc2_foundation::ns_string!("u");
    let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,NSPoint::ZERO,NSEventModifierFlags::Command,0.,w.window.windowNumber(),None,shortcut,shortcut,false,32,
    ).ok_or("No Command-U event")?;
    shell
        .app
        .mainMenu()
        .ok_or("No application menu")?
        .performKeyEquivalent(&event);
    require(
        actions.try_recv().is_err() && shell.picker.borrow().is_some(),
        "Shortcut dismissed provider sheet",
    )?;
    require(
        cards(shell)?
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<Button>().ok())
            .all(|b| b.keyEquivalent().length() == 0),
        "The first card captured Return",
    )?;
    search(shell, "o")?;
    for id in ["codex", "ollama-local"] {
        let intent = Action::Command(format!("picker-add/{id}"));
        if id == "codex" {
            let item = button(&*cards(shell)?, &intent)?;
            let panel = shell.picker.borrow().as_ref().unwrap().panel.clone();
            let enter = objc2_foundation::ns_string!("\r");
            let key=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO,NSEventModifierFlags::empty(),0.,panel.windowNumber(),None,enter,enter,false,36,
            ).ok_or("Missing Return event")?;
            require(
                !panel.performKeyEquivalent(&key) && actions.try_recv().is_err(),
                "Search Return activated a card",
            )?;
            require(panel.makeFirstResponder(Some(&item)), "Cannot focus Add")?;
            item.keyDown(&key);
            require(
                actions.try_recv() == Ok(intent.clone()),
                "Focused Return did not Add",
            )?;
        } else {
            press(shell, actions, intent.clone())?;
        }
        shell.dispatch(intent.clone());
        require(
            actions.try_recv().is_err() && !button(&*cards(shell)?, &intent)?.isEnabled(),
            "Duplicate Add was accepted",
        )?;
        let i = model
            .provider_choices
            .iter()
            .position(|c| c.id == id)
            .unwrap();
        if id == "codex" {
            model.provider_choices[i].status = Status::SaveFailed;
            for _ in 0..2 {
                shell.apply(model.clone());
                require(
                    button(&*cards(shell)?, &intent)?.isEnabled(),
                    "A repeated save failure locked Add",
                )?;
                press(shell, actions, intent.clone())?;
            }
        }
        model.added_providers.as_mut().unwrap().push(id.into());
        model.provider_choices[i].status = Status::Checking;
        shell.apply(model.clone());
        if id == "ollama-local" {
            let retry = format!("picker-retry/{id}/123");
            model.provider_choices[i].status = Status::Failed;
            model.provider_choices[i].retry = Some(retry.clone());
            shell.apply(model.clone());
            press(shell, actions, Action::Command(retry))?;
        }
        model.provider_choices[i].status = Status::Registered;
        model.provider_choices[i].retry = None;
        shell.apply(model.clone());
        require(
            shell
                .picker
                .borrow()
                .as_ref()
                .is_some_and(|p| p.search.stringValue().to_string() == "o"),
            "Add cleared sheet search",
        )?;
    }
    println!(
        "PASS one AppKit sheet and query, two registrations, duplicate prevention, repeated save failure, retry and Return"
    );
    shell.close_picker();
    for (width, height) in [(464., 380.), (872., 604.), (980., 680.)] {
        w.window.setContentSize(NSSize::new(width, height));
        shell.open_picker();
        for id in ids.into_iter().chain(["codex"]) {
            let query = &id[0..1];
            search(shell, query)?;
            let target = Action::SelectProvider(id.into());
            let control = button(&*cards(shell)?, &target)?;
            control.scrollRectToVisible(control.bounds());
            let top = shell
                .picker
                .borrow()
                .as_ref()
                .unwrap()
                .scroll
                .documentVisibleRect()
                .origin
                .y;
            press(shell, actions, target.clone())?;
            shell.dispatch(Action::Command("picker-retry/codex/123".into()));
            require(
                shell.picker.borrow().is_some()
                    && control.accessibilityPerformPress()
                    && actions.try_recv().is_err(),
                "Sheet dismissed too early or accepted actions during navigation",
            )?;
            let mut detail = DesktopState {
                section: Section::Providers,
                selected_provider: Some(id.into()),
                ..Default::default()
            };
            detail.rows.push(Row {
                title: "Back".into(),
                detail: "70 providers".into(),
                action: Some(Action::OpenSection(Section::Providers)),
            });
            for _ in 0..16 {
                detail.rows.push(Row {
                    title: id.into(),
                    detail: "Fixture detail line".into(),
                    action: None,
                });
            }
            shell.apply(detail.clone());
            require(
                w.scroll.documentVisibleRect().origin.y.abs() < 0.5
                    && shell.picker.borrow().is_none()
                    && w.window.attachedSheet().is_none(),
                "Sheet detail was scrolled or the picker was still attached",
            )?;
            w.scroll.contentView().scrollToPoint(NSPoint::new(0., 109.));
            let offset = w.scroll.documentVisibleRect().origin.y;
            detail.rows[9].detail.push_str(" · checked");
            shell.apply(detail);
            require(
                (w.scroll.documentVisibleRect().origin.y - offset).abs() < 1.,
                "Refresh moved detail",
            )?;
            shell.apply(model.clone());
            let sheet = shell.picker.borrow();
            let p = sheet.as_ref().ok_or("Back did not reopen picker")?;
            require(
                p.search.stringValue().to_string() == query
                    && (p.scroll.documentVisibleRect().origin.y - top).abs() < 1.
                    && focused(&p.panel, &target),
                &format!(
                    "Lost picker origin for {id} at {width}, top {top}, restored {}, focused {}",
                    p.scroll.documentVisibleRect().origin.y,
                    focused(&p.panel, &target)
                ),
            )?;
        }
        shell.close_picker();
    }
    println!(
        "PASS 21 AppKit setup routes and 3 registered routes restore picker query, scroll and focus"
    );
    shell.open_picker();
    search(shell, "private search")?;
    shell.dispatch(Action::SetPrivacy(true));
    shell.apply(model.clone());
    require(
        actions.try_recv() == Ok(Action::SetPrivacy(true))
            && shell.picker.borrow().is_none()
            && w.window.attachedSheet().is_none()
            && shell.model.borrow().privacy
            && shell.model.borrow().provider_choices.is_empty(),
        "Privacy preserved the sheet or accepted a stale response",
    )?;
    shell.apply(DesktopState {
        privacy: true,
        ..Default::default()
    });
    shell.apply(model);
    println!("PASS pending sheet navigation, privacy dismissal and stale response");
    Ok(())
}
