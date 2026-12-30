//! Exercise production drawing and input paths with synthetic measurements.
//! Events stay within these AppKit objects and never move the system pointer.
use super::{Shell, capture, require};
use coderim_presentation::{
    Controls, DesktopAction, DesktopState, Edge, RingActivity, RingStyle,
    notch::{Session, SessionPhase, percent_pair},
    widget::{Page, Route},
};
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{NSAccessibility, NSScreen, NSView, NSWorkspace};
use objc2_foundation::NSPoint;
use std::sync::mpsc;

fn target(shell: &Shell, name: &str) -> Result<Retained<NSView>, String> {
    shell
        .notch
        .surface
        .subviews()
        .iter()
        .find(|child| {
            !child.isHiddenOrHasHiddenAncestor()
                && child
                    .accessibilityLabel()
                    .is_some_and(|s| s.to_string().contains(name))
        })
        .ok_or_else(|| format!("Missing visible notch control '{name}'"))
}
fn point((x, y): (f64, f64)) -> NSPoint {
    NSPoint::new(x, y)
}

fn status_visible(shell: &Shell, expected: &str) -> Result<(), String> {
    require(
        shell.notch.surface.subviews().iter().any(|child| {
            !child.isHiddenOrHasHiddenAncestor()
                && child
                    .accessibilityRole()
                    .is_some_and(|role| role.to_string() == "AXStaticText")
                && child
                    .accessibilityLabel()
                    .is_some_and(|label| label.to_string() == expected)
        }),
        &format!("Missing notch status '{expected}'"),
    )
}

fn voiceover(ring: &NSView, name: &str) -> Result<(), String> {
    let action = ring
        .accessibilityCustomActions()
        .and_then(|list| list.iter().find(|a| a.name().to_string() == name))
        .ok_or_else(|| format!("Missing accessibility action {name}"))?;
    // SAFETY: This is the retained action's own block. It takes no arguments.
    let handler = unsafe { action.handler().as_ref() }.ok_or("No handler")?;
    require(
        handler.call(()).as_bool(),
        "Accessibility action was not handled",
    )
}

fn scroll_actions(ring: &NSView, ko: bool, expected: [bool; 2]) -> Result<(), String> {
    let actions = ring
        .accessibilityCustomActions()
        .ok_or("Missing provider actions")?;
    let names = if ko {
        ["카드 위로 스크롤", "카드 아래로 스크롤"]
    } else {
        ["Scroll card up", "Scroll card down"]
    };
    let actual = names.map(|name| actions.iter().any(|a| a.name().to_string() == name));
    require(
        actual == expected,
        &format!("Expected scroll actions {expected:?}, got {actual:?}"),
    )
}

pub(super) fn blocked_sheet(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
) -> Result<(), String> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    let n = &shell.notch;
    let p = n.layout().ok_or("No notch during sheet")?;
    require(
        p.open && !shell.can_navigate(),
        "Missing sheet over open notch",
    )?;
    let center = point(p.ring_center(0, 0.));
    n.inspect(center, &shell.model.borrow());
    let ko = shell.model.borrow().ko;
    let ring = target(shell, if ko { "40% 남음" } else { "40% remaining" })?;
    n.begin_press(center, shell);
    n.end_press(center, shell);
    let _ = ring.accessibilityPerformPress();
    let detail = if ko {
        "Codex · 제공업체 상세"
    } else {
        "Codex · Provider details"
    };
    let _ = target(shell, detail)?.accessibilityPerformPress();
    let menu = n.make_menu(&shell.model.borrow(), false);
    menu.performActionForItemAtIndex(0);
    menu.performActionForItemAtIndex(1);
    // Option-drag dispatches a preference change on mouse-up separately
    // from a normal click. It must not move the panel during a request.
    let drag = |kind, at| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, at, NSEventModifierFlags::Option, 0., n.panel.windowNumber(), None, 1, 1, 1.,
        ).ok_or("Could not create synthetic Option-drag")
    };
    let moved = NSPoint::new(center.x + 20., center.y + 20.);
    let before = n.panel.frame();
    ring.mouseDown(&*drag(NSEventType::LeftMouseDown, center)?);
    ring.mouseDragged(&*drag(NSEventType::LeftMouseDragged, moved)?);
    let unchanged = n.panel.frame() == before;
    ring.mouseUp(&*drag(NSEventType::LeftMouseUp, moved)?);
    require(
        unchanged && shell.sheet.borrow().is_some() && actions.try_recv().is_err(),
        "A notch click, menu action or drag escaped an active sheet",
    )
}

pub(super) fn geometry(shell: &Shell, sample: &DesktopState) -> Result<(), String> {
    matrix::check(shell, sample)?;
    let notch = &shell.notch;
    let panel = &notch.panel;
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        let state = DesktopState {
            edge,
            ..sample.clone()
        };
        shell.apply(DesktopState {
            visible: false,
            ..state.clone()
        });
        shell.apply(state.clone());
        let folded = notch.layout().ok_or("Missing folded notch")?;
        require(
            !folded.open && !notch.animating(),
            "Folded strip is not idle",
        )?;
        let frame = panel.frame();
        notch.inspect(point(folded.handle().mid()), &state);
        let p = notch.layout().ok_or("Missing hover layout")?;
        require(
            panel.isVisible()
                && !panel.isKeyWindow()
                && p.open
                && frame == panel.frame()
                && p.shape(1.).depth > folded.shape(0.).depth,
            "Hover did not expand inside a stable panel",
        )?;
        let ring = target(shell, "60% used")?;
        require(
            ring.isAccessibilityElement()
                && ring
                    .accessibilityRole()
                    .is_some_and(|r| r.to_string() == "AXButton")
                && ring
                    .accessibilityLabel()
                    .is_some_and(|s| s.to_string().contains("Test plan")),
            "Incomplete provider accessibility",
        )?;
        let cursor = point(p.ring_center(0, 0.));
        notch.inspect(cursor, &state);
        let _ = target(shell, "Provider details")?;
        notch.inspect(NSPoint::new(-4., -4.), &state);
        require(
            panel.ignoresMouseEvents() && notch.layout().is_some_and(|v| v.open),
            "Missed mouse pass-through or collapse grace",
        )?;
        notch.inspect(cursor, &state);
        require(
            !panel.ignoresMouseEvents() && notch.hovering.get(),
            "Hover did not resume during grace",
        )?;
        if edge == Edge::Right {
            capture(&notch.surface, "notch-right.png")?;
        }
        notch.inspect(point(p.control(p.leading, false).mid()), &state);
        let _ = target(shell, "Accounts and providers")?;
        if edge == Edge::Bottom {
            capture(&notch.surface, "notch-bottom-controls.png")?;
        }
        for display in NSScreen::screens(panel.mtm()).iter() {
            notch.render_on(&state, &display);
            panel.displayIfNeeded();
            let area = notch.layout().ok_or("Missing display layout")?.display.area;
            let frame: crate::layout::Bounds = panel.frame().into();
            require(
                frame.x >= area.x - 1.
                    && frame.y >= area.y - 1.
                    && frame.right() <= area.right() + 1.
                    && frame.top() <= area.top() + 1.
                    && panel.backingScaleFactor() == display.backingScaleFactor(),
                "Panel outside usable display or at wrong backing scale",
            )?;
        }
    }
    shell.apply(sample.clone());
    notch.sleep(true, true);
    notch.sleep(false, true);
    notch.sleep(false, false);
    notch.render(sample);
    require(
        !panel.isVisible() && !notch.animating(),
        "Woke a suspended login session",
    )?;
    notch.sleep(true, false);
    notch.render(sample);
    require(panel.isVisible(), "Notch failed to resume")?;
    let menu = notch.make_menu(sample, true);
    menu.performActionForItemAtIndex(0);
    require(
        notch.layout().is_some_and(|p| p.open) && shell.model.borrow().hover,
        "Temporary pin altered preferences",
    )?;
    let menu = notch.make_menu(sample, true);
    menu.performActionForItemAtIndex(0);
    require(
        notch.layout().is_some_and(|p| !p.open),
        "Temporary pin did not release",
    )?;
    Ok(())
}

pub(super) fn actions(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
    sample: &DesktopState,
) -> Result<(), String> {
    let notch = &shell.notch;
    replay::check(shell, actions)?;
    let mut pair = DesktopState {
        hover: false,
        edge: Edge::Right,
        ..sample.clone()
    };
    let mut other = pair.rings[0].clone();
    other.label = "Claude".into();
    other.id = "claude".into();
    other.used_percent = Some(55.);
    other.detail = "55% used".into();
    other.details = vec!["Second provider".into()];
    other.card.plan = Some("Second provider".into());
    other.card.account = Some(DesktopAction::OpenAccounts("claude".into()));
    other.card.refresh = Some(DesktopAction::Command("ring-refresh/claude/0".into()));
    other.card.limits[0].used_percent = Some(55.);
    other.card.limits[0].reading = coderim_presentation::notch::percent_pair(55., false);
    other.card.limits[0].group = Some("Sonnet".into());
    other.card.stale = true;
    other.state = "Last known".into();
    other.card.measured = Some("09:30".into());
    pair.rings.push(other);
    pair.rings[0].activity = RingActivity::Working;
    pair.rings[1].activity = RingActivity::Waiting;
    // All coordinates in this stationary-pointer check belong to a single
    // display. A change of the host's main display legitimately dismisses a
    // card. Display transitions are exercised separately by the drag checks.
    crate::native::notch::checks::on_viewport(notch, 1440., 900., || {
        interaction::exercise(shell, actions, &pair)
    })?;
    pair.reduce_motion = false;
    shell.apply(pair.clone());
    require(
        notch.animating()
            != NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion(),
        "Working and waiting animation policy",
    )?;
    pair.reduce_motion = true;
    shell.apply(pair.clone());
    for r in &pair.rings {
        let _ = target(shell, r.activity.label(false).ok_or("Missing activity")?)?;
    }
    let first = target(shell, "60% used")?;
    require(
        first.accessibilityPerformPress()
            && actions.try_recv() == Ok(DesktopAction::Command("ring-refresh/codex/0".into()))
            && first.accessibilityPerformPress()
            && actions.try_recv().is_err(),
        "Ring must refresh one provider once",
    )?;
    let p = notch.layout().ok_or("Missing pair")?;
    notch.inspect(point(p.ring_center(1, 0.)), &pair);
    capture(&notch.surface, "notch-second-provider.png")?;
    let full = target(
        shell,
        "Sonnet · 5 hours · Percent used bar · 55% used · 45% left · Reset 14:00",
    )?;
    require(
        !full.accessibilityPerformPress(),
        "A quota reading sent an action",
    )?;
    for (label, expected) in [
        (
            "Second provider · Accounts",
            DesktopAction::OpenAccounts("claude".into()),
        ),
        (
            "Claude · Provider details",
            DesktopAction::SelectProvider("claude".into()),
        ),
        (
            "This Mac · 1,200 · Claude · Usage overview",
            DesktopAction::OpenWidget(Route {
                page: Page::Overview,
                provider: "claude".into(),
            }),
        ),
        (
            "Claude · Account limits",
            DesktopAction::OpenWidget(Route {
                page: Page::Limits,
                provider: "claude".into(),
            }),
        ),
        ("Refresh all", DesktopAction::Refresh),
    ] {
        require(
            target(shell, label)?.accessibilityPerformPress() && actions.try_recv() == Ok(expected),
            "Wrong tooltip action",
        )?;
    }
    let mut alerts = pair.clone();
    let active = &mut alerts.rings[1];
    active.card.plan = Some("    ".into());
    active.card.stale = false;
    active.card.measured = None;
    active.card.today = Some("9,223,372,036,854,775,807".into());
    active.state = "Ready".into();
    active.used_percent = Some(95.);
    active.detail = "95% used".into();
    active.details.clear();
    for (limit, used) in active.card.limits.iter_mut().zip([95., 75.]) {
        limit.used_percent = Some(used);
        limit.reading = percent_pair(used, false);
    }
    shell.apply(alerts.clone());
    let _ = target(shell, "Claude · Manage")?;
    let _ = target(shell, "9,223,372,036,854,775,807 · Claude · Usage overview")?;
    let _ = target(shell, "5% left · Critical · Reset 14:00")?;
    let _ = target(shell, "25% left · Low")?;
    capture(&notch.surface, "notch-alerts.png")?;
    alerts.rings[1].card.partial = true;
    alerts.rings[1].state = "Partial".into();
    for (refreshing, label) in [(false, "Partial"), (true, "Partial · Refreshing…")] {
        alerts.rings[1].card.refreshing = refreshing;
        shell.apply(alerts.clone());
        status_visible(shell, label)?;
        let _ = target(shell, "5% left · Reset 14:00")?;
        let _ = target(shell, "Claude · Account limits")?;
        require(
            target(shell, "5% left · Critical").is_err()
                && target(shell, "25% left · Low").is_err(),
            "Partial quota presented as a current warning",
        )?;
    }
    let active = &mut alerts.rings[1];
    active.card.partial = false;
    active.card.stale = true;
    active.card.refreshing = true;
    active.card.measured = Some("09:30".into());
    active.state = "Last known".into();
    shell.apply(alerts);
    status_visible(shell, "Last known · Refreshing… · 09:30")?;
    require(
        target(shell, "5% left · Critical").is_err() && target(shell, "25% left · Low").is_err(),
        "Stale quota presented as a current warning",
    )?;
    shell.apply(pair.clone());
    let menu = notch.make_menu(&pair, false);
    require(menu.numberOfItems() == 6, "Quick menu actions")?;
    menu.performActionForItemAtIndex(4);
    require(
        actions.try_recv() == Ok(DesktopAction::OpenAccounts("claude".into())),
        "Quick account action",
    )?;
    pair.rings.swap(0, 1);
    shell.apply(pair.clone());
    let mut reduced = pair.clone();
    reduced.rings.pop();
    shell.apply(reduced);
    let _ = target(shell, "Second provider · Accounts")?;
    shell.apply(pair.clone());
    let prior = target(shell, "Second provider · Accounts")?;
    let previous_overview = target(shell, "Claude · Usage overview")?;
    let previous_limits = target(shell, "Claude · Account limits")?;
    pair.rings[0].card.scope += 1;
    pair.rings[0].card.plan = Some("Current plan".into());
    pair.rings[0].details.clear();
    shell.apply(pair.clone());
    let _ = prior.accessibilityPerformPress();
    require(
        prior.window().is_none()
            && !previous_overview.accessibilityPerformPress()
            && !previous_limits.accessibilityPerformPress()
            && actions.try_recv().is_err()
            && target(shell, "Second provider").is_err(),
        "Superseded account retained text or accepted a press",
    )?;
    let mut many = pair.clone();
    for i in 2..70 {
        let mut r = many.rings[1].clone();
        r.id = format!("id-{i}");
        r.label = format!("Service {i}");
        many.rings.push(r);
    }
    shell.apply(many.clone());
    let p = notch.layout().ok_or("No provider page")?;
    let cursor = point(p.ring_center(0, 0.));
    let first = target(shell, "Providers 1–")?;
    voiceover(&first, "Next providers")?;
    voiceover(&target(shell, "Providers ")?.clone(), "Previous providers")?;
    require(
        notch.layout().is_some_and(|v| v.first == 0),
        "VoiceOver next/previous providers",
    )?;
    notch.scroll_at(cursor, 0., -3., true, 1., &many);
    notch.scroll_at(cursor, 0., 3., true, 1.1, &many);
    require(
        notch.layout().is_some_and(|v| v.first == p.capacity),
        "Notch paging or debounce",
    )?;
    let menu = notch.make_menu(&many, true);
    menu.performActionForItemAtIndex(2);
    require(
        notch.layout().is_some_and(|v| v.first == 0),
        "Context menu previous page",
    )?;
    for _ in 0..70 {
        notch.page_by(true, &many);
    }
    let _ = target(shell, "Service 69")?;
    require(
        actions.try_recv().is_err(),
        "Local paging triggered engine work",
    )?;
    // Apply a selection while on the last page. The page, the card,
    // input targets and the account menu must all use the same subset.
    let mut filtered = many.clone();
    filtered.notch_providers = Some(["codex".to_owned()].into_iter().collect());
    shell.apply(filtered.clone());
    let only = notch.layout().ok_or("Missing visible provider")?;
    require(
        only.first == 0
            && only.count == 1
            && filtered.rings.len() == 70
            && target(shell, "Service 69").is_err()
            && target(shell, "Claude").is_err(),
        "Hidden provider escaped into the notch or the previous page survived",
    )?;
    let remaining = target(shell, "Codex")?;
    voiceover(&remaining, "Show details")?;
    let _ = target(shell, "Codex · Provider details")?;
    let quick = notch.make_menu(&filtered, false);
    require(
        !quick
            .itemArray()
            .iter()
            .any(|i| i.title().to_string().contains("Claude")),
        "Hidden account remained in the notch shortcut menu",
    )?;
    let menu = notch.make_menu_at(&filtered, true, Some(0));
    let hide = menu
        .itemArray()
        .iter()
        .position(|i| i.title().to_string() == "Hide Codex from notch")
        .ok_or("Missing clicked provider action")?;
    menu.performActionForItemAtIndex(hide as isize);
    require(
        actions.try_recv() == Ok(DesktopAction::Command("notch-hide/codex".into())),
        "Hide targeted the old position instead of the current ring",
    )?;
    let list = menu
        .itemArray()
        .iter()
        .find_map(|i| i.submenu())
        .ok_or("Missing notch provider menu")?;
    require(
        list.itemArray()
            .iter()
            .any(|i| i.title().to_string() == "Claude" && i.state() == 0)
            && list
                .itemArray()
                .iter()
                .any(|i| i.title().to_string() == "Codex" && i.state() == 1),
        "The context menu did not retain the full provider list and check states",
    )?;
    list.performActionForItemAtIndex(0);
    require(
        actions.try_recv() == Ok(DesktopAction::Command("notch-provider/claude".into())),
        "Hidden Claude could not be restored from the menu",
    )?;
    list.performActionForItemAtIndex(list.numberOfItems() - 1);
    require(
        actions.try_recv() == Ok(DesktopAction::Command("notch-all".into())),
        "Show all did not dispatch",
    )?;
    filtered.notch_providers = Some(Default::default());
    shell.apply(filtered);
    require(
        !notch.panel.isVisible()
            && !remaining.accessibilityPerformPress()
            && actions.try_recv().is_err(),
        "Hiding all rings exposed a placeholder or left a live control",
    )?;
    shell.apply(pair.clone());
    require(
        notch.panel.isVisible() && notch.layout().is_some_and(|p| p.count == 2),
        "Restoring all providers did not restore the notch",
    )?;
    println!(
        "PASS notch selection, last page reset, account menu, VoiceOver, hide and restore, all hidden"
    );
    device_only(shell, actions, sample)?;
    shell.apply(sample.clone());
    println!(
        "PASS notch hover, pointer pass-through, scoped refresh, tooltip links, device-only and incomplete readings, account scrub, 70-provider paging, VoiceOver and menu"
    );
    Ok(())
}

fn device_only(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
    sample: &DesktopState,
) -> Result<(), String> {
    let mut state = DesktopState {
        hover: false,
        edge: Edge::Right,
        reduce_motion: true,
        ..sample.clone()
    };
    let ring = &mut state.rings[0];
    ring.card.stale = false;
    ring.card.device_tokens = Some(1_235);
    ring.card.limits.clear();
    ring.card.plan = None;
    ring.details.clear();
    ring.used_percent = None;
    ring.reset = None;
    for (ko, status, detail, caption, overview, limits) in [
        (
            false,
            "Device usage only",
            "Account limits off",
            "Today’s tokens · This Mac",
            "Usage overview",
            "Account limits",
        ),
        (
            true,
            "기기 사용량만 표시",
            "계정 한도 조회 꺼짐",
            "오늘 토큰 · 이 Mac",
            "사용량 개요",
            "계정 한도",
        ),
    ] {
        state.ko = ko;
        let ring = &mut state.rings[0];
        ring.state = status.into();
        ring.detail = detail.into();
        ring.card.today = Some(coderim_presentation::count(1_235, ko));
        ring.card.guidance = Some(detail.into());
        shell.apply(state.clone());
        let p = shell.notch.layout().ok_or("No device usage ring")?;
        shell.notch.inspect(point(p.ring_center(0, 0.)), &state);
        status_visible(shell, &format!("{status} · {detail}"))?;
        let service = target(shell, &format!("Codex · {status}"))?;
        scroll_actions(&service, ko, [false, false])?;
        let exact = format!("{caption} · 1,235");
        require(
            target(shell, &format!("Codex · {limits}")).is_err()
                && target(shell, "60%").is_err()
                && service
                    .accessibilityLabel()
                    .is_some_and(|label| label.to_string().contains(&exact))
                && target(shell, &format!("{exact} · Codex · {overview}"))?
                    .accessibilityPerformPress()
                && actions.try_recv()
                    == Ok(DesktopAction::OpenWidget(Route {
                        page: Page::Overview,
                        provider: "codex".into(),
                    })),
            "Device-only service presented account readings or lost access to local usage",
        )?;
        capture(
            &shell.notch.surface,
            if ko {
                "notch-device-only.png"
            } else {
                "notch-device-only-en.png"
            },
        )?;
        let mut pending = state.clone();
        let missing = if ko {
            "오늘 토큰 미확인"
        } else {
            "Today’s tokens unavailable"
        };
        pending.rings[0].state = missing.into();
        let card = &mut pending.rings[0].card;
        card.today = None;
        card.device_tokens = None;
        card.stale = true;
        shell.apply(pending.clone());
        shell.notch.inspect(point(p.ring_center(0, 0.)), &pending);
        status_visible(shell, &format!("{missing} · {detail}"))?;
        let open = if ko { "사용량 보기" } else { "View usage" };
        require(
            target(shell, caption).is_err()
                && target(shell, &format!("Codex · {open}"))?.accessibilityPerformPress()
                && actions.try_recv()
                    == Ok(DesktopAction::OpenWidget(Route {
                        page: Page::Overview,
                        provider: "codex".into(),
                    })),
            "A missing local reading left the old total visible or hid the usage overview",
        )?;
        capture(
            &shell.notch.surface,
            if ko {
                "notch-device-pending.png"
            } else {
                "notch-device-pending-en.png"
            },
        )?;
    }
    Ok(())
}

pub(super) fn sessions(
    shell: &Shell,
    actions: &mpsc::Receiver<DesktopAction>,
) -> Result<(), String> {
    let notch = &shell.notch;
    let mut state = DesktopState {
        edge: Edge::Right,
        ko: true,
        hover: true,
        controls: Controls::Leading,
        ring_style: RingStyle::Gradient,
        reduce_motion: true,
        animate_gradient: true,
        expand_serial: Some(100),
        ..DesktopState::sample()
    };
    let ring = &mut state.rings[0];
    ring.activity = RingActivity::Waiting;
    ring.state = "확인됨".into();
    ring.card.plan = Some("테스트 요금제".into());
    ring.detail = "60% 사용 · 1,200 토큰".into();
    ring.details = vec![
        "테스트 요금제".into(),
        "5시간 · 60% · 14:00".into(),
        "주간 · 20%".into(),
    ];
    for (limit, name) in ring.card.limits.iter_mut().zip(["5시간", "주간"]) {
        limit.name = name.into();
        limit.reading = percent_pair(limit.used_percent.ok_or("Missing fixture reading")?, true);
    }
    ring.card.sessions = (1..=18)
        .map(|i| Session {
            id: format!("id-{i}"),
            title: format!("세션 {i}"),
            detail: match i {
                1 => "사용량 차트 검토 중",
                2 => "입력 대기",
                18 => "상태 미상",
                _ => "작업 완료",
            }
            .into(),
            action: Some(DesktopAction::Command(format!("session:{i}"))),
            phase: match i {
                1 => SessionPhase::Working,
                2 => SessionPhase::Waiting,
                18 => SessionPhase::Unknown,
                _ => SessionPhase::Idle,
            },
            depth: usize::from(i == 2),
            remote: i == 18,
        })
        .collect();
    shell.apply(state.clone());
    require(
        !notch.animating()
            && notch.expansion.get() == Some(100)
            && notch.layout().is_some_and(|v| v.open),
        "Completion peek or reduced motion",
    )?;
    let layout = notch.layout().ok_or("Missing peek layout")?;
    notch.inspect(point(layout.ring_center(0, 0.)), &state);
    let _ = target(shell, "오늘 토큰 · 이 Mac · 1,200 · Codex · 사용량 개요")?;
    let _ = target(
        shell,
        "5시간 · 사용률 막대 · 60% 사용 · 40% 남음 · 초기화 14:00",
    )?;
    let _ = target(shell, "세션 · 입력 대기 1 · 작업 중 1")?;
    let fold = target(shell, "하위 작업 접기")?.frame();
    require(
        fold.size.width >= 20. && fold.size.height >= 20. && target(shell, "세션 4 ·").is_err(),
        "Session preview or disclosure target",
    )?;
    require(
        target(shell, "세션 1 ·")?.accessibilityPerformPress()
            && actions.try_recv() == Ok(DesktopAction::Command("session:1".into())),
        "Explicit session must beat peek",
    )?;
    capture(&notch.surface, "notch-activity-right.png")?;
    require(
        target(shell, "하위 작업 접기")?.accessibilityPerformPress()
            && target(shell, "세션 2 ·").is_err()
            && target(shell, "하위 작업 펼치기")?.accessibilityPerformPress(),
        "Session family expansion",
    )?;
    let center = point(
        layout
            .card(layout.ring_along(0), layout.card_height, 0.)
            .body
            .mid(),
    );
    notch.scroll_at(center, 0., -900., true, 2., &state);
    require(
        target(shell, "더 보기")?.accessibilityPerformPress(),
        "Session disclosure",
    )?;
    notch.scroll_at(center, 0., -10_000., true, 3., &state);
    let _ = target(shell, "세션 18 ·")?;
    capture(&notch.surface, "notch-activity-remote.png")?;
    let service = target(shell, "60% 사용")?;
    scroll_actions(&service, true, [true, false])?;
    voiceover(&service, "카드 위로 스크롤")?;
    voiceover(&service, "카드 아래로 스크롤")?;
    scroll_actions(&service, true, [true, false])?;
    let old = target(shell, "세션 18 ·")?;
    let frame = old.frame();
    state.rings[0].card.sessions[17].detail = "930 토큰 · 4분 전".into();
    shell.apply(state.clone());
    let updated = target(shell, "세션 18 · 930 토큰 · 4분 전")?;
    require(
        std::ptr::eq(&*old, &*updated)
            && frame == updated.frame()
            && target(shell, "세션 1 ·").is_err()
            && !notch.animating(),
        "Updating the last row discarded scroll, focus or reduced motion",
    )?;
    notch.scroll_at(center, 0., 10_000., true, 4., &state);
    scroll_actions(&service, true, [false, true])?;
    state.edge = Edge::Top;
    shell.apply(state.clone());
    require(
        target(shell, "세션 1 ·").is_err(),
        "Previous edge retained its session target",
    )?;
    let top = notch.layout().ok_or("Missing top layout")?;
    let service = target(shell, "60% 사용")?;
    scroll_actions(&service, true, [false, false])?;
    notch.inspect(point(top.ring_center(0, 0.)), &state);
    capture(&notch.surface, "notch-activity-top.png")?;
    let full = "작업 세부 정보가 노치 너비보다 긴 경우에도 끝까지 읽을 수 있습니다. ".repeat(2);
    state.rings[0].card.sessions[0].title = full.clone();
    state.rings[0].card.sessions[0].action = None;
    shell.apply(state.clone());
    let text = target(shell, &format!("{full} ·"))?;
    require(
        text.toolTip()
            .is_some_and(|s| s.to_string().contains(&full)),
        "Lost full localized session text",
    )?;
    require(
        target(shell, "60% 사용")?.accessibilityPerformPress()
            && actions.try_recv() == Ok(DesktopAction::FocusSession(100))
            && notch.expansion.get().is_none(),
        "Return click failed to consume peek",
    )?;
    shell.apply(state.clone());
    require(
        notch.expansion.get().is_none() && actions.try_recv().is_err(),
        "Replayed a completed peek",
    )?;
    // A parent on the last preview row must open its first child directly.
    // Use short labels so the same boundary is tested at every text scale.
    state.hover = false;
    state.expand_serial = None;
    let card = &mut state.rings[0].card;
    card.plan = None;
    card.account = None;
    card.today = None;
    card.limits.clear();
    card.sessions.truncate(4);
    card.sessions[0].title = "세션 1".into();
    card.sessions[3].depth = 1;
    shell.apply(state.clone());
    let p = notch.layout().ok_or("Missing short session card")?;
    notch.inspect(point(p.ring_center(0, 0.)), &state);
    require(
        target(shell, "세션 4 ·").is_err()
            && target(shell, "하위 작업 펼치기 · 세션 3")?.accessibilityPerformPress()
            && target(shell, "세션 4 ·").is_ok()
            && target(shell, "세션 접기")?.accessibilityPerformPress()
            && target(shell, "세션 4 ·").is_err()
            && actions.try_recv().is_err(),
        "Preview boundary disclosure failed or sent an external action",
    )?;
    println!(
        "PASS explicit session priority, disclosure, remote and nested sessions, Korean text, reduced motion and one-shot return"
    );
    Ok(())
}

mod interaction;
mod matrix;
mod replay;
