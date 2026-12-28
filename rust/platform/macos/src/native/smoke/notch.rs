//! Exercise production drawing and input paths with synthetic measurements.
//! Events stay within these AppKit objects and never move the system pointer.
use super::{Shell, capture, require};
use coderim_presentation::{
    Controls, DesktopAction, DesktopState, Edge, RingActivity, RingStyle,
    notch::{Session, SessionPhase},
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
    for (label, expected) in [
        (
            "Second provider · Accounts",
            DesktopAction::OpenAccounts("claude".into()),
        ),
        (
            "Claude · Provider details",
            DesktopAction::SelectProvider("claude".into()),
        ),
        ("Refresh all", DesktopAction::Refresh),
    ] {
        require(
            target(shell, label)?.accessibilityPerformPress() && actions.try_recv() == Ok(expected),
            "Wrong tooltip action",
        )?;
    }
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
    pair.rings[0].card.scope += 1;
    pair.rings[0].card.plan = Some("Current plan".into());
    pair.rings[0].details.clear();
    shell.apply(pair.clone());
    let _ = prior.accessibilityPerformPress();
    require(
        prior.window().is_none()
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
    shell.apply(sample.clone());
    println!(
        "PASS notch hover, pointer pass-through, scoped refresh, tooltip links, account scrub, 70-provider paging, VoiceOver and menu"
    );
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
    ring.card.sessions = (1..=18)
        .map(|i| Session {
            id: format!("id-{i}"),
            title: format!("세션 {i}"),
            detail: if i == 1 {
                "사용량 차트 검토 중"
            } else {
                "준비됨"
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
    notch.scroll_at(center, 0., -1200., true, 3., &state);
    let _ = target(shell, "세션 18 ·")?;
    capture(&notch.surface, "notch-activity-remote.png")?;
    let service = target(shell, "60% 사용")?;
    voiceover(&service, "카드 위로 스크롤")?;
    voiceover(&service, "카드 아래로 스크롤")?;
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
    notch.scroll_at(center, 0., 1200., true, 4., &state);
    state.edge = Edge::Top;
    shell.apply(state.clone());
    require(
        target(shell, "세션 1 ·").is_err(),
        "Previous edge retained its session target",
    )?;
    let top = notch.layout().ok_or("Missing top layout")?;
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
    shell.apply(state);
    require(
        notch.expansion.get().is_none() && actions.try_recv().is_err(),
        "Replayed a completed peek",
    )?;
    println!(
        "PASS explicit session priority, disclosure, remote and nested sessions, Korean text, reduced motion and one-shot return"
    );
    Ok(())
}

mod matrix;
mod replay;
