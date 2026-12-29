//! Drive the owned, offscreen settings window only. Neither AppKit's text
//! preferences nor the global keyboard focus are changed by these probes.
use coderim_presentation::{DesktopAction, DesktopState, Row, Section};
use objc2::rc::Retained;
use objc2::{MainThreadOnly, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSEvent, NSEventModifierFlags, NSEventType, NSScrollerStyle, NSTextField,
    NSView,
};
use objc2_foundation::{NSPoint, NSRange, NSSize, ns_string};
use std::sync::mpsc;

use super::super::{button::Button, localized};
use super::{Shell, capture, require};

pub(super) fn localize(state: &mut DesktopState, ko: bool) {
    state.ko = ko;
    let count = localized(ko, "1,200 토큰", "1,200 tokens");
    let ready = localized(ko, "준비됨", "Ready");
    state.status = localized(ko, "CodeRim · 미리보기", "CodeRim · Preview").into();
    state.rings[0].state = ready.into();
    state.rings[0].detail = format!("60% · {count}");
    state.rings[0].details = if ko {
        ["테스트 요금제", "5시간 · 60% · 14:00", "주간 · 20%"]
    } else {
        ["Test plan", "5h · 60% · 14:00", "Week · 20%"]
    }
    .map(String::from)
    .to_vec();
    for row in &mut state.rows {
        match row.title.as_str() {
            "Codex" => row.detail = count.into(),
            "Claude Code" => row.detail = ready.into(),
            _ => {}
        }
    }
}

fn field(root: &NSView, name: &str) -> Result<Retained<NSTextField>, String> {
    root.subviews()
        .iter()
        .filter_map(|item| item.downcast::<NSTextField>().ok())
        .find(|item| item.stringValue().to_string() == name)
        .ok_or_else(|| "Missing fixture label".to_string())
}

pub(super) fn button(root: &NSView, action: &DesktopAction) -> Result<Retained<Button>, String> {
    root.subviews()
        .iter()
        .filter_map(|item| item.downcast::<Button>().ok())
        .find(|item| item.sends(action))
        .ok_or_else(|| "Missing fixture button".to_string())
}

fn assert_bounds(view: &NSView, parent: &NSView) -> Result<(), String> {
    let r = view.frame();
    let bounds = parent.bounds().size;
    require(
        r.origin.x >= -0.5
            && r.origin.y >= -0.5
            && r.size.width > 0.
            && r.size.height > 0.
            && r.origin.x + r.size.width <= bounds.width + 0.5
            && r.origin.y + r.size.height <= bounds.height + 0.5,
        "Control outside settings bounds",
    )
}

fn large_text(shell: &Shell, source: &DesktopState) -> Result<(), String> {
    let s = &shell.settings;
    let content = s.window.contentView().ok_or("Missing settings content")?;
    let action = DesktopAction::Command("phone-disconnect".into());
    let original = s.scroll.scrollerStyle();
    let long_id = "sample".repeat(14);
    for (width, height, ko) in [
        (464., 380., true),
        (464., 576., false),
        (464., 576., true),
        (669., 380., false),
        (670., 380., true),
        (884., 576., false),
    ] {
        // Only the test window switches scroller style. A permanently
        // visible scroller consumes horizontal space on compact windows.
        s.scroll.setScrollerStyle(if width < 670. {
            NSScrollerStyle::Legacy
        } else {
            NSScrollerStyle::Overlay
        });
        s.window.setContentSize(NSSize::new(width, height));
        let mut state = source.clone();
        localize(&mut state, ko);
        state.status = localized(
            ko,
            "이 컴퓨터의 전송을 중단했습니다. iPhone에서도 기기를 제거하면 서버 정리가 끝납니다.",
            "Local sharing stopped. Remove this computer on iPhone to finish server cleanup.",
        )
        .into();
        if width == 669. {
            state.status = state.status.repeat(7);
        }
        state.rings[0].label = localized(
            ko,
            "깃허브 코파일럿 엔터프라이즈 계정",
            "GitHub Copilot Enterprise",
        )
        .into();
        state.rings[0].detail = localized(
            ko,
            "오늘 기기에서 사용한 토큰 1,234,567개",
            "1,234,567 tokens on this device today",
        )
        .into();
        state.chart.as_mut().ok_or("Missing fixture chart")?.title = localized(
            ko,
            "선택한 기간 동안 이 기기에서 사용한 일별 토큰",
            "Daily tokens used on this device for the selected period",
        )
        .into();
        let actions = [
            (
                "source/codex",
                "이 기기의 기록",
                "On this device",
                "Codex ✓",
            ),
            (
                "source/claude",
                "이 기기의 기록",
                "On this device",
                "Claude Code",
            ),
            ("range/today", "오늘", "Today", "110,000"),
            ("range/week", "이번 주", "This week", "2,640,101"),
            ("range/month", "이번 달", "This month", "3,140,110"),
            ("range/lifetime", "전체 기간", "All time", "12,577,338"),
            ("range/7", "7일", "7 days", ""),
            ("range/30", "30일", "30 days", "✓"),
            ("range/all", "전체", "All", ""),
            (
                "conversation/tokens",
                "토큰 차트",
                "Token chart",
                "✓ Device tokens",
            ),
            (
                "conversation/messages",
                "보낸 메시지 · 모델별",
                "Messages by model",
                "210",
            ),
            (
                "conversation/tools",
                "도구 호출",
                "Tool calls",
                "12,577,338",
            ),
            ("conversation/skills", "스킬 사용", "Skill uses", "1,092"),
            ("dimension/model", "모델별", "Models", ""),
            ("dimension/day", "날짜별", "Daily", ""),
            ("dimension/project", "프로젝트별", "Projects", "✓"),
            ("dimension/session", "세션별", "Sessions", ""),
            ("dimension/role", "에이전트", "Conversation roles", ""),
        ];
        state
            .rows
            .extend(actions.map(|(cmd, korean, english, detail)| Row {
                action: Some(DesktopAction::Command(cmd.into())),
                title: localized(ko, korean, english).into(),
                detail: detail.into(),
            }));
        state.rows.push(Row {
            title: long_id.clone(),
            ..Default::default()
        });
        state.rows.push(Row {
            title: localized(ko, "휴대폰 공유 중단", "Stop sharing with phone").into(),
            detail: localized(
                ko,
                "서버에서 이 컴퓨터의 데이터를 제거합니다.",
                "Also removes this computer’s copy from the relay.",
            )
            .into(),
            action: Some(action.clone()),
        });
        for section in Section::ALL {
            state.section = section;
            let scale = if width == 669. || width == 670. {
                1.
            } else {
                1.5
            };
            s.render_scaled(&state, true, scale);
            content.layoutSubtreeIfNeeded();
            // SAFETY: During the synchronous layout check the retained window
            // owns both its content view and the toolbar's containing frame.
            if let Some(frame) = unsafe { content.superview() } {
                frame.layoutSubtreeIfNeeded();
            }
            s.window.displayIfNeeded();
            let page = s.scroll.documentView().ok_or("Missing document")?;
            let status = field(&content, &state.status)?;
            let scroll = s.scroll.frame();
            require(
                field(&page, &long_id)?.frame().size.height > 24.,
                "Long unbroken identifier was clipped instead of wrapping",
            )?;
            require(
                (page.frame().size.width - s.scroll.contentSize().width).abs() < 1.,
                "Document requires horizontal scrolling",
            )?;
            require(
                s.window.title().to_string() == section.title(ko),
                "Missing section title in native toolbar",
            )?;
            require(
                s.search.isHidden()
                    || (s.search.window().as_ref() == Some(&s.window)
                        && !s.search.isHiddenOrHasHiddenAncestor()
                        && s.search.frame().size.width >= 90.),
                &format!(
                    "Toolbar search unavailable at {width}x{height} {section:?} {scale}. Attached={}, hidden={}, search={:?}, items={:?}",
                    s.search.window().is_some(),
                    s.search.isHiddenOrHasHiddenAncestor(),
                    s.search.frame(),
                    s.window.toolbar().map(|bar| bar
                        .items()
                        .iter()
                        .map(|i| (
                            i.itemIdentifier().to_string(),
                            i.isHidden(),
                            i.view()
                                .map(|view| (view.frame(), view.isHiddenOrHasHiddenAncestor()))
                        ))
                        .collect::<Vec<_>>())
                ),
            )?;
            require(
                (scroll.size.height - content.bounds().size.height).abs() < 0.5
                    && (status.isHidden()
                        || status.frame().origin.x + status.frame().size.width <= scroll.origin.x),
                "Toolbar or status reduced the viewport",
            )?;
            for child in s.sidebar.subviews().iter() {
                assert_bounds(&child, &s.sidebar)?;
            }
            for child in page.subviews().iter() {
                assert_bounds(&child, &page)?;
                if let Ok(label) = child.downcast::<NSTextField>() {
                    let size = label.frame().size;
                    require(
                        label.sizeThatFits(NSSize::new(size.width, 10000.)).height
                            <= size.height + 1.,
                        "Clipped settings text",
                    )?;
                }
            }
            if section == Section::Usage {
                let mut frames: Vec<objc2_foundation::NSRect> = Vec::new();
                for (cmd, _, _, _) in actions {
                    let control = button(&page, &DesktopAction::Command(cmd.into()))?;
                    let placement = control.frame();
                    require(
                        control.accessibilityLabel().is_some_and(|v| v.length() > 0),
                        "Usage control lacks an accessibility label",
                    )?;
                    if control.title().length() > 0 {
                        require(
                            control.sizeThatFits(NSSize::new(4000., 200.)).width
                                <= placement.size.width + 1.,
                            "Compact usage label is clipped",
                        )?;
                    }
                    for other in &frames {
                        require(
                            other.origin.x + other.size.width <= placement.origin.x + 0.5
                                || placement.origin.x + placement.size.width
                                    <= other.origin.x + 0.5
                                || other.origin.y + other.size.height <= placement.origin.y + 0.5
                                || placement.origin.y + placement.size.height
                                    <= other.origin.y + 0.5,
                            "Overlapping usage selection targets",
                        )?;
                    }
                    frames.push(placement);
                }
                for value in ["110,000", "2,640,101", "3,140,110", "12,577,338"] {
                    let number = field(&page, value)?;
                    require(
                        number.sizeThatFits(NSSize::new(4000., 200.)).width
                            <= number.frame().size.width + 1.,
                        "A local usage value cannot display every digit",
                    )?;
                }
                let usage = button(&page, &DesktopAction::SelectProvider("codex".into()))?;
                require(
                    usage
                        .accessibilityLabel()
                        .is_some_and(|text| text.to_string().contains(&state.rings[0].label)),
                    "Usage control lost its accessibility label",
                )?;
                let title = field(&page, &state.rings[0].label)?;
                let chart = field(&page, &state.chart.as_ref().unwrap().title)?;
                require(
                    title.frame().origin.y + title.frame().size.height <= chart.frame().origin.y,
                    "Wrapped usage caption covers the chart",
                )?;
            }
            if !ko && width == 464. && height == 576. && section == Section::Notch {
                capture(&content, "settings-Notch-large-en.png")?;
            }
            if ko && width == 464. && height == 576. && section == Section::Usage {
                capture(&content, "settings-Usage-large-ko.png")?;
            }
            let last = button(&page, &action)?;
            last.scrollRectToVisible(last.bounds());
            let visible = s.scroll.documentVisibleRect();
            let target = last.frame();
            require(
                last.sizeThatFits(NSSize::new(2000., 200.)).width <= target.size.width + 0.5
                    && target.origin.y >= visible.origin.y - 1.
                    && target.origin.y + target.size.height
                        <= visible.origin.y + visible.size.height + 1.,
                "Last action cannot be shown in full",
            )?;
        }
    }
    s.scroll.setScrollerStyle(original);
    Ok(())
}

pub(super) fn find(shell: &Shell) -> Result<(), String> {
    let menu = shell.app.mainMenu().ok_or("Missing application menu")?;
    let key = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::Command, 0.,
        shell.settings.window.windowNumber(), None, ns_string!("f"), ns_string!("f"), false, 3,
    ).ok_or("Cannot create Find event")?;
    require(menu.performKeyEquivalent(&key), "Find shortcut unavailable")
}

fn send_retained_item(shell: &Shell, item: &objc2_app_kit::NSMenuItem) {
    // SAFETY: The installed delegate owns this selector with one NSMenuItem
    // argument. Send directly to exercise delivery after validation changes.
    let _: () = unsafe { msg_send![&*shell.delegate, codeRimMenu: item] };
}

pub(super) fn navigation_menus(shell: &Shell, blocked: bool) -> Result<(), String> {
    use crate::native::menu::{PROVIDERS, QUIT, REFRESH, SETTINGS, UPDATES, USAGE};

    let main = shell.app.mainMenu().ok_or("Missing main menu")?;
    let app = main
        .itemAtIndex(0)
        .and_then(|i| i.submenu())
        .ok_or("Missing app menu")?;
    let status = shell
        .menu
        .item
        .menu(shell.app.mtm())
        .ok_or("Missing status menu")?;
    for menu in [app, status] {
        menu.update();
        for tag in [USAGE, PROVIDERS, REFRESH, SETTINGS, UPDATES, QUIT] {
            let item = menu.itemWithTag(tag).ok_or("Missing menu command")?;
            let disabled = blocked && matches!(tag, USAGE | PROVIDERS | REFRESH | UPDATES);
            require(
                item.isEnabled() != disabled,
                &format!("Menu command {tag} should be disabled={disabled}"),
            )?;
            if disabled {
                send_retained_item(shell, &item);
            }
        }
    }
    Ok(())
}

fn keyboard(shell: &Shell, actions: &mpsc::Receiver<DesktopAction>) -> Result<(), String> {
    let s = &shell.settings;
    let mut state = DesktopState {
        section: Section::Providers,
        ko: true,
        search: "예시".into(),
        ..DesktopState::sample()
    };
    for (width, detail) in [(520., false), (700., false), (520., true)] {
        if detail {
            state.section = Section::Usage;
            state.usage = Some(coderim_presentation::usage::UsagePage {
                can_go_back: true,
                ..Default::default()
            });
        }
        shell.apply(DesktopState {
            section: Section::General,
            ..DesktopState::default()
        });
        shell.apply(state.clone());
        find(shell)?;
        let editor = s
            .search
            .currentEditor()
            .ok_or("Find did not focus search")?;
        require(
            editor.selectedRange().length == 2,
            "Find did not select the query",
        )?;
        // SAFETY: the field editor is an NSTextInputClient. Replace the
        // selected text with the composing syllable in this test field only.
        unsafe {
            let _: () = msg_send![&*editor, setMarkedText: ns_string!("가"), selectedRange:NSRange::new(1,0), replacementRange:NSRange::new(0,2)];
        }
        require(
            crate::native::settings::composing(&s.search),
            "No marked Korean text",
        )?;
        navigation_menus(shell, true)?;
        if detail {
            let main = shell.app.mainMenu().ok_or("Missing Go menu")?;
            let back = main
                .itemArray()
                .iter()
                .filter_map(|i| i.submenu())
                .find_map(|menu| {
                    menu.update();
                    menu.itemArray()
                        .iter()
                        .find(|i| i.keyEquivalent().to_string() == "[")
                })
                .ok_or("Missing Command-[")?;
            require(!back.isEnabled(), "Back enabled during composition")?;
            send_retained_item(shell, &back);
        }
        // SAFETY: The delegate owns the search target and will check hasMarkedText.
        unsafe {
            s.search
                .sendAction_to(s.search.action(), s.search.target().as_deref());
        }
        state.status.push('⋅');
        shell.apply(state.clone());
        find(shell)?;
        require(
            actions.try_recv().is_err()
                && crate::native::settings::composing(&s.search)
                && editor.string().to_string() == "가",
            "Composition dispatched, changed, or ended before commit",
        )?;
        // SAFETY: finish the same NSTextInputClient composition.
        unsafe {
            let _: () = msg_send![&*editor, unmarkText];
        }
        navigation_menus(shell, false)?;
        let typed = ns_string!("코드림 검색");
        editor.setString(typed);
        editor.setSelectedRange(NSRange::new(2, 0));
        state.status.push('.');
        shell.apply(state.clone());
        s.window.setContentSize(NSSize::new(width, 420.));
        require(
            s.search.currentEditor().is_some_and(|field| {
                *field.string() == *typed && field.selectedRange() == NSRange::new(2, 0)
            }),
            "A repaint replaced an in-progress Korean search or moved the caret",
        )?;
        s.search.validateEditing();
        // SAFETY: The field is connected to the installed delegate and its
        // matching search action. This is an in-process control event.
        let sent = unsafe {
            s.search
                .sendAction_to(s.search.action(), s.search.target().as_deref())
        };
        require(
            sent && actions.try_recv() == Ok(DesktopAction::Search(typed.to_string())),
            "Search did not dispatch the edited value",
        )?;
    }
    if let Some(editor) = s.search.currentEditor() {
        // SAFETY: send the Escape editing command to our own field editor.
        unsafe {
            let _: () = msg_send![&*editor, doCommandBySelector:objc2::sel!(cancelOperation:)];
        }
        require(
            s.search.stringValue().length() == 0
                && actions.try_recv() == Ok(DesktopAction::Search(String::new())),
            "Escape did not cancel the active search",
        )?;
    }
    state.section = Section::General;
    state.usage = None;
    state.search.clear();
    shell.apply(state.clone());
    require(
        s.search.isHidden()
            && s.search.currentEditor().is_none()
            && s.search.stringValue().length() == 0,
        "General retained the provider search editor",
    )?;
    require(
        find(shell).is_err(),
        "Hidden search still handles Command-F",
    )?;
    state.section = Section::Usage;
    state.search = "프로젝트 검색".into();
    state.chart = Some(coderim_presentation::Chart {
        title: "검색에 일치한 토큰".into(),
        bars: vec![coderim_presentation::Bar {
            label: "2026-01-15".into(),
            value: 1300,
            detail: "토큰 · API 추정 USD 0.006500".into(),
            action: Some("bucket/0".into()),
        }],
    });
    shell.apply(state.clone());
    find(shell)?;
    let page = s.scroll.documentView().ok_or("Missing filtered chart")?;
    let plot = page
        .subviews()
        .iter()
        .find_map(|v| v.downcast::<super::super::chart::Plot>().ok())
        .ok_or("A filtered search hid the chart")?;
    let mark = button(&plot, &DesktopAction::Command("bucket/0".into()))?;
    require(
        mark.accessibilityLabel().is_some_and(|text| {
            let label = text.to_string();
            label.contains("1,300") && label.contains("0.006500")
        }),
        "Filtered chart lacks its usage or price",
    )?;
    for reviewing in [false, true] {
        state.reviewing = reviewing;
        state.usage_details = reviewing;
        state.chart = None;
        shell.apply(state.clone());
        require(
            s.search.isHidden()
                && s.search.stringValue().length() == 0
                && s.search.currentEditor().is_none(),
            "Review or disabled analytics retained the search field",
        )?;
    }
    state.search.clear();
    state.reviewing = false;
    state.usage_details = true;
    state.section = Section::Providers;
    shell.apply(state.clone());
    let action = DesktopAction::SelectProvider("codex".into());
    let page = s.scroll.documentView().ok_or("Missing keyboard document")?;
    let target = button(&page, &action)?;
    require(
        s.window.makeFirstResponder(Some(&target)),
        "Cannot focus action button",
    )?;
    state.status.push('.');
    shell.apply(state);
    s.window.setContentSize(NSSize::new(464., 380.));
    let focused = s
        .window
        .firstResponder()
        .and_then(|item| item.downcast::<Button>().ok())
        .ok_or("Refresh discarded keyboard focus")?;
    let next = s.scroll.documentView().ok_or("Missing rebuilt document")?;
    require(
        focused.sends(&action) && focused.isDescendantOf(&next),
        "Refresh focused a stale or unrelated button",
    )?;
    s.window.makeFirstResponder(None);
    let refresh = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::Command, 0.,
        s.window.windowNumber(), None, ns_string!("r"), ns_string!("r"), false, 15,
    ).ok_or("Cannot create Refresh event")?;
    let sent = shell
        .app
        .mainMenu()
        .ok_or("Missing menu")?
        .performKeyEquivalent(&refresh);
    let got = actions.try_iter().collect::<Vec<_>>();
    require(
        sent && got == [DesktopAction::Refresh],
        &format!("Command-R must refresh all eligible providers, sent {sent}, received {got:?}"),
    )?;
    println!("PASS marked Korean composition, caret, Command-F eligibility and Command-R refresh");
    require(
        actions.try_recv().is_err(),
        "Synthetic editor emitted a stale action",
    )
}

pub(super) fn exercise(
    shell: &Shell,
    state: &DesktopState,
    actions: &mpsc::Receiver<DesktopAction>,
) -> Result<(), String> {
    large_text(shell, state)?;
    keyboard(shell, actions)?;
    shell
        .settings
        .window
        .setContentSize(NSSize::new(884., 576.));
    shell.apply(state.clone());
    Ok(())
}
