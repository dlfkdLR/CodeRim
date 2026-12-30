use std::fs;
use std::io::Write;
use std::sync::mpsc;

use coderim_presentation::{
    Bar, Chart, DesktopAction, DesktopState, Effect, Reply, Request, RingStyle, Row, Section, Size,
};
use objc2::Message;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua,
    NSAppearanceNameDarkAqua, NSApplicationDelegate, NSBitmapImageFileType, NSEvent,
    NSEventModifierFlags, NSEventType, NSScreen, NSTextField, NSView, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSPoint, NSSize, NSURL, ns_string,
};

use super::{Shell, services};

mod matrix;
mod notch;
mod placement;
pub use matrix::verify_layout;
mod restoration;
mod settings;
mod settings_paths;
mod usage;

fn require(value: bool, message: &str) -> Result<(), String> {
    value.then_some(()).ok_or_else(|| message.into())
}

fn front() -> Option<objc2::rc::Retained<objc2_app_kit::NSRunningApplication>> {
    NSWorkspace::sharedWorkspace().frontmostApplication()
}

fn capture(view: &NSView, name: &str) -> Result<(), String> {
    let Some(folder) = std::env::var_os("CODERIM_MACOS_TEST_CAPTURE_DIR") else {
        return Ok(());
    };
    let root = std::path::PathBuf::from(folder);
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let bounds = view.bounds();
    let bitmap = view
        .bitmapImageRepForCachingDisplayInRect(bounds)
        .ok_or_else(|| "Cannot allocate a capture bitmap".to_owned())?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
    // SAFETY: An empty properties dictionary is valid for PNG representation.
    let data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or_else(|| "Cannot encode a capture bitmap".to_owned())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join(name))
        .map_err(|e| e.to_string())?;
    file.write_all(&data.to_vec()).map_err(|e| e.to_string())
}

fn exercise(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("Main thread required")?;
    if services::bundled() {
        require(
            services::invoke(mtm, services::Service::Probe) == Reply::Success,
            "Bundled service ABI",
        )?;
    }
    if services::bundled() || cfg!(debug_assertions) {
        for provider in coderim_contracts::catalog() {
            require(
                super::brand::logo(mtm, &provider.id, 20).is_some(),
                &format!("Cannot decode provider logo for {}", provider.id),
            )?;
        }
        println!(
            "PASS {} {} provider logos",
            coderim_contracts::catalog().len(),
            if services::bundled() {
                "bundled"
            } else {
                "debug"
            }
        );
    }
    require(
        super::notifications::verify(),
        "Notification routes or sound resources",
    )?;
    let before = front();
    shell.start();
    settings::navigation_menus(shell, false)?;
    require(
        shell.settings.get().is_none(),
        "Startup or menu validation eagerly created the settings window",
    )?;
    let panel = &shell.notch.panel;
    require(
        panel
            .styleMask()
            .contains(NSWindowStyleMask::NonactivatingPanel),
        "Notch activation mask",
    )?;
    require(
        panel.isFloatingPanel() && !panel.isReleasedWhenClosed(),
        "Panel ownership",
    )?;
    let mut state = DesktopState::sample();
    let screens = NSScreen::screens(mtm);
    state.reduce_motion = true;
    autoreleasepool(|_| notch::geometry(shell, &state))?;
    // Placement inspects the reset button without taking focus. Construct
    // the document only after the background-only startup checks above.
    shell.settings.render(&shell.model.borrow(), true);
    autoreleasepool(|_| placement::exercise(shell, actions))?;
    require(before == front(), "Notch changed frontmost application")?;
    // Explicit settings and provider presses may activate a window.
    autoreleasepool(|_| notch::actions(shell, actions, &state))?;
    autoreleasepool(|_| notch::sessions(shell, actions))?;
    autoreleasepool(|_| usage::tracking(shell, actions))?;
    shell.apply(state.clone());
    let menu = shell
        .menu
        .item
        .menu(mtm)
        .ok_or("Missing status item menu")?;
    let detail = DesktopState {
        section: Section::Providers,
        rows: vec![Row {
            title: "Synthetic Claude detail".into(),
            detail: "Already selected".into(),
            action: Some(DesktopAction::Connect("claude".into())),
        }],
        ..state.clone()
    };
    shell.apply(detail.clone());
    shell.settings.window.close();
    require(
        !shell.settings.window.isVisible() && !shell.can_find(),
        "Closed settings retained an active search target",
    )?;
    let reopen = menu.indexOfItemWithTag(super::menu::SETTINGS);
    require(reopen >= 0, "Missing settings item")?;
    menu.performActionForItemAtIndex(reopen);
    require(
        shell.settings.window.isVisible()
            && actions.try_recv().is_err()
            && *shell.model.borrow() == detail,
        "Settings menu changed the last selected detail",
    )?;
    let results = DesktopState {
        search: "Claude".into(),
        ..detail
    };
    let search = &shell.settings.search;
    search.setStringValue(ns_string!("Claude"));
    // SAFETY: Settings installs codeRimSearch: and its own live Delegate
    // as this NSSearchField's action and target at construction.
    let sent = unsafe { search.sendAction_to(search.action(), search.target().as_deref()) };
    require(
        sent && actions.try_recv() == Ok(DesktopAction::Search("Claude".into())),
        "Provider query action did not match the field",
    )?;
    shell.apply(results.clone());
    shell.settings.window.close();
    require(
        shell
            .delegate
            .applicationShouldHandleReopen_hasVisibleWindows(&shell.app, false)
            && shell.settings.window.isVisible(),
        "Application did not reopen settings",
    )?;
    require(
        actions.try_recv() == Ok(DesktopAction::OpenSection(Section::Usage))
            && *shell.model.borrow() == results,
        "Application reopen must navigate to Usage exactly once",
    )?;
    require(
        shell.settings.search.stringValue().to_string() == "Claude",
        "Application reopen cleared the query before the engine responded",
    )?;
    shell.apply(state.clone());
    let usage = menu.itemWithTag(1).ok_or("Missing Usage menu item")?;
    require(
        usage.keyEquivalent().to_string() == "u",
        "Usage keyboard command",
    )?;
    let index = menu.indexOfItemWithTag(1);
    require(index >= 0, "Usage menu index")?;
    menu.performActionForItemAtIndex(index);
    require(
        actions.try_recv() == Ok(DesktopAction::OpenSection(Section::Usage)),
        "Usage did not dispatch",
    )?;
    let key = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::Command, 0., 0, None,
        ns_string!("u"), ns_string!("u"), false, 32,
    ).ok_or("Cannot create shortcut event")?;
    require(
        menu.performKeyEquivalent(&key)
            && actions.try_recv() == Ok(DesktopAction::OpenSection(Section::Usage)),
        "Usage shortcut did not dispatch",
    )?;
    for (route, accepted) in [
        (ns_string!("coderim-preview://usage?command=quit"), false),
        (
            ns_string!("coderim-preview://usage/limits/codex?command=quit"),
            false,
        ),
        (
            ns_string!("coderim-preview://usage/history/nonexistent"),
            false,
        ),
        (
            ns_string!("coderim-preview://usage/disconnect/claude"),
            false,
        ),
        (ns_string!("coderim-preview://usage/limits/%63odex"), false),
        (
            ns_string!("coderim-preview://usage/limits/codex/other"),
            false,
        ),
        (ns_string!("coderim://usage"), false),
        (ns_string!("coderim-preview://usage"), true),
    ] {
        let url = NSURL::URLWithString(route).ok_or("Invalid test URL")?;
        shell
            .delegate
            .application_openURLs(&shell.app, &NSArray::from_retained_slice(&[url]));
        let action = actions.try_recv().ok();
        require(
            action == accepted.then_some(DesktopAction::OpenSection(Section::Usage)),
            "Widget deep link dispatch",
        )?;
    }
    use coderim_presentation::widget::{Page, Route};
    for (url, page, id) in [
        (
            ns_string!("coderim-preview://usage/limits/claude"),
            Page::Limits,
            "claude",
        ),
        (
            ns_string!("coderim-preview://usage/history/codex"),
            Page::History,
            "codex",
        ),
        (
            ns_string!("coderim-preview://usage/overview/gemini-cli"),
            Page::Overview,
            "gemini-cli",
        ),
    ] {
        let url = NSURL::URLWithString(url).ok_or("Invalid widget URL")?;
        shell.delegate.application_openURLs(
            &shell.app,
            &NSArray::from_retained_slice(&[url.clone(), url]),
        );
        let route = Route {
            page,
            provider: id.into(),
        };
        require(
            actions.try_recv() == Ok(DesktopAction::OpenWidget(route))
                && actions.try_recv().is_err(),
            "Widget route did not dispatch exactly once",
        )?;
    }

    let checks = super::menu::AUTOMATIC_CHECKS;
    let install = super::menu::AUTOMATIC_INSTALL;
    require(
        menu.itemWithTag(checks).is_none() && menu.itemWithTag(install).is_none(),
        "Unexpected automatic feed",
    )?;
    use coderim_presentation::focus::UpdateMode::{Install, Manual, Notify};
    shell.update_checks(Some(Manual));
    let update_title = || {
        shell
            .menu
            .item
            .menu(mtm)
            .and_then(|m| m.itemWithTag(5))
            .map(|i| i.title().to_string())
    };
    let initial = update_title().ok_or("Missing update menu item")?;
    // SAFETY: Exercise the same registered void selector and NSObject sender
    // as the Sparkle main-thread callback, with a live application delegate.
    let _: () =
        unsafe { objc2::msg_send![&*shell.delegate, codeRimUpdateAvailable: &*shell.delegate] };
    let available = update_title().ok_or("Missing update reminder")?;
    require(available != initial, "Update reminder not shown")?;
    // SAFETY: Exercise the same registered void selector and NSObject sender
    // as the Sparkle main-thread callback, with a live application delegate.
    let _: () =
        unsafe { objc2::msg_send![&*shell.delegate, codeRimUpdateAvailable: &*shell.delegate] };
    require(
        update_title().as_ref() == Some(&available),
        "Repeated reminder",
    )?;
    // SAFETY: Matching void selector, same live sender as above.
    let _: () =
        unsafe { objc2::msg_send![&*shell.delegate, codeRimUpdateDismissed: &*shell.delegate] };
    require(
        update_title().as_ref() == Some(&initial),
        "Update reminder not dismissed",
    )?;
    for (current, button, next) in [
        (Manual, checks, Notify),
        (Notify, install, Install),
        (Install, checks, Manual),
        (Manual, install, Install),
        (Install, install, Notify),
        (Notify, checks, Manual),
    ] {
        let status = shell.menu.item.menu(mtm).ok_or("Missing update menu")?;
        for (tag, value) in [(checks, current.checks()), (install, current.installs())] {
            let item = status.itemWithTag(tag).ok_or("Missing update setting")?;
            require(item.state() == isize::from(value), "Automatic update state")?;
        }
        status.performActionForItemAtIndex(status.indexOfItemWithTag(button));
        require(
            shell.menu.automatic.get() == Some(next),
            "Automatic update action",
        )?;
    }
    settings_paths::update_choices(shell)?;
    shell.apply(state.clone());
    shell.update_checks(None);
    let updates = menu.indexOfItemWithTag(5);
    require(updates >= 0, "Missing manual update menu")?;
    menu.performActionForItemAtIndex(updates);
    require(
        actions.try_recv() == Ok(DesktopAction::CheckUpdates),
        "Manual update action",
    )?;
    state.visible = false;
    shell.apply(state.clone());
    require(
        !panel.isVisible() && shell.notch.surface.subviews().count() == 0,
        "Hidden panel retained controls",
    )?;
    state.visible = true;
    state.size = Size::Small;
    state.hover = false;
    state.remaining = true;
    state.rows.push(Row {
        title: "gpt-6-astra".into(),
        detail: "110,000".into(),
        action: None,
    });
    state.rows.push(Row {
        title: "Claude Code".into(),
        detail: "Test".into(),
        action: Some(DesktopAction::Disconnect("claude".into())),
    });
    shell.apply(state.clone());
    require(
        panel.isVisible() && !panel.isKeyWindow(),
        "Panel did not restore",
    )?;
    let label = shell
        .notch
        .surface
        .subviews()
        .objectAtIndex(0)
        .accessibilityLabel()
        .ok_or("Missing label")?;
    require(
        label.to_string().contains("40% remaining"),
        "Remaining percentage",
    )?;

    for (width, ko, dark) in [(464., false, false), (884., true, true)] {
        settings::localize(&mut state, ko);
        state.chart = Some(Chart {
            title: super::localized(ko, "일별 토큰", "Daily tokens").into(),
            bars: (0..30)
                .map(|i| Bar {
                    label: format!("01/{:02}", i + 1),
                    value: (i * 7919 + 4000) % 36000,
                    detail: "Codex".into(),
                    action: Some(format!("day:{i}")),
                })
                .collect(),
        });
        // SAFETY: These are immutable AppKit appearance names.
        let style = unsafe {
            if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        shell
            .settings
            .window
            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
        shell
            .settings
            .window
            .setContentSize(NSSize::new(width, 576.));
        for section in Section::ALL {
            state.section = section;
            shell.apply(state.clone());
            let document = shell.settings.scroll.documentView().ok_or("Missing page")?;
            require(
                shell.settings.sidebar.subviews().count() >= 6,
                "Settings navigation",
            )?;
            let labels = document.subviews();
            let mut verified = false;
            for child in labels.iter() {
                if let Ok(button) = child.retain().downcast::<super::button::Button>()
                    && button.sends(&DesktopAction::Disconnect("claude".into()))
                {
                    require(
                        button.title().to_string()
                            == super::localized(ko, "연결 해제", "Disconnect")
                            && button.frame().size.width
                                >= button.sizeThatFits(NSSize::new(4096., 100.)).width,
                        "Localized action button clipped or mislabeled",
                    )?;
                }
                if let Ok(label) = child.downcast::<NSTextField>()
                    && label.stringValue().to_string() == "110,000"
                {
                    require(
                        label.frame().size.width
                            >= label.sizeThatFits(NSSize::new(4096., 100.)).width,
                        "Model metric clipped",
                    )?;
                    verified = true;
                }
            }
            require(
                verified,
                "Model token total did not survive settings navigation",
            )?;
            if section == Section::Usage {
                let plot = labels
                    .iter()
                    .find_map(|child| child.downcast::<super::chart::Plot>().ok())
                    .ok_or("Missing native chart")?;
                let marks = plot.subviews();
                require(marks.count() == 30, "Incorrect chart length")?;
                let mark = marks
                    .objectAtIndex(0)
                    .downcast::<super::button::Button>()
                    .map_err(|_| "Chart action is not a button")?;
                require(
                    mark.accessibilityLabel()
                        .is_some_and(|s| s.to_string().contains("4,000")),
                    "Missing chart value label",
                )?;
                // SAFETY: This is our own NSControl bound to codeRimPress:.
                unsafe {
                    mark.performClick(None);
                }
                require(
                    actions.try_recv() == Ok(DesktopAction::Command("day:0".into())),
                    "Chart click",
                )?;
            }
            if matches!(section, Section::Notch | Section::Usage) {
                let content = shell
                    .settings
                    .window
                    .contentView()
                    .ok_or("Missing settings root")?;
                content.layoutSubtreeIfNeeded();
                capture(&content, &format!("settings-{section:?}-{width}.png"))?;
            }
        }
    }
    autoreleasepool(|_| settings::exercise(shell, &state, actions))?;
    autoreleasepool(|_| restoration::exercise(shell, actions))?;
    autoreleasepool(|_| settings_paths::exercise(shell, actions))?;
    // Inspect the native palette view before connecting any real provider.
    // The static samples must be labelled and show all three usage bands.
    let mut preview = DesktopState {
        section: Section::Notch,
        ..Default::default()
    };
    for index in 0..6 {
        preview.ring_style = match index {
            0 => RingStyle::Usage,
            1 => RingStyle::Fixed,
            _ => RingStyle::Gradient,
        };
        preview.ko = index % 2 == 0;
        let use_gradient = preview.ring_style == RingStyle::Gradient;
        preview.accent = coderim_presentation::RingAccent::Purple;
        preview.rows = vec![Row {
            title: "Palette".into(),
            detail: if use_gradient {
                preview.gradient.title(preview.ko)
            } else {
                preview.accent.title(preview.ko)
            }
            .into(),
            action: Some(DesktopAction::Command(
                if use_gradient { "palette" } else { "accent" }.into(),
            )),
        }];
        shell.apply(preview.clone());
        let page = shell
            .settings
            .scroll
            .documentView()
            .ok_or("Missing preview page")?;
        let panel = page
            .subviews()
            .iter()
            .find_map(|v| v.retain().downcast::<super::notch::Preview>().ok())
            .ok_or("Missing ring preview")?;
        require(
            panel
                .accessibilityLabel()
                .is_some_and(|label| label.to_string().contains("25%, 60%, 90%")),
            "Ring preview accessibility",
        )?;
        panel.scrollRectToVisible(panel.bounds());
        capture(&panel, &format!("ring-preview-{index}.png"))?;
        if use_gradient {
            preview.gradient = preview.gradient.next();
        }
    }
    println!("PASS six ring previews with accessible usage bands");
    settings::localize(&mut state, false);
    state.request = Some(Request {
        serial: 1,
        effect: Effect::Input {
            title: "Preview".into(),
            detail: "Test field".into(),
            secret: true,
        },
    });
    shell.apply(state.clone());
    settings::navigation_menus(shell, true)?;
    notch::blocked_sheet(shell, actions)?;
    require(
        shell.test_input("fixture-value", true),
        "Missing secure input",
    )?;
    require(
        actions.try_recv() == Ok(DesktopAction::Reply(1, Reply::Text("fixture-value".into()))),
        "Input reply",
    )?;
    shell.apply(state.clone());
    require(
        shell.sheet.borrow().is_none() && actions.try_recv().is_err(),
        "Duplicate request",
    )?;
    settings::localize(&mut state, true);
    state.request = Some(Request {
        serial: 2,
        effect: Effect::ShowQr {
            title: "Preview".into(),
            payload: "coderim-preview-test-pairing".into(),
        },
    });
    state.search = "synthetic-search".into();
    state.section = Section::Usage;
    shell.apply(state.clone());
    require(shell.sheet.borrow().is_some(), "QR creation")?;
    settings::navigation_menus(shell, true)?;
    notch::blocked_sheet(shell, actions)?;
    require(
        shell.settings.search.stringValue().length() > 0,
        "Missing search text",
    )?;
    shell.cancel_sheet();
    require(
        actions.try_recv() == Ok(DesktopAction::Reply(2, Reply::Cancel))
            && shell.settings.search.stringValue().length() > 0,
        "Closing QR cleared the active search",
    )?;
    shell.apply(DesktopState::default());
    shell.request(
        Request {
            serial: 3,
            effect: Effect::CheckUpdates,
        },
        false,
    );
    require(
        shell.sheet.borrow().is_some() && actions.try_recv().is_err(),
        "Local builds should explain a missing feed before opening any URL",
    )?;
    shell.finish_sheet(3, objc2_app_kit::NSAlertFirstButtonReturn);
    require(
        actions.try_recv() == Ok(DesktopAction::Reply(3, Reply::Cancel))
            && actions.try_recv() == Ok(DesktopAction::Command("releases".into())),
        "Local build release link requires an explicit choice",
    )?;
    shell.request(
        Request {
            serial: 4,
            effect: Effect::FocusOwner(coderim_presentation::focus::SessionOwner {
                pid: std::process::id(),
                parent: 1,
                started: 0,
            }),
        },
        false,
    );
    require(
        actions.try_recv() == Ok(DesktopAction::Reply(4, Reply::Failed)),
        "Synthetic session must fall back without activating another app",
    )?;
    shell.verify_transient_panels(actions)?;
    println!(
        "PASS Settings menu keeps detail and query, application reopen requests Usage. Invalid session focus falls back."
    );
    println!(
        "PASS AppKit menu, update actions, Cmd+U, Cmd+F, Korean search and caret, keyboard focus after redraw, widget URL, 4 edges, hover, focus, visibility, AX labels and press, Reduce Motion, sound resources, notification routes, secure input, QR, chart, session paging, 6 sections at 5 sizes with 100–150% type; {} display(s), scales {:?}",
        screens.count(),
        screens
            .iter()
            .map(|screen| screen.backingScaleFactor())
            .collect::<Vec<_>>()
    );
    Ok(())
}

/// Exercise the actual AppKit objects with synthetic values and no service,
/// login, OS notification permission or settings writes.
pub fn self_test() -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("The macOS UI must run on the main thread")?;
    autoreleasepool(|_| {
        let (sender, receiver) = mpsc::channel();
        let shell = Shell::install(mtm, DesktopState::sample(), sender, true)?;
        shell.app.finishLaunching();
        let result = exercise(&shell, &receiver);
        shell.shutdown();
        result?;
        require(
            receiver.try_recv() == Ok(DesktopAction::Quit),
            "Quit was not delivered",
        )?;
        require(
            !shell.notch.panel.isVisible(),
            "Panel still visible after shutdown",
        )?;
        Ok(())
    })
}

fn toolbar_back(shell: &Shell) -> Result<(), String> {
    let bar = shell
        .settings
        .window
        .toolbar()
        .ok_or("No toolbar for Back")?;
    let back = bar
        .items()
        .iter()
        .find(|item| item.itemIdentifier().to_string() == "CodeRim.Preview.Back")
        .ok_or("Missing toolbar Back action")?;
    require(
        !back.isHidden() && back.isEnabled() && back.label().length() > 0,
        "Inactive toolbar Back action",
    )?;
    let selector = back.action().ok_or("Missing toolbar Back selector")?;
    require(
        selector == objc2::sel!(codeRimBack:),
        "Toolbar Back selector changed",
    )?;
    let target = back.target().ok_or("Missing toolbar Back target")?;
    // SAFETY: This is the delegate and action installed on the retained toolbar item.
    let sent = unsafe {
        shell
            .app
            .sendAction_to_from(selector, Some(&target), Some(&back))
    };
    require(sent, "Could not activate toolbar Back")
}

/// Replay an isolated engine scenario through native buttons. No screen
/// coordinates or global events are injected. Every step must be reachable in
/// the current settings tree and produce exactly the requested action.
pub fn verify_flow(
    initial: DesktopState,
    steps: &[DesktopAction],
    mut update: impl FnMut(DesktopAction) -> Result<DesktopState, String>,
) -> Result<(), String> {
    require(
        initial.section == Section::Providers && initial.request.is_none(),
        "Flow must start in Providers without a sheet",
    )?;
    let mtm = MainThreadMarker::new().ok_or("The macOS UI must run on the main thread")?;
    autoreleasepool(|_| {
        let (events, actions) = mpsc::channel();
        let shell = Shell::install(mtm, initial, events, true)?;
        shell.app.finishLaunching();
        shell.start();
        shell.show_settings();
        let result = (|| {
            let content = shell
                .settings
                .window
                .contentView()
                .ok_or("Missing settings content")?;
            if steps
                .iter()
                .any(|a| matches!(a, DesktopAction::Disconnect(_)))
            {
                // Exercise the catalog at the narrow settings width, with
                // enough room for only a wrapped balance and reset caption.
                shell
                    .settings
                    .window
                    .setContentSize(NSSize::new(464., 576.));
                shell.settings.render(&shell.model.borrow(), true);
            }
            let document = || {
                shell
                    .settings
                    .scroll
                    .documentView()
                    .ok_or("Missing settings document")
            };
            let mut step = |i: usize, expected: &DesktopAction| -> Result<(), String> {
                content.layoutSubtreeIfNeeded();
                let page = document()?;
                if let DesktopAction::Disconnect(id) = expected {
                    let model = shell.model.borrow();
                    let labels = page.subviews();
                    let mut fields = labels
                        .iter()
                        .filter_map(|item| item.downcast::<NSTextField>().ok());
                    for (index, row) in model.rows.iter().enumerate() {
                        if index == 0 && matches!(row.action, Some(DesktopAction::OpenSection(_))) {
                            // Provider navigation lives in the toolbar, including
                            // the catalog count, even when the detail is scrolled.
                            let bar = shell
                                .settings
                                .window
                                .toolbar()
                                .ok_or("Missing settings toolbar")?;
                            let back = bar
                                .items()
                                .iter()
                                .find(|item| {
                                    item.itemIdentifier().to_string() == "CodeRim.Preview.Back"
                                })
                                .ok_or("Missing provider Back button")?;
                            require(
                                !back.isHidden()
                                    && back.isEnabled()
                                    && model.settings_back() == row.action
                                    && back
                                        .toolTip()
                                        .is_some_and(|v| v.to_string().contains(&row.detail)),
                                "Missing provider navigation context",
                            )?;
                            continue;
                        }
                        if let Some(on) = model.form.switches.get(&index) {
                            let found = page
                                .subviews()
                                .iter()
                                .filter_map(|v| v.downcast::<objc2_app_kit::NSSwitch>().ok())
                                .any(|v| {
                                    v.accessibilityLabel()
                                        .is_some_and(|s| s.to_string() == row.title)
                                        && v.state() == isize::from(*on)
                                });
                            require(found, "Missing native provider switch")?;
                            continue;
                        }
                        if row.detail.is_empty() {
                            continue;
                        }
                        let field = fields
                            .find(|field| field.stringValue().to_string() == row.detail)
                            .ok_or_else(|| format!("Missing native {id} detail"))?;
                        let frame = field.frame();
                        require(
                            !field.isHiddenOrHasHiddenAncestor()
                                && frame.origin.x >= 0.
                                && frame.origin.x + frame.size.width
                                    <= shell.settings.scroll.contentSize().width + 1.
                                && field
                                    .sizeThatFits(NSSize::new(frame.size.width, 10000.))
                                    .height
                                    <= frame.size.height + 1.,
                            "Clipped provider detail at compact width",
                        )?;
                    }
                }
                if shell.model.borrow().settings_back().as_ref() == Some(expected) {
                    capture(&content, &format!("flow-{:02}.png", i + 1))?;
                    toolbar_back(&shell)?;
                    require(
                        actions.try_recv().as_ref() == Ok(expected) && actions.try_recv().is_err(),
                        "Unexpected toolbar Back action",
                    )?;
                    let next = update(expected.clone())?;
                    require(next.request.is_none(), "Unexpected sheet after Back")?;
                    shell.apply(next);
                    usage::verify(&shell, expected)?;
                    return Ok(());
                }
                let mut target = None;
                for parent in [&*shell.settings.sidebar, &*page] {
                    target = parent
                        .subviews()
                        .iter()
                        .filter_map(|item| item.downcast::<super::button::Button>().ok())
                        .find(|button| button.sends(expected));
                    if target.is_some() {
                        break;
                    }
                }
                if target.is_none() && matches!(expected, DesktopAction::SelectProvider(_)) {
                    let add =
                        settings::button(&page, &DesktopAction::Command("provider-picker".into()))?;
                    require(
                        add.isEnabled() && !add.isHiddenOrHasHiddenAncestor(),
                        "Add provider not available",
                    )?;
                    // SAFETY: Retained native button, targeting its own action.
                    unsafe {
                        add.performClick(None);
                    }
                    settings::navigation_menus(&shell, true)?;
                    require(
                        actions.try_recv().is_err(),
                        "Menu dismissed the provider picker",
                    )?;
                    let picker = shell.picker.borrow();
                    let picker = picker.as_ref().ok_or("Provider sheet did not appear")?;
                    let cards = picker
                        .scroll
                        .documentView()
                        .ok_or("Missing provider cards")?;
                    let button = settings::button(&cards, expected)?;
                    button.scrollRectToVisible(button.bounds());
                    if i == 0 {
                        capture(
                            &*picker.panel.contentView().ok_or("Missing picker root")?,
                            "flow-provider-picker.png",
                        )?;
                    }
                    target = Some(button);
                }
                if target.is_none() {
                    target = page
                        .subviews()
                        .iter()
                        .filter_map(|v| v.downcast::<super::chart::Plot>().ok())
                        .find_map(|plot| {
                            plot.subviews()
                                .iter()
                                .filter_map(|v| v.downcast::<super::button::Button>().ok())
                                .find(|button| button.sends(expected))
                        });
                }
                let target = target
                    .map(|button| button.into_super().into_super())
                    .or_else(|| shell.settings.usage_choice(expected, false))
                    .ok_or_else(|| {
                        format!(
                            "Missing AppKit control at step {} in {:?}",
                            i + 1,
                            shell.model.borrow().section
                        )
                    })?;
                let bounds = target.bounds();
                require(
                    target.isEnabled()
                        && !target.isHiddenOrHasHiddenAncestor()
                        && bounds.size.width > 0.
                        && bounds.size.height > 0.,
                    "Inactive native control",
                )?;
                require(
                    target.accessibilityLabel().is_some_and(|s| s.length() > 0),
                    "Missing VoiceOver label",
                )?;
                target.scrollRectToVisible(bounds);
                capture(&content, &format!("flow-{:02}.png", i + 1))?;
                // SAFETY: Native button and picker targets belong to the
                // current document. Target/action receives the real editor.
                unsafe {
                    if let Some(button) = target.downcast_ref::<super::button::Button>() {
                        button.performClick(None);
                    } else {
                        require(
                            shell.settings.usage_choice(expected, true).is_some(),
                            "Missing picker item",
                        )?;
                        require(
                            target.sendAction_to(target.action(), target.target().as_deref()),
                            "Could not activate picker",
                        )?;
                    }
                }
                let action = actions
                    .try_recv()
                    .map_err(|_| format!("AppKit step {} did not dispatch", i + 1))?;
                require(
                    &action == expected && actions.try_recv().is_err(),
                    "Unexpected native action",
                )?;
                let next = update(action)?;
                require(
                    next.request.is_none(),
                    "Flow encountered an unexpected sheet",
                )?;
                shell.apply(next);
                usage::verify(&shell, expected)?;
                if matches!(expected, DesktopAction::SelectProvider(_)) {
                    settings::navigation_menus(&shell, false)?;
                    require(
                        shell.picker.borrow().is_none()
                            && shell.settings.scroll.documentVisibleRect().origin.y.abs() < 0.01,
                        "Provider detail did not open at the top",
                    )?;
                }
                if matches!(expected, DesktopAction::Command(id) if id.starts_with("conversation/"))
                {
                    let plot = document()?
                        .subviews()
                        .iter()
                        .find_map(|item| item.downcast::<super::chart::Plot>().ok())
                        .ok_or("Missing conversation chart")?;
                    require(
                        plot.visibleRect().size.height + 1. >= plot.bounds().size.height,
                        "Selected activity chart is outside the viewport",
                    )?;
                }
                Ok(())
            };
            // Simulate AppKit draining temporary controls after each event.
            // The catalog exercises hundreds of pages in a single run loop.
            for (i, expected) in steps.iter().enumerate() {
                autoreleasepool(|_| step(i, expected))?;
            }
            let model = shell.model.borrow();
            require(
                model.section == Section::Usage && model.rings.len() == 2,
                "Expected Usage with two enabled providers",
            )?;
            let chart = model
                .chart
                .as_ref()
                .filter(|c| !c.bars.is_empty())
                .ok_or("Expected nonempty chart")?;
            let page = document()?;
            let plot = page
                .subviews()
                .iter()
                .find_map(|child| child.downcast::<super::chart::Plot>().ok())
                .ok_or("Missing AppKit chart")?;
            require(
                plot.subviews().count() == chart.bars.len(),
                "AppKit chart length did not match the engine",
            )?;
            let numbers = page
                .subviews()
                .iter()
                .filter_map(|child| child.downcast::<NSTextField>().ok())
                .map(|label| label.stringValue().to_string())
                .filter(|text| {
                    text.chars().any(|c| c.is_ascii_digit())
                        && model.rows.iter().any(|row| &row.detail == text)
                })
                .count();
            require(numbers > 0, "Usage has no numeric detail rows")?;
            capture(&content, "flow-usage.png")?;
            println!(
                "PASS AppKit flow with {} real button actions, {} chart bars and {numbers} numeric rows",
                steps.len(),
                chart.bars.len()
            );
            Ok::<(), String>(())
        })();
        shell.shutdown();
        result?;
        require(
            actions.try_recv() == Ok(DesktopAction::Quit) && actions.try_recv().is_err(),
            "Expected a single native Quit",
        )
    })
}
