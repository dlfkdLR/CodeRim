//! Exercise sign-in shortcuts and the settings toolbar in the synthetic Mac window.
use super::{Shell, require, settings::button, toolbar_back};
use crate::native::button::Button;
use coderim_presentation::{
    DesktopAction as Action, DesktopState, Row, Section,
    widget::{Page, Route},
};
use objc2_app_kit::NSAccessibility;
use objc2_foundation::NSSize;
use std::sync::mpsc::Receiver;

fn row(name: &str, action: Option<Action>) -> Row {
    Row {
        title: name.into(),
        detail: "Local profile fixture".into(),
        action,
    }
}
fn command(name: &str) -> Action {
    Action::Command(name.into())
}
fn focused(shell: &Shell, action: &Action) -> bool {
    shell
        .settings
        .window
        .firstResponder()
        .and_then(|r| r.downcast::<Button>().ok())
        .is_some_and(|b| b.sends(action))
}

pub(super) fn update_choices(shell: &Shell) -> Result<(), String> {
    use coderim_presentation::focus::UpdateMode::{Install, Manual, Notify};
    use objc2_app_kit::NSPopUpButton;
    let mut general = DesktopState {
        section: Section::General,
        rows: vec![row("앱 업데이트", Some(Action::CheckUpdates))],
        ko: true,
        ..Default::default()
    };
    general.form.menus.insert(0, Manual.options(true));
    shell.apply(general);
    let doc = shell
        .settings
        .scroll
        .documentView()
        .ok_or("Missing General page")?;
    let _manual = button(&doc, &Action::CheckUpdates)?;
    let popup = doc
        .subviews()
        .iter()
        .find_map(|v| v.downcast::<NSPopUpButton>().ok())
        .ok_or("Missing app update popup")?;
    require(
        popup.indexOfSelectedItem() == 0
            && popup
                .accessibilityLabel()
                .is_some_and(|label| label.to_string() == "앱 업데이트"),
        "Update picker label or initial state",
    )?;
    for (index, mode) in [(2, Install), (2, Install), (1, Notify), (0, Manual)] {
        popup.selectItemAtIndex(index);
        // SAFETY: the retained document owns both this popup and its target.
        unsafe {
            popup.sendAction_to(popup.action(), popup.target().as_deref());
        }
        require(
            shell.menu.automatic.get() == Some(mode),
            "Update picker lost the selected mode",
        )?;
    }
    shell.dispatch(command("choose/update-mode/3"));
    require(
        shell.menu.automatic.get() == Some(Manual),
        "Invalid update mode changed Sparkle",
    )?;
    shell.update_checks(None);
    shell.dispatch(command("choose/update-mode/2"));
    require(
        shell.menu.automatic.get().is_none(),
        "An unavailable updater became enabled",
    )?;
    println!("PASS General update picker, direct and repeated choices and unavailable updates");
    Ok(())
}

pub(super) fn exercise(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    let settings = &shell.settings;
    let w = &settings.window;
    let scroll = &settings.scroll;
    let doc = || scroll.documentView().ok_or("Missing General page");
    for width in [464., 980.] {
        w.setContentSize(NSSize::new(width, 435.));
        let accounts = Action::OpenAccounts("claude".into());
        let overview = Action::OpenWidget(Route {
            provider: "claude".into(),
            page: Page::Overview,
        });
        let mut model = DesktopState {
            section: Section::General,
            ko: true,
            ..Default::default()
        };
        model.form.searchable_settings = true;
        model.rows.push(row("Claude Code", Some(accounts.clone())));
        model
            .rows
            .push(row("사용량 표시", Some(command("expand/display"))));
        shell.apply(model.clone());
        let page = doc()?;
        let usage = button(&page, &overview)?;
        let manage = button(&page, &accounts)?;
        require(
            usage.frame().origin.x + usage.frame().size.width <= manage.frame().origin.x
                && usage.accessibilityPerformPress()
                && actions.try_recv() == Ok(overview)
                && manage.accessibilityPerformPress()
                && actions.try_recv() == Ok(accounts),
            "Usage and account shortcuts must be separate and service-specific",
        )?;

        let expand = button(&page, &command("expand/display"))?;
        require(
            expand.frame().size.width > page.frame().size.width * 0.72
                && expand
                    .accessibilityRole()
                    .is_some_and(|r| r.to_string() == "AXDisclosureTriangle")
                && !expand.isAccessibilityExpanded()
                && w.makeFirstResponder(Some(&expand))
                && expand.accessibilityPerformPress()
                && actions.try_recv() == Ok(command("expand/display")),
            "Disclosure row must be one focusable control",
        )?;
        model.rows[1].action = Some(command("collapse/display"));
        model
            .rows
            .push(row("캐시 입력 표시", Some(command("cached"))));
        model.form.switches.insert(2, true);
        shell.apply(model.clone());
        require(
            !expand.accessibilityPerformPress()
                && !manage.accessibilityPerformPress()
                && !usage.accessibilityPerformPress()
                && actions.try_recv().is_err(),
            "A retained control on the replaced General page still accepted a press",
        )?;
        // SAFETY: These buttons and their original targets are retained here
        // to simulate delayed native actions after a settings redraw.
        unsafe {
            manage.performClick(None);
            expand.performClick(None);
        }
        require(
            actions.try_recv().is_err(),
            "A detached button dispatched through target/action",
        )?;
        let expanded_page = doc()?;
        let collapse = button(&expanded_page, &command("collapse/display"))?;
        let old_switch = expanded_page
            .subviews()
            .iter()
            .find_map(|view| view.downcast::<objc2_app_kit::NSSwitch>().ok())
            .ok_or("Missing General switch")?;
        require(
            collapse.isAccessibilityExpanded() && focused(shell, &command("collapse/display")),
            "Expanding a group must preserve keyboard focus and expose its state",
        )?;

        let link = Action::SelectProvider("codex".into());
        let back = Action::OpenSection(Section::General);
        model.search = "코덱스 한도".into();
        model.rows.extend((0..12).map(|_| row("검색 결과", None)));
        model.rows.push(row("Codex 설정", Some(link.clone())));
        shell.apply(model.clone());
        // SAFETY: Keep the old document alive through the switch's delayed
        // target/action. It must reject a sender that is no longer attached.
        unsafe {
            old_switch.sendAction_to(old_switch.action(), old_switch.target().as_deref());
        }
        require(
            actions.try_recv().is_err(),
            "Old General switch changed a filtered page",
        )?;
        let button = button(&*doc()?, &link)?;
        button.scrollRectToVisible(button.bounds());
        let offset = scroll.documentVisibleRect().origin.y;
        require(
            offset > 0.
                && w.makeFirstResponder(Some(&button))
                && button.accessibilityPerformPress()
                && actions.try_recv() == Ok(link.clone()),
            "Filtered shortcut was not activated",
        )?;
        let detail = DesktopState {
            section: Section::Providers,
            selected_provider: Some("codex".into()),
            rows: vec![row("일반", Some(back.clone())), row("Codex", None)],
            ko: true,
            ..Default::default()
        };
        shell.apply(detail);
        toolbar_back(shell)?;
        require(
            actions.try_recv() == Ok(back),
            "Back must return to General",
        )?;
        shell.apply(model);
        require(
            (scroll.documentVisibleRect().origin.y - offset).abs() < 1.
                && focused(shell, &link)
                && settings.search.stringValue().to_string() == "코덱스 한도",
            "Back lost the filtered settings position, focus or query",
        )?;
        keep_switch_visible(shell)?;
        return_from_search(shell, actions)?;
    }
    println!(
        "PASS local usage and account shortcuts, disclosure accessibility and filtered General → provider → Back at two widths"
    );
    Ok(())
}

fn keep_switch_visible(shell: &Shell) -> Result<(), String> {
    use objc2_foundation::NSPoint;
    let form = |expanded: bool| {
        let mut model = DesktopState {
            section: Section::Notch,
            ..DesktopState::sample()
        };
        model.rows = vec![
            row("Show notch", Some(Action::ToggleVisible)),
            row("Expand on hover", Some(Action::ToggleHover)),
            row("Task alerts", Some(command("completion"))),
            row("Limit alerts", Some(Action::ToggleAlerts)),
        ];
        model.form = Default::default();
        if expanded {
            model
                .rows
                .push(row("Banners", Some(command("completion-banners"))));
            model.rows.push(row("Sounds", Some(command("sound"))));
        }
        for i in 0..model.rows.len() {
            model.form.switches.insert(i, i != 2 || expanded);
        }
        model
            .rows
            .push(row("Placement", Some(command("placement"))));
        model
            .rows
            .extend((0..10).map(|_| row("Notch preference", None)));
        model
    };
    let scroll = &shell.settings.scroll;
    shell.apply(form(false));
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0., 38.));
    scroll.reflectScrolledClipView(&clip);
    let top = scroll.documentVisibleRect().origin.y;
    require(top > 0., "Notch scroll test did not move")?;
    for expanded in [true, false] {
        shell.apply(form(expanded));
        require(
            (scroll.documentVisibleRect().origin.y - top).abs() < 1.,
            "Notch switch jumped on child visibility change",
        )?;
    }
    Ok(())
}

fn return_from_search(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    use objc2::msg_send;
    use objc2_foundation::ns_string;
    let settings = &shell.settings;
    let w = &settings.window;
    let scroll = &settings.scroll;
    let mut general = DesktopState {
        section: Section::General,
        ko: true,
        ..Default::default()
    };
    general.form.searchable_settings = true;
    let expand = command("expand/display");
    general.rows.extend((0..12).map(|_| row("환경 설정", None)));
    general.rows.push(row("사용량 표시", Some(expand.clone())));
    general
        .rows
        .push(row("노치", Some(Action::OpenSection(Section::Notch))));
    shell.apply(general.clone());
    let page = scroll.documentView().ok_or("Missing original page")?;
    let target = button(&page, &expand)?;
    target.scrollRectToVisible(target.bounds());
    let top = scroll.documentVisibleRect().origin.y;
    require(
        top > 0. && w.makeFirstResponder(Some(&target)),
        "Cannot focus lower General disclosure",
    )?;
    super::settings::find(shell)?;
    let editor = settings
        .search
        .currentEditor()
        .ok_or("No General field editor")?;
    let query = ns_string!("코덱스 사용량");
    editor.setString(query);
    settings.search.validateEditing();
    // SAFETY: The field is attached to the installed search target.
    unsafe {
        settings.search.sendAction_to(
            settings.search.action(),
            settings.search.target().as_deref(),
        );
    }
    require(
        actions.try_recv() == Ok(Action::Search(query.to_string())),
        "General search didn't commit exactly once",
    )?;
    let mut result = general.clone();
    result.search = query.to_string();
    result.rows = vec![row("Codex", Some(Action::OpenAccounts("codex".into())))];
    shell.apply(result.clone());
    require(
        scroll.documentVisibleRect().origin.y < 1.,
        "New search should begin at the first result",
    )?;
    result.status.push('.');
    shell.apply(result.clone());
    // SAFETY: The search field editor is active and handles Escape.
    unsafe {
        let _: () = msg_send![&*editor,doCommandBySelector:objc2::sel!(cancelOperation:)];
    }
    require(
        actions.try_recv() == Ok(Action::Search(String::new())) && actions.try_recv().is_err(),
        "Escape didn't clear a General query exactly once",
    )?;
    shell.apply(general.clone());
    let restored = scroll.documentVisibleRect().origin.y;
    if (top - restored).abs() >= 1. || !focused(shell, &expand) {
        return Err(format!(
            "General search lost its origin: {top} -> {restored}, focused={}, editor={}",
            focused(shell, &expand),
            settings.search.currentEditor().is_some()
        ));
    }
    let page = scroll.documentView().ok_or("Missing restored page")?;
    let restored_target = button(&page, &expand)?;
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::{NSPoint, NSString};
    let key = |code: u16, shift: bool, repeated: bool| {
        let characters = NSString::from_str(match code {
            48 => "\t",
            49 => " ",
            123 => "\u{f702}",
            124 => "\u{f703}",
            _ => "\r",
        });
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,NSPoint::ZERO,
            if shift {NSEventModifierFlags::Shift} else {NSEventModifierFlags::empty()},0.,w.windowNumber(),None,
            &characters,&characters,repeated,code).ok_or("Missing disclosure event")
    };
    restored_target.keyDown(&*key(123, false, false)?);
    restored_target.keyDown(&*key(124, false, true)?);
    require(
        actions.try_recv().is_err(),
        "A closed disclosure received a duplicate action",
    )?;
    restored_target.keyDown(&*key(124, false, false)?);
    require(
        actions.try_recv() == Ok(expand.clone()),
        "Right arrow did not expand settings",
    )?;
    let mut opened = general.clone();
    let close = command("collapse/display");
    opened.rows[12].action = Some(close.clone());
    shell.apply(opened);
    let next_page = scroll.documentView().ok_or("Missing expanded page")?;
    let disclosure = button(&next_page, &close)?;
    require(
        focused(shell, &close),
        "Keyboard expansion lost its disclosure",
    )?;
    disclosure.keyDown(&*key(124, false, false)?);
    disclosure.keyDown(&*key(49, false, true)?);
    require(
        actions.try_recv().is_err(),
        "A held key toggled settings twice",
    )?;
    disclosure.keyDown(&*key(49, false, false)?);
    require(
        actions.try_recv() == Ok(close),
        "Space did not close settings",
    )?;
    shell.apply(general.clone());
    let new_page = scroll.documentView().ok_or("Missing closed page")?;
    let item = button(&new_page, &expand)?;
    w.sendEvent(&*key(48, false, false)?);
    require(
        focused(shell, &Action::OpenSection(Section::Notch)),
        "Tab skipped the next settings button",
    )?;
    w.sendEvent(&*key(48, true, false)?);
    require(
        focused(shell, &expand) && actions.try_recv().is_err(),
        "Shift-Tab did not move back or activated a setting",
    )?;
    // Deleting the final character is a normal editing operation. It must
    // not return focus to the document as Escape does.
    require(
        w.makeFirstResponder(Some(&item)),
        "Cannot return to settings control",
    )?;
    super::settings::find(shell)?;
    let editor = settings
        .search
        .currentEditor()
        .ok_or("General field did not re-open")?;
    for value in ["캐시", ""] {
        editor.setString(&NSString::from_str(value));
        settings.search.validateEditing();
        // SAFETY: This is the synthetic window's active editor.
        unsafe {
            settings.search.sendAction_to(
                settings.search.action(),
                settings.search.target().as_deref(),
            );
        }
        require(
            actions.try_recv() == Ok(Action::Search(value.into())),
            "Search sent an unexpected value",
        )?;
        let mut page = general.clone();
        page.search = value.into();
        if !value.is_empty() {
            page.rows = vec![row("캐시 입력 표시", Some(command("cached")))];
        }
        shell.apply(page);
        require(
            settings.search.currentEditor().is_some(),
            "Normal typing lost focus to the original settings control",
        )?;
    }
    // Outrun a delayed desktop update. Tab must not land on an earlier
    // query's action, especially if that action changes a setting.
    editor.setString(query);
    settings.search.validateEditing();
    // SAFETY: the search field and delegate are attached to this window.
    unsafe {
        settings.search.sendAction_to(
            settings.search.action(),
            settings.search.target().as_deref(),
        );
    }
    require(
        actions.try_recv() == Ok(Action::Search(query.to_string())),
        "Missing fast query",
    )?;
    w.sendEvent(&*key(48, false, false)?);
    require(
        settings.search.currentEditor().is_some(),
        "Tab jumped into the previous result set",
    )?;
    let mut older = general.clone();
    older.search = "코덱스".into();
    older.rows = vec![row(
        "Codex 설정",
        Some(Action::SelectProvider("codex".into())),
    )];
    shell.apply(older);
    require(
        settings.search.currentEditor().is_some(),
        "An intermediate result took keyboard focus",
    )?;
    shell.apply(result);
    let expected = Action::OpenWidget(Route {
        provider: "codex".into(),
        page: Page::Overview,
    });
    require(
        focused(shell, &expected) && actions.try_recv().is_err(),
        "Tab must focus View usage exactly once and never activate it",
    )?;
    println!("PASS fast Korean search, stale results and deferred Tab focus");
    Ok(())
}

/// Send genuine AppKit target/actions through the isolated desktop worker.
/// This catches mistakes that static layouts and engine tests cannot see.
pub(super) fn first_launch(
    shell: &Shell,
    actions: &Receiver<Action>,
    initial: DesktopState,
    mut update: impl FnMut(Action) -> Result<DesktopState, String>,
) -> Result<(), String> {
    let s = &shell.settings;
    let doc = || {
        s.scroll
            .documentView()
            .ok_or("Missing local settings document")
    };
    shell.apply(initial);
    let mut count = 0;
    let mut advance = |expected: Action| -> Result<(), String> {
        count += 1;
        require(
            actions.try_recv() == Ok(expected.clone()) && actions.try_recv().is_err(),
            &format!("Local settings action {count} dispatched the wrong action"),
        )?;
        let next = update(expected)?;
        require(
            next.request.is_none(),
            "Unexpected effect during local setup",
        )?;
        shell.apply(next);
        Ok(())
    };
    let setup = Action::SelectProvider("claude".into());
    require(
        button(&*doc()?, &setup)?.accessibilityPerformPress(),
        "First launch did not offer Claude Code setup",
    )?;
    advance(setup)?;
    for before in [1, 0] {
        let page = doc()?;
        let toggle = page
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<objc2_app_kit::NSSwitch>().ok())
            .find(|v| {
                v.accessibilityLabel()
                    .is_some_and(|l| l.to_string() == "이 Mac에서 자동 감지")
            })
            .ok_or("Missing automatic detection switch")?;
        require(
            toggle.isEnabled() && toggle.state() == before,
            "Wrong detection switch state",
        )?;
        toggle.setState(1 - before);
        // SAFETY: the current settings document owns the switch and its target.
        require(
            unsafe { toggle.sendAction_to(toggle.action(), toggle.target().as_deref()) },
            "Detection switch did not activate",
        )?;
        advance(command("auto-detect/claude"))?;
    }
    toolbar_back(shell)?;
    advance(Action::OpenSection(Section::General))?;
    let detect = command("detect-local");
    let check = button(&*doc()?, &detect)?;
    require(check.accessibilityPerformPress(), "Cannot recheck this Mac")?;
    advance(detect)?;
    require(
        !check.accessibilityPerformPress() && actions.try_recv().is_err(),
        "Replaced empty-state action still accepted a click",
    )?;
    // Open the non-default source first. A hard-coded route or stale account
    // choice must not accidentally pass by selecting the default provider.
    for id in ["claude", "codex"] {
        let manage = Action::OpenAccounts(id.into());
        let control = button(&*doc()?, &manage)?;
        require(
            control.accessibilityPerformPress(),
            "Cannot open local accounts",
        )?;
        advance(manage.clone())?;
        let window = &shell.account_window.window;
        require(
            window.isVisible()
                && shell
                    .model
                    .borrow()
                    .accounts
                    .as_ref()
                    .is_some_and(|view| view.provider == id),
            "Wrong local account window",
        )?;
        let close = command("account-close");
        let view = window.contentView().ok_or("Missing account root")?;
        require(
            button(&view, &close)?.accessibilityPerformPress(),
            "Cannot close accounts",
        )?;
        advance(close)?;
        require(
            !window.isVisible() && focused(shell, &manage),
            "Lost originating account shortcut",
        )?;
        let usage = Action::OpenWidget(Route {
            provider: id.into(),
            page: Page::Overview,
        });
        require(
            button(&*doc()?, &usage)?.accessibilityPerformPress(),
            "Local usage shortcut is missing",
        )?;
        advance(usage)?;
        let matches = shell.model.borrow().usage.as_ref().is_some_and(|page| {
            page.providers
                .iter()
                .filter(|item| item.selected)
                .map(|item| &item.action)
                .eq([&command(&format!("source/{id}"))])
                && !page.busy
                && !page.sections.is_empty()
        });
        require(
            matches,
            "Local usage shortcut selected wrong provider or empty page",
        )?;
        let general = Action::OpenSection(Section::General);
        require(
            button(&s.sidebar, &general)?.accessibilityPerformPress(),
            "Cannot return to General",
        )?;
        advance(general)?;
    }
    let diagnostics = Action::OpenSection(Section::Diagnostics);
    require(
        button(&s.sidebar, &diagnostics)?.accessibilityPerformPress(),
        "Cannot open Diagnostics",
    )?;
    advance(diagnostics)?;
    let retry = command("retry-exports");
    let save = button(&*doc()?, &retry)?;
    require(save.accessibilityPerformPress(), "Cannot retry export")?;
    advance(retry.clone())?;
    require(
        button(&*doc()?, &retry).is_err()
            && !save.accessibilityPerformPress()
            && actions.try_recv().is_err(),
        "Recovered export left an active retry control",
    )?;
    let clear = command("clear/codex");
    for key in ["records-expand/codex", "records-collapse/codex"] {
        let visible = key.starts_with("records-collapse");
        let action = command(key);
        let toggle = button(&*doc()?, &action)?;
        require(
            button(&*doc()?, &clear).is_ok() == visible
                && button(&*doc()?, &command("clear/claude")).is_err()
                && toggle.accessibilityPerformPress(),
            "Wrong disclosure or record actions",
        )?;
        advance(action)?;
        require(
            !toggle.accessibilityPerformPress() && actions.try_recv().is_err(),
            "Retired diagnostic control accepted another press",
        )?;
    }
    require(
        button(&*doc()?, &clear).is_err(),
        "Collapsed history kept a destructive control",
    )?;
    let general = Action::OpenSection(Section::General);
    require(
        button(&s.sidebar, &general)?.accessibilityPerformPress(),
        "Cannot leave Diagnostics",
    )?;
    advance(general)?;
    println!(
        "PASS {count} live AppKit local setup, detection, accounts, focus return, Usage and save recovery actions"
    );
    Ok(())
}
