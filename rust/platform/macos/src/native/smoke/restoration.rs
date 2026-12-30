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
        let visit = |id: &str| -> Result<(), String> {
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
            super::toolbar_back(shell)?;
            require(actions.try_recv() == Ok(back), "Back button action failed")?;
            shell.apply(model.clone());
            require(
                (scroll.documentVisibleRect().origin.y - pos).abs() < 1.
                    && w.window
                        .firstResponder()
                        .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                        .is_some_and(|b| b.sends(&action)),
                "Back lost provider position or focus",
            )
        };
        for id in ids {
            autoreleasepool(|_| visit(id))?;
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
    autoreleasepool(|_| reorder::exercise(shell, actions))?;
    autoreleasepool(|_| navigation::exercise(shell))?;
    session_copy_targets(shell)?;
    autoreleasepool(|_| account_window(shell, actions))?;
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

fn account_fixture(
    ko: bool,
    count: usize,
    open: Option<usize>,
    selected: Option<usize>,
) -> DesktopState {
    use coderim_presentation::{AccountPanel, LocalLogin};
    let text = |kr: &'static str, en: &'static str| if ko { kr } else { en };
    let row = |title: &str, detail: &str, id: &str| Row {
        title: title.into(),
        detail: detail.into(),
        action: (!id.is_empty()).then(|| Action::Command(id.into())),
    };
    let team = |i: usize| {
        format!(
            "alex@example.invalid · {} {}",
            text("워크스페이스", "Workspace"),
            i + 1
        )
    };
    let local = row(
        "min@example.invalid",
        text("개인", "Personal"),
        "account-detect",
    );
    let monitored = selected
        .map(|i| format!("{} · {}", text("감시 중", "Monitoring"), team(i)))
        .unwrap_or_else(|| format!("{} · {}", local.title, local.detail));
    let mut rows = vec![
        row(
            text("기본 로그인", "Default sign-in"),
            text(
                "CodeRim에서 다른 계정의 사용량이나 한도를 확인해도 기본 로그인은 유지됩니다.",
                "Viewing usage or limits for another account keeps the default sign-in unchanged.",
            ),
            "",
        ),
        row(text("현재 감시", "Monitoring now"), &monitored, ""),
    ];
    if count == 0 {
        rows.clear();
    }
    if selected.is_some() {
        rows.push(row(
            text("기본 로그인으로 돌아가기", "Use default login"),
            "",
            "account-default",
        ));
    }
    for i in 0..count {
        let label = team(i);
        let mut add =
            |name: &str, title: &str| rows.push(row(title, &label, &format!("account-{name}/{i}")));
        let expanded = open == Some(i);
        add(
            "more",
            if expanded {
                text("접기", "Show less")
            } else {
                text("더보기", "More")
            },
        );
        if expanded {
            add("launch", text("새 CLI 열기…", "Open new CLI…"));
            if selected != Some(i) {
                add("monitor", text("모니터링만 변경…", "Monitor only…"));
            }
        }
        add("switch", text("Codex 계정 전환…", "Switch Codex account…"));
        if selected != Some(i) {
            add("view", text("한도만 보기", "View limits only"));
            if expanded {
                add("remove", text("저장 계정 제거", "Forget profile"));
            }
        }
    }
    if count < 12 {
        rows.push(row(
            text("공식 도구로 로그인", "Sign in with the official tool"),
            "",
            "account-new",
        ));
        rows.push(row(
            text("현재 기본 계정 저장", "Save default account"),
            text("본인 확인 후 보관", "Verify before saving"),
            "account-save/78",
        ));
        rows.push(row(
            text("로그인 폴더 추가", "Add signed-in profile"),
            "CODEX_HOME",
            "account-add",
        ));
    }
    DesktopState {
        ko,
        reduce_motion: true,
        section: Section::Usage,
        status: "CodeRim Preview · Refresh".into(),
        accounts: Some(AccountPanel {
            monitored: selected.map(|i| i.to_string()),
            provider: "codex".into(),
            signing_in: false,
            busy: false,
            reviewing: false,
            local: Some(LocalLogin {
                profile: local,
                verified: true,
            }),
            rows,
        }),
        ..DesktopState::default()
    }
}

fn browser_login(ko: bool) -> DesktopState {
    let text = |kr: &'static str, en: &'static str| if ko { kr } else { en };
    let mut state = account_fixture(ko, 0, None, None);
    let panel = state.accounts.as_mut().unwrap();
    panel.busy = true;
    panel.signing_in = true;
    panel.local = None;
    panel.rows = [
        (
            text("이 Mac에서 로그인", "Sign in on this Mac"),
            text(
                "브라우저에서 로그인하면 자동으로 연결됩니다.",
                "Finish in this browser to connect automatically.",
            ),
            "account-browser/42",
        ),
        (
            text("다른 컴퓨터에서 로그인", "Sign in on another computer"),
            text(
                "링크를 복사해 다른 컴퓨터에서 여세요.",
                "Open this link on your other computer.",
            ),
            "account-copy/42",
        ),
        (
            text("로그인 마치기", "Finish signing in"),
            text(
                "로그인 후 localhost 주소 전체를 붙여넣으세요.",
                "Paste the full localhost address after sign-in.",
            ),
            "account-return/42",
        ),
        (text("로그인 취소", "Cancel sign-in"), "", "account-cancel"),
    ]
    .into_iter()
    .map(|(title, detail, key)| Row {
        title: title.into(),
        detail: detail.into(),
        action: Some(Action::Command(key.into())),
    })
    .collect();
    state
}

fn blocked_review(ko: bool) -> DesktopState {
    let text = |kr: &'static str, en: &'static str| if ko { kr } else { en };
    let mut state = account_fixture(ko, 1, None, None);
    let account = state.accounts.as_mut().unwrap();
    account.local = None;
    account.reviewing = true;
    account.rows = [
        (text("현재 기본 로그인", "Current default login"), "min@example.invalid · Personal", ""),
        (text("전환할 계정", "Sign in as"), "alex@example.invalid · Workspace 1", ""),
        (text("기본 로그인 변경", "Change default login"), text(
            "공식 CLI의 브라우저 로그인으로 기본 계정을 변경합니다. Codex 앱은 열지 않습니다.",
            "Sign in through the official CLI in your browser. The closed Codex app will stay closed."), ""),
        (text("감시 범위", "Monitoring"), text(
            "기기 기록은 유지합니다. 이전 한도와 서버 이력 동의는 지우고, 인증이 불확실하면 한도 조회를 중지합니다.",
            "Device history stays. Previous limits and account-history consent are cleared. Limits pause if identity is uncertain."), ""),
        (text("작업 상태 다시 확인", "Check sessions again"), text(
            "세션을 마치고 CLI를 종료한 후 다시 확인하세요.",
            "Finish active sessions and close the CLI before trying again."), "account-login/0"),
        (text("취소", "Cancel"), "", "account-cancel"),
    ].into_iter().map(|(title,detail,id)| Row {
        title:title.into(), detail:detail.into(),
        action:(!id.is_empty()).then(|| Action::Command(id.into()))
    }).collect();
    state
}

fn account_bounds(parent: &objc2_app_kit::NSView) -> Result<(), String> {
    use objc2_app_kit::NSTextField;
    let bounds = parent.bounds().size;
    for child in parent.subviews().iter().filter(|v| !v.isHidden()) {
        let frame = child.frame();
        let size = frame.size;
        require(
            frame.origin.x >= -0.5
                && frame.origin.y >= -0.5
                && frame.origin.x + size.width <= bounds.width + 0.5
                && frame.origin.y + size.height <= bounds.height + 0.5,
            &format!("Account view outside parent {frame:?} in {bounds:?}"),
        )?;
        if let Some(field) = child.downcast_ref::<NSTextField>() {
            let height = field.sizeThatFits(NSSize::new(size.width, 10_000.)).height;
            require(
                height <= size.height + 1.,
                &format!("Clipped account text {} at {frame:?}", field.stringValue()),
            )?;
        }
    }
    Ok(())
}

fn page_review(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    use crate::native::button::Button;
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::ns_string;
    let accounts = &shell.account_window;
    let window = &accounts.window;
    let view = window.contentView().ok_or("Missing account root")?;
    let cancel = button(&view, &Action::Command("account-cancel".into()))?;
    require(
        window.makeFirstResponder(Some(&cancel)),
        "Cannot focus review Cancel",
    )?;
    let scroll = &accounts.scroll;
    let doc = scroll.documentView().ok_or("Missing review document")?;
    let visible = scroll.documentVisibleRect();
    let bottom = doc.bounds().size.height - visible.size.height;
    require(
        visible.origin.y.abs() < 1.,
        "Review did not start at the top",
    )?;
    for (code, symbol, target) in [
        (121, ns_string!("\u{f72d}"), bottom.max(0.)),
        (116, ns_string!("\u{f72c}"), 0.),
    ] {
        let key = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::Function, 0.,
            window.windowNumber(), None, symbol, symbol, false, code,
        ).ok_or("Missing review page key")?;
        let mut y = scroll.documentVisibleRect().origin.y;
        while (y - target).abs() > 1. {
            window.sendEvent(&key);
            let next = scroll.documentVisibleRect().origin.y;
            require(
                (next - target).abs() <= (y - target).abs() - 0.5
                    && (next - y).abs() < visible.size.height
                    && window
                        .firstResponder()
                        .and_then(|r| r.downcast::<Button>().ok())
                        .is_some_and(|b| std::ptr::eq(&*b, &*cancel))
                    && actions.try_recv().is_err(),
                &format!(
                    "Review page key {code} moved {y} to {next} toward {target} or changed Cancel focus"
                ),
            )?;
            y = next;
        }
    }
    Ok(())
}

fn account_window(shell: &Shell, actions: &Receiver<Action>) -> Result<(), String> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSScrollerStyle, NSTextField};
    use objc2_foundation::ns_string;
    let accounts = &shell.account_window;
    let window = &accounts.window;
    let view = window.contentView().ok_or("No account root")?;
    let sample = account_fixture(false, 2, None, None);
    let local = account_fixture(true, 0, None, None);
    shell.apply(local);
    let compact = view.bounds().size;
    require(
        window.isVisible() && compact.width == 560. && (300. ..=380.).contains(&compact.height),
        &format!("Local account window retained unused space at {compact:?}"),
    )?;
    account_bounds(&view)?;
    capture(&view, "accounts-local-default-ko.png")?;
    shell.apply(sample.clone());
    require(
        view.bounds().size == compact,
        "Adding a profile moved the open window",
    )?;
    shell.apply(DesktopState::default());
    shell.apply(DesktopState {
        reduce_motion: false,
        ..sample.clone()
    });
    shell.apply(sample.clone());
    require(
        view.bounds().size == NSSize::new(560., 400.),
        "Saved profiles did not regain their full window",
    )?;
    require(
        accounts.scroll.layer().is_none_or(|layer| {
            // SAFETY: Only test the presence of our own named opacity
            // animation. Never modify the object retained by the layer.
            unsafe { layer.animationForKey(ns_string!("opacity")).is_none() }
        }),
        "An account transition continued after enabling Reduce Motion",
    )?;
    account_confirmation_menu(shell, actions, &sample)?;
    require(
        window.contentMinSize() == NSSize::new(500., 300.),
        "Account minimum size",
    )?;
    let command = |key: &str| Action::Command(key.into());
    let original_scroller = accounts.scroll.scrollerStyle();
    for (w, h, style) in [
        (560., 400., NSScrollerStyle::Overlay),
        (500., 300., NSScrollerStyle::Legacy),
    ] {
        // Reproduce a change in the system scroll-bar preference while the
        // account window is open without changing the user's defaults.
        accounts.scroll.setScrollerStyle(style);
        accounts.scroll.setAutohidesScrollers(true);
        window.setContentSize(NSSize::new(w, h));
        for (scale, suffix) in [(1., ""), (1.5, "-large")] {
            let render = |model: &DesktopState, reset: bool| {
                accounts.render_scaled(model, reset, scale);
                view.layoutSubtreeIfNeeded();
                let page = accounts
                    .scroll
                    .documentView()
                    .ok_or("Missing account document")?;
                account_bounds(&view)?;
                account_bounds(&page)?;
                Ok::<_, String>(page)
            };
            let page = render(&account_fixture(true, 0, None, None), true)?;
            require(
                window.isVisible()
                    && button(&view, &command("account-new"))?.isEnabled()
                    && button(&view, &command("account-close"))?.isEnabled()
                    && button(&page, &command("account-save/78"))?.isEnabled()
                    && button(&page, &command("account-detect"))?.isEnabled()
                    && button(&page, &command("account-view/0")).is_err(),
                "Default sign-in without saved profiles",
            )?;
            capture(&view, &format!("accounts-local-{w}-ko{suffix}.png"))?;
            let folded = render(&sample, true)?;
            let more = button(&folded, &command("account-more/0"))?;
            require(
                !more.isAccessibilityExpanded()
                    && more
                        .accessibilityRole()
                        .is_some_and(|r| r.to_string() == "AXDisclosureTriangle")
                    && button(&folded, &command("account-view/0"))?.isEnabled()
                    && button(&folded, &command("account-switch/0"))?.isEnabled()
                    && button(&folded, &command("account-remove/0")).is_err()
                    && button(&folded, &command("account-monitor/0")).is_err(),
                "Folded profile exposed hidden actions or lost its disclosure",
            )?;
            require(
                folded.subviews().iter().any(|v| {
                    v.downcast_ref::<NSTextField>().is_some_and(|field| {
                        field.stringValue().to_string() == "Saved profiles (2)"
                            && field.visibleRect().size.height + 1. >= field.frame().size.height
                    })
                }) && more.visibleRect().size.height > 0.,
                "The default login hid the saved count or the first workspace",
            )?;
            capture(&view, &format!("accounts-folded-{w}{suffix}.png"))?;
            require(
                more.accessibilityPerformPress()
                    && actions.try_recv() == Ok(command("account-more/0")),
                "Profile disclosure dispatched the wrong command",
            )?;
            let expanded = render(&account_fixture(false, 2, Some(0), None), false)?;
            let inactive = button(&expanded, &command("account-monitor/0"))?;
            require(
                button(&expanded, &command("account-more/0"))?.isAccessibilityExpanded()
                    && !more.accessibilityPerformPress()
                    && actions.try_recv().is_err()
                    && button(&expanded, &command("account-remove/0"))?
                        .visibleRect()
                        .size
                        .height
                        > 0.
                    && button(&expanded, &command("account-remove/1")).is_err()
                    && button(&view, &command("account-add"))?
                        .visibleRect()
                        .size
                        .height
                        > 0.,
                "Profile disclosure did not reveal only the requested workspace",
            )?;
            capture(&view, &format!("accounts-expanded-{w}{suffix}.png"))?;
            let retained_name = expanded
                .subviews()
                .iter()
                .filter_map(|v| v.downcast::<NSTextField>().ok())
                .find(|field| field.stringValue().to_string().contains("Workspace 1"))
                .ok_or("Missing profile name")?;
            for ko in [true, false] {
                let selected = render(&account_fixture(ko, 1, None, Some(0)), true)?;
                let active = button(&selected, &command("account-more/0"))?;
                require(
                    button(&selected, &command("account-default"))?.isEnabled()
                        && button(&selected, &command("account-save/78"))?.isEnabled()
                        && button(&selected, &command("account-switch/0"))?.isEnabled()
                        && active.isEnabled()
                        && active.visibleRect().size.height + 1. >= active.frame().size.height
                        && !inactive.accessibilityPerformPress()
                        && !inactive
                            .accessibilityLabel()
                            .is_some_and(|s| s.to_string().contains("Workspace 1"))
                        && retained_name.stringValue().is_empty()
                        && actions.try_recv().is_err(),
                    &format!(
                        "Saved profile action hidden or stale identity retained at {w}/{scale}, ko={ko}"
                    ),
                )?;
                let names = selected
                    .subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<NSTextField>().ok())
                    .filter(|v| v.stringValue().to_string().contains("alex@example.invalid"))
                    .collect::<Vec<_>>();
                require(
                    names.len() == 1
                        && names[0].visibleRect().size.height + 1. >= names[0].frame().size.height,
                    &format!("Duplicate or obscured active workspace at {w}/{scale}, ko={ko}"),
                )?;
                let locale = if ko { "-ko" } else { "" };
                capture(&view, &format!("accounts-selected-{w}{locale}{suffix}.png"))?;
            }
            let active_last = render(&account_fixture(false, 12, None, Some(11)), true)?;
            require(
                button(&active_last, &command("account-more/11"))?
                    .frame()
                    .origin
                    .y
                    < button(&active_last, &command("account-more/0"))?
                        .frame()
                        .origin
                        .y
                    && button(&active_last, &command("account-switch/11"))?.isEnabled(),
                "The monitored workspace was buried under 11 inactive profiles",
            )?;
            let mut unverified = account_fixture(false, 1, None, None);
            let account = unverified.accounts.as_mut().unwrap();
            account.provider = "claude".into();
            let local = account.local.as_mut().unwrap();
            local.verified = false;
            local.profile.title = "Sign-in not verified".into();
            local.profile.detail = "Usage collection is on for this Mac.".into();
            account.rows[1].detail = "Device history · Sign-in not verified".into();
            account.rows.retain(|row| !matches!(
                &row.action, Some(Action::Command(id)) if id == "account-save/78" || id.starts_with("account-view/")
            ));
            let page = render(&unverified, true)?;
            require(
                button(&page, &command("account-detect"))?.isEnabled()
                    && button(&page, &command("account-save/78")).is_err()
                    && button(&page, &command("account-view/0")).is_err()
                    && button(&page, &command("account-switch/0"))?.isEnabled(),
                "Unverified Claude login showed unavailable actions or lost retry",
            )?;
            for ko in [true, false] {
                let login = render(&browser_login(ko), true)?;
                require(
                    button(&view, &command("account-close")).is_err()
                        && button(&view, &command("account-new")).is_err()
                        && button(&view, &command("account-cancel"))?.isEnabled(),
                    "Browser sign-in must replace Add Account and offer Cancel",
                )?;
                for (key, kr, en) in [
                    ("account-browser/42", "브라우저 열기", "Open browser"),
                    ("account-copy/42", "링크 복사", "Copy link"),
                    ("account-return/42", "주소 붙여넣기…", "Paste address…"),
                ] {
                    let control = button(&login, &command(key))?;
                    require(
                        control.title().to_string() == if ko { kr } else { en }
                            && control.frame().origin.y + control.frame().size.height
                                <= accounts.scroll.documentVisibleRect().size.height
                            && control.isEnabled()
                            && control.accessibilityPerformPress()
                            && actions.try_recv() == Ok(command(key)),
                        "Missing or misrouted browser login action",
                    )?;
                }
                let language = if ko { "ko" } else { "en" };
                capture(&view, &format!("accounts-login-{w}-{language}{suffix}.png"))?;
                let review = render(&blocked_review(ko), true)?;
                let retry = button(&view, &command("account-login/0"))?;
                let title = if ko {
                    "작업 상태 다시 확인"
                } else {
                    "Check sessions again"
                };
                require(
                    retry.title().to_string() == title
                        && retry
                            .accessibilityLabel()
                            .is_some_and(|v| v.to_string() == title)
                        && button(&view, &command("account-cancel"))?
                            .keyEquivalent()
                            .to_string()
                            == "\u{1b}"
                        && button(&review, &command("account-login/0")).is_err()
                        && button(&review, &command("account-login-confirm")).is_err()
                        && !review.subviews().iter().any(|v| {
                            v.downcast_ref::<NSTextField>().is_some_and(|t| {
                                let label = t.stringValue().to_string();
                                matches!(label.as_str(), "In use" | "현재 사용 중")
                                    || label.starts_with("Saved profiles")
                                    || label.starts_with("저장한 프로필")
                            })
                        }),
                    "Blocked login review looked like a saved or active profile",
                )?;
                page_review(shell, actions)?;
                require(
                    retry.accessibilityPerformPress()
                        && actions.try_recv() == Ok(command("account-login/0")),
                    "Session recheck dispatch",
                )?;
                let esc = objc2_foundation::ns_string!("\u{1b}");
                let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0.,
                    window.windowNumber(), None, esc, esc, false, 53,
                ).ok_or("Missing Escape event")?;
                require(
                    window.performKeyEquivalent(&event)
                        && actions.try_recv() == Ok(command("account-cancel"))
                        && actions.try_recv().is_err(),
                    "Escape should cancel the current review and leave Accounts open",
                )?;
                let locale = if ko { "-ko" } else { "" };
                capture(&view, &format!("accounts-blocked-{w}{locale}{suffix}.png"))?;
                if w == 500. && scale > 1. {
                    // A long status moves from the fixed footer into the document.
                    // Re-evaluate the scroll range after wrapping the new text.
                    let mut long = blocked_review(ko);
                    long.status = if ko {
                        "진행 중인 작업이 있어 기본 로그인 전환을 보류했습니다. 모든 세션을 마친 다음 다시 확인하세요. "
                    } else {
                        "The default login is unchanged while work is in progress. Finish the active sessions and check again. "
                    }.repeat(4);
                    let updated = render(&long, false)?;
                    require(
                        updated.bounds().size.height
                            > 2. * accounts.scroll.documentVisibleRect().size.height,
                        "Expected a multi-page login review",
                    )?;
                    page_review(shell, actions)?;
                }
            }
            render(&account_fixture(false, 12, None, None), true)?;
            capture(&view, &format!("accounts-{w}{suffix}.png"))?;
            for index in 0..12 {
                let page = render(&account_fixture(false, 12, Some(index), None), true)?;
                require(
                    button(&view, &command("account-new")).is_err()
                        && button(&view, &command("account-add")).is_err()
                        && page.bounds().size.height > accounts.scroll.bounds().size.height,
                    "Full profile list failed to scroll or offered a thirteenth profile",
                )?;
                for choice in [
                    "account-more",
                    "account-launch",
                    "account-switch",
                    "account-view",
                    "account-monitor",
                    "account-remove",
                ] {
                    let control = button(&page, &command(&format!("{choice}/{index}")))?;
                    require(
                        control.accessibilityLabel().is_some_and(|s| {
                            s.to_string().contains(&format!("Workspace {}", index + 1))
                        }),
                        "Account action missing its workspace",
                    )?;
                }
            }
            let page = accounts.scroll.documentView().ok_or("No saved profiles")?;
            let action = command("account-view/11");
            let last = button(&page, &action)?;
            let has_focus = |button: &crate::native::button::Button| {
                window
                    .firstResponder()
                    .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                    .is_some_and(|focused| std::ptr::eq(&*focused, button))
            };
            last.scrollRectToVisible(last.bounds());
            require(
                window.makeFirstResponder(Some(&last))
                    && last.accessibilityPerformPress()
                    && actions.try_recv() == Ok(action.clone()),
                "Wrong profile preview action",
            )?;
            let start = accounts.scroll.documentVisibleRect().origin.y;
            let before = last.frame().origin.y;
            let held_focus = has_focus(&last);
            let mut preview = account_fixture(false, 12, Some(11), None);
            let checking = preview.accounts.as_mut().unwrap();
            checking.busy = true;
            checking.local = None;
            checking.rows = vec![Row {
                title: "Checking identity · cancel".into(),
                detail: String::new(),
                action: Some(command("account-cancel")),
            }];
            render(&preview, false)?;
            let reading = preview.accounts.as_mut().unwrap();
            reading.busy = false;
            reading.reviewing = true;
            reading.rows[0].title = "Back to accounts".into();
            reading.rows.insert(
                0,
                Row {
                    title: "Workspace 12".into(),
                    detail: "5 hours · 40% remaining".into(),
                    action: None,
                },
            );
            render(&preview, true)?;
            preview.status = "Updated".into();
            render(&preview, false)?;
            let esc = ns_string!("\u{1b}");
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown,NSPoint::ZERO,NSEventModifierFlags::empty(),0.,window.windowNumber(),None,esc,esc,false,53,
            ).ok_or("Missing preview Escape event")?;
            require(
                window.performKeyEquivalent(&event)
                    && actions.try_recv() == Ok(command("account-cancel"))
                    && actions.try_recv().is_err(),
                "Escape did not leave the profile preview",
            )?;
            let page = render(&account_fixture(false, 12, Some(11), None), true)?;
            let restored = button(&page, &action)?;
            let top = accounts.scroll.documentVisibleRect().origin.y;
            let visible = restored.visibleRect().size.height;
            let focused = has_focus(&restored);
            let in_place = start > 0.
                && (top - start).abs() <= 1.
                && (restored.frame().origin.y - before).abs() <= 1.
                && visible > 0.;
            if !in_place || !focused {
                return Err(format!(
                    "Escape to profile 12 at {w}x{h}, type {scale}x, backing {}x, {:?}: \
                     scroll {start} -> {top}, button y {before} -> {}, visible {visible}, \
                     focus {held_focus} -> {focused}",
                    window.backingScaleFactor(),
                    accounts.scroll.scrollerStyle(),
                    restored.frame().origin.y,
                ));
            }
            require(
                !last.accessibilityPerformPress() && actions.try_recv().is_err(),
                "Retired profile 12 button accepted a press after Escape",
            )?;
            let end = button(&page, &command("account-remove/11"))?;
            require(
                window.makeFirstResponder(Some(&end)),
                "Cannot focus 12th profile",
            )?;
            let done = button(&view, &command("account-close"))?;
            let tab = objc2_foundation::ns_string!("\t");
            let key=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), 0., window.windowNumber(), None,tab,tab,false,48
            ).ok_or("Missing account Tab event")?;
            end.keyDown(&key);
            require(
                window
                    .firstResponder()
                    .and_then(|r| r.downcast::<crate::native::button::Button>().ok())
                    .is_some_and(|b| b.same_control(&done))
                    && accounts.scroll.documentVisibleRect().origin.y > 0.
                    && done.visibleRect().size.height > 0.,
                "Tab did not reach the fixed Done button",
            )?;
        }
    }
    accounts.scroll.setScrollerStyle(original_scroller);
    let old = button(&view, &command("account-close"))?;
    window.close();
    require(
        actions.try_recv() == Ok(command("account-close"))
            && accounts.scroll.documentView().is_none()
            && !old.accessibilityPerformPress()
            && actions.try_recv().is_err(),
        "Close did not scrub account window",
    )?;
    shell.apply(DesktopState::default());
    shell.apply(sample);
    require(
        window.isVisible() && view.bounds().size == NSSize::new(500., 300.),
        "Reopening accounts lost the user's resize",
    )?;
    println!(
        "PASS compact first login, stable live account window, profile list size and user resize"
    );
    shell.apply(DesktopState::default());
    println!(
        "PASS local and remote browser login controls, 0/1/2/12 saved profiles, workspace disclosures and blocked review, Page Down/Up from Cancel, stale controls, Tab to Done and reopen at both window sizes and 100/150% type"
    );
    Ok(())
}

fn account_confirmation_menu(
    shell: &Shell,
    actions: &Receiver<Action>,
    sample: &DesktopState,
) -> Result<(), String> {
    use crate::native::menu::REFRESH;
    use objc2::MainThreadOnly;
    let mut review = sample.clone();
    let panel = review.accounts.as_mut().unwrap();
    panel.reviewing = true;
    panel.local = None;
    panel.rows = [("Forget profile", "confirm"), ("Cancel", "cancel")]
        .into_iter()
        .map(|(title, id)| Row {
            title: title.into(),
            detail: String::new(),
            action: Some(Action::Command(id.into())),
        })
        .collect();
    for model in [&review, sample] {
        shell.apply(model.clone());
        let allowed = model == sample;
        let app = shell
            .app
            .mainMenu()
            .and_then(|menu| menu.itemAtIndex(0))
            .and_then(|item| item.submenu())
            .ok_or("Missing application menu")?;
        let status = shell
            .menu
            .item
            .menu(shell.app.mtm())
            .ok_or("Missing status menu")?;
        for menu in [app, status] {
            menu.update();
            let item = menu
                .itemWithTag(REFRESH)
                .ok_or("Missing Refresh menu item")?;
            require(
                item.isEnabled() == allowed && shell.menu_command(REFRESH).is_some() == allowed,
                "Refresh shortcut ignored the inline account confirmation",
            )?;
        }
        let quick = shell.notch.make_menu(model, false);
        require(
            quick
                .itemAtIndex(0)
                .is_some_and(|item| item.isEnabled() == allowed),
            "Quick refresh did not match the account confirmation",
        )?;
        if !allowed {
            shell.dispatch(Action::Refresh);
            require(
                actions.try_recv().is_err(),
                "Refresh dismissed an account confirmation",
            )?;
        }
    }
    Ok(())
}
