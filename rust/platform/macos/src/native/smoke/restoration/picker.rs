//! Exercise actual sheet controls in an isolated shell. The engine tests
//! independently verify saves, duplicate presses and account-scoped retries.
use super::*;
use crate::native::button::Button;
use coderim_presentation::provider::{Choice, Status};
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSTextField, NSView, NSWindow};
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

pub(super) fn check_rows(page: &NSView) -> Result<Vec<String>, String> {
    let mut controls = Vec::<objc2_foundation::NSRect>::new();
    let mut ids = Vec::new();
    for child in page.subviews().iter().filter(|v| !v.isHidden()) {
        let r = child.frame();
        require(
            r.origin.x >= -0.5
                && r.origin.y >= -0.5
                && r.origin.x + r.size.width <= page.bounds().size.width + 0.5
                && r.origin.y + r.size.height <= page.bounds().size.height + 0.5,
            "Provider row overflows the document",
        )?;
        if let Some(text) = child.downcast_ref::<NSTextField>() {
            require(
                text.sizeThatFits(NSSize::new(r.size.width, 10000.)).height <= r.size.height + 1.,
                "Provider label is clipped",
            )?;
        }
        let Some(button) = child.downcast_ref::<Button>() else {
            continue;
        };
        require(
            button
                .accessibilityLabel()
                .is_some_and(|label| label.length() > 0)
                && (button.title().length() == 0
                    || button.sizeThatFits(NSSize::new(4000., 200.)).width <= r.size.width + 1.),
            "Provider command has no accessible name or its visible name is clipped",
        )?;
        for other in &controls {
            require(
                r.origin.x + r.size.width <= other.origin.x + 0.5
                    || other.origin.x + other.size.width <= r.origin.x + 0.5
                    || r.origin.y + r.size.height <= other.origin.y + 0.5
                    || other.origin.y + other.size.height <= r.origin.y + 0.5,
                "Overlapping provider commands",
            )?;
        }
        controls.push(r);
        if let Some(Action::SelectProvider(id)) = button.navigation_action() {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn search_cases(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    let ids = check_rows(&*cards(shell)?)?;
    require(
        ids.len() == coderim_contracts::catalog().len()
            && ids.starts_with(&["codex".into(), "claude".into()]),
        "Missing catalog choices or local sources",
    )?;
    search(shell, "Open AI")?;
    let matches = check_rows(&*cards(shell)?)?;
    require(
        matches.first().is_some_and(|id| id == "openai")
            && matches.iter().any(|id| id == "codex")
            && matches.iter().any(|id| id == "azureopenai"),
        "An alias outranked the exact product name or a related product was lost",
    )?;
    search(shell, "클로드 코드")?;
    require(
        check_rows(&*cards(shell)?)?
            .first()
            .is_some_and(|id| id == "claude"),
        "Korean search did not find Claude Code",
    )?;
    search(shell, "no-such-example-provider")?;
    require(
        check_rows(&*cards(shell)?)?.is_empty(),
        "A stale row survived an empty search",
    )?;
    search(shell, "")?;
    require(
        check_rows(&*cards(shell)?)? == ids && actions.try_recv().is_err(),
        "Search started provider work or changed the catalog order",
    )
}

fn toolbar_search(shell: &Shell, mut model: DesktopState) -> Result<(), String> {
    let page = || shell.settings.scroll.documentView().ok_or("Missing list");
    let edit = Action::Command("edit-providers".into());
    let stop = Action::Disconnect("codex".into());
    let add = Action::Command("provider-picker".into());
    model.search = "Open AI".into();
    model.rows.retain(|row| {
        matches!(&row.action, Some(Action::SelectProvider(id)) if matches!(id.as_str(), "codex" | "openai" | "azureopenai"))
    });
    shell.apply(model.clone());
    require(
        button(&*page()?, &edit)?.accessibilityPerformPress()
            && button(&*page()?, &stop)?.isEnabled()
            && button(&*page()?, &add)?.accessibilityPerformPress(),
        "Filtered Edit or Add is unavailable",
    )?;
    require(
        shell
            .picker
            .borrow()
            .as_ref()
            .is_some_and(|p| p.search.stringValue().to_string() == model.search)
            && check_rows(&*cards(shell)?)?
                .first()
                .is_some_and(|id| id == "openai"),
        "Opening Add dropped a useful provider search",
    )?;
    search(shell, "코덱스")?;
    shell.close_picker();
    require(
        button(&*page()?, &stop).is_err()
            && shell.settings.search.stringValue().to_string() == model.search
            && focused(&shell.settings.window, &add),
        "Returning from Add changed the list search, lost focus or kept edit mode active",
    )?;
    model.search = "no-matching-provider".into();
    model.rows.clear();
    shell.apply(model);
    shell.open_picker();
    require(
        check_rows(&*cards(shell)?)?.len() == coderim_contracts::catalog().len(),
        "Opening Add from an empty search hid available providers",
    )?;
    shell.close_picker();
    Ok(())
}

fn compact_local(shell: &Shell, mut model: DesktopState) -> Result<(), String> {
    use objc2_app_kit::{NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua};
    let settings = &shell.settings;
    model.ko = true;
    model.added_providers = Some(vec!["codex".into(), "claude".into()]);
    model.limits_disabled = vec!["codex".into()];
    let codex = "기기 사용량만 표시 · 계정 한도 조회 꺼짐";
    for row in &mut model.rows {
        match &row.action {
            Some(Action::SelectProvider(id)) if id == "codex" => {
                row.detail = format!("{codex}\n이 Mac · a-local@example.invalid · 테스트 팀");
            }
            Some(Action::SelectProvider(id)) if id == "claude" => {
                row.detail = "35% 사용 · 5시간".into();
            }
            _ => {}
        }
    }
    for choice in &mut model.provider_choices {
        (choice.status, choice.detail) = match choice.id.as_str() {
            "codex" => (Status::Registered, format!("추가됨 · {codex}")),
            "claude" => (Status::Registered, "추가됨 · 확인됨".into()),
            "ollama-local" => (
                Status::Ready,
                "이 Mac에서 Ollama를 시작하고 모델을 불러오세요.".into(),
            ),
            _ => (
                Status::Setup,
                coderim_contracts::provider(&choice.id)
                    .unwrap()
                    .guide_ko
                    .clone(),
            ),
        };
    }
    settings.window.setContentSize(NSSize::new(464., 380.));
    shell.apply(model.clone());
    settings.render_scaled(&model, true, 1.5);
    let page = settings
        .scroll
        .documentView()
        .ok_or("No local provider page")?;
    require(
        check_rows(&page)? == ["codex", "claude"],
        "Local account rows went missing",
    )?;
    capture(
        &*settings.window.contentView().ok_or("No settings content")?,
        "providers-local-464-ko-large.png",
    )?;
    shell.open_picker();
    let panel = shell
        .picker
        .borrow()
        .as_ref()
        .ok_or("No compact picker")?
        .panel
        .clone();
    // SAFETY: The built-in appearance applies only to this hidden fixture window.
    panel.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }).as_deref());
    shell.picker.borrow().as_ref().unwrap().render();
    let content = panel
        .contentView()
        .ok_or("Missing compact picker content")?;
    require(
        check_rows(&*cards(shell)?)?.len() == model.provider_choices.len(),
        "Compact catalog counts disagree",
    )?;
    capture(&content, "provider-picker-464-ko.png")?;
    search(shell, "코덱스")?;
    require(
        check_rows(&*cards(shell)?)? == ["codex"],
        "Korean alias did not resolve to the local row",
    )?;
    capture(&content, "provider-search-464-ko.png")?;
    shell.close_picker();
    Ok(())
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
    search_cases(shell, actions)?;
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
        require(
            check_rows(&*cards(shell)?)?.len() == model.provider_choices.len(),
            "A registered choice disappeared from the new sheet",
        )?;
        let visit = |id: &str| -> Result<(), String> {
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
            )
        };
        for id in ids.into_iter().chain(["codex"]) {
            objc2::rc::autoreleasepool(|_| visit(id))?;
        }
        shell.close_picker();
    }
    println!(
        "PASS 21 AppKit setup routes and 3 registered routes restore picker query, scroll and focus"
    );
    shell.open_picker();
    search(shell, "provider search")?;
    shell.apply(DesktopState::default());
    require(
        shell.picker.borrow().is_none() && w.window.attachedSheet().is_none(),
        "Leaving providers did not dismiss the picker",
    )?;
    toolbar_search(shell, model.clone())?;
    compact_local(shell, model.clone())?;
    require(
        actions.try_recv().is_err(),
        "Browsing the sheet sent a provider command",
    )?;
    shell.apply(model);
    println!("PASS pending sheet navigation and picker dismissal");
    Ok(())
}
