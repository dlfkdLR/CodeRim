//! Adapt the original migration fixtures to the measured, scrollable card.
//! Called only by the AppKit self-test, never by the rendering loop.
use super::*;
use coderim_presentation::notch::{Limit, Session, SessionPhase};
use objc2::rc::autoreleasepool;

pub(in crate::native) fn reading_without_pointer(n: &Notch) -> bool {
    n.assisted.get() && n.clear_deadline.get().is_none() && n.fold_deadline.get().is_none()
}

/// Keep re-renders triggered by real AppKit events on the same reference
/// viewport. The real monitor and its accessibility settings stay untouched.
pub(in crate::native) fn on_viewport(
    notch: &Notch,
    width: f64,
    height: f64,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let screen = Bounds::new(0., 0., width, height);
    let display = Display {
        screen,
        area: screen,
        scale: notch.panel.backingScaleFactor(),
        camera: None,
    };
    on_display(notch, display, check)
}

pub(in crate::native) fn on_display(
    notch: &Notch,
    display: Display,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let previous = notch.replay_display.replace(Some(display));
    let result = check();
    notch.hide();
    notch.replay_display.set(previous);
    result
}

fn text_heights(p: Layout) -> Result<(), String> {
    let mut labels = [
        "",
        "Usage unavailable",
        "표시할 데이터가 없습니다",
        "é",
        "e\u{301}",
        "👨‍👨‍👧‍👦",
        "שלום 29%",
        "رصيد\nمتاح",
        "ab\0cd",
    ]
    .map(String::from)
    .to_vec();
    labels.extend([1023, 1024, 1025].map(|n| "W".repeat(n)));
    labels.extend((0..64).map(|n| format!("{}{n}", "i".repeat(n * 2))));
    let width = p.card_width - 2. * px(32.);
    let mut count = 0;
    for scale in [1., 1.25, 1.5] {
        for label in &labels {
            let measure = || {
                paint::Text::new(label, card::BODY_FONT * scale, 0., &paint::white(1.), false)
                    .height(width)
            };
            let (a, b) = (measure(), measure());
            if !a.is_finite()
                || a != b
                || (a == 0. && !label.is_empty())
                || (label.len() >= 1023 && a <= 200.)
            {
                return Err(format!("Unstable or clipped text measurement at {scale}×"));
            }
            count += 2;
        }
    }
    if count != 456 {
        return Err("Incomplete text-height sample".into());
    }
    Ok(())
}

fn summary_labels(display: Display) -> Result<(), String> {
    use coderim_presentation::Size;
    let mut count = 0;
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        for size in [Size::Small, Size::Medium, Size::Large] {
            let state = DesktopState {
                edge,
                size,
                ..DesktopState::sample()
            };
            let p = Layout::on_display(display, &state, true, 0);
            let slot = p.slot(0);
            let center = paint::point(p.ring_center(0, 0.));
            for ko in [true, false] {
                let mut ring = state.rings[0].clone();
                let local = [0, 1, 999, 1_000, 123_456, 999_949, 1_234_567_890, i64::MAX]
                    .into_iter()
                    .map(|n| (Some(n), false, false));
                for (total, stale, partial) in
                    local.chain([(None, true, false), (None, false, true)])
                {
                    ring.card.device_tokens = total;
                    ring.card.stale = stale;
                    ring.card.partial = partial;
                    ring.used_percent = total.is_none().then_some(99.99);
                    let (value, caption) = scene::summary_label(&ring, false, ko);
                    let caption = caption.ok_or("Missing summary caption")?;
                    let mut top = center.y - 22. * p.scale;
                    for (line, area) in scene::summary_lines(center, p.scale, &value, caption) {
                        if area.top() > top + 1e-6
                            || area.y < slot.y
                            || area.x < slot.x
                            || area.right() > slot.right()
                            || area.height <= 0.
                            || line.size().width <= 0.
                        {
                            return Err(format!(
                                "Summary label outside {edge:?} {size:?} ring slot {slot:?}: {area:?}"
                            ));
                        }
                        top = area.y;
                    }
                    count += 1;
                }
            }
        }
    }
    println!(
        "PASS {count} device token and incomplete quota labels inside their ring slots, all sizes and edges in English and Korean"
    );
    Ok(())
}

fn card(p: Layout, windows: usize, groups: usize, flags: usize, n: usize) -> Result<(), String> {
    let mut state = DesktopState {
        ko: true,
        hover: false,
        reduce_motion: true,
        ..DesktopState::sample()
    };
    let mut access = Access::current(&state);
    access.text_scale = [1., 1.25, 1.5][flags % 3];
    let model = &mut state.rings[0].card;
    model.today = (flags & 2 != 0).then(|| match flags {
        3 | 7 => coderim_presentation::count(i64::MAX, false),
        2 => "1,200 · 일부 기록".into(),
        _ => "1,200".into(),
    });
    if flags & 4 == 0 {
        model.account = None;
        model.plan = None;
    }
    model.guidance = (flags & 1 != 0).then(|| "월간 한도 · long status 한글 ".repeat(6));
    model.limits = (0..windows)
        .map(|i| Limit {
            id: format!("w{i}"),
            name: format!("한도 {i}"),
            group: (groups > 0).then(|| format!("그룹 {}", i * groups / windows)),
            used_percent: (i >= n % 5).then_some(60.),
            reading: if i < n % 5 {
                "100회 남음".into()
            } else {
                "60% 사용 · 40% 남음".into()
            },
            ..Default::default()
        })
        .collect();
    model.sessions = (0..n)
        .map(|i| Session {
            id: format!("s{i}"),
            title: format!("세션 {i}"),
            detail: "930 토큰 · 4분 전".into(),
            phase: SessionPhase::Waiting,
            ..Default::default()
        })
        .collect();
    let mut tip = card::Tooltip::new(p, &state, 0, access, 0.);
    if windows == 1 && groups == 0 && flags == 0 && n == 1 {
        state.rings[0].card.sessions[0].detail = "930 토큰 · 5분 전".into();
        let rows = tip.update(p, &state, 0, access, 1., true);
        if rows
            .as_ref()
            .is_none_or(|r| r.len() != 1 || r[0].height > 30.)
        {
            return Err(format!(
                "Elapsed time invalidated more than one row: {rows:?}"
            ));
        }
    }
    let h = tip.content.height;
    let frame = tip.frame(p, 0.).body;
    if !h.is_finite() || h + 1e-6 < frame.height || frame.height > p.card_height + 1e-6 {
        return Err(format!(
            "Invalid card {windows}/{groups}/{flags}/{n}: {frame:?}"
        ));
    }
    for (i, link) in tip.content.links.iter().enumerate() {
        let f = link.frame;
        let overlap = tip.content.links[..i]
            .iter()
            .position(|other| f.intersection(other.frame).is_some());
        if link.label.is_empty()
            || f.x < 0.
            || f.y < 0.
            || f.right() > p.card_width
            || f.top() > h
            || f.width < 20.
            || f.height < 20.
            || overlap.is_some()
        {
            return Err(format!(
                "Invalid card target {i} in {windows}/{groups}/{flags}/{n}: {f:?}, overlap={overlap:?}"
            ));
        }
    }
    tip.scroll_by(h);
    let last = tip.content.links.len() - 1;
    if tip.link_frame(last, p, 0.).is_none() || (tip.scroll + frame.height - h).abs() > 1e-6 {
        return Err("Footer inaccessible after scrolling measured card".into());
    }
    Ok(())
}

pub(in crate::native) fn measurements() -> Result<(), String> {
    let screen = Bounds::new(0., 0., 1512., 982.);
    let p = Layout::on_display(
        Display {
            screen,
            area: screen,
            scale: 2.,
            camera: None,
        },
        &DesktopState::sample(),
        true,
        0,
    );
    autoreleasepool(|_| text_heights(p))?;
    autoreleasepool(|_| summary_labels(p.display))?;
    let mut count = 0;
    for windows in [0, 1, 2, 4, 10] {
        for groups in [0, 1, 2, 5] {
            for flags in 0..8 {
                for n in [0, 1, 4, 11, 12, 13, 27] {
                    autoreleasepool(|_| card(p, windows, groups, flags, n))?;
                    count += 1;
                }
            }
        }
    }
    println!(
        "PASS {count} measured Korean card layouts with reachable footers, separate 20pt action targets and 456 text measurements at 100/125/150%"
    );
    Ok(())
}

fn same_target(n: &Notch, p: Layout, along: f64, depth: f64) -> Result<(), String> {
    let point = paint::point(p.point(along, depth));
    let hit = n
        .surface
        .ivars()
        .borrow()
        .as_ref()
        .ok_or("Missing cursor scene")?
        .hit(point);
    let view = n.surface.hitTest(point);
    let area = view
        .as_ref()
        .and_then(|v| v.downcast_ref::<Button>())
        .and_then(Button::notch_area);
    if hit.area != area || hit.accepts != view.is_some() {
        return Err(format!(
            "Cursor mismatch {:?} {point:?}: {hit:?} / {area:?}",
            p.edge
        ));
    }
    Ok(())
}

pub(in crate::native) fn cursors(mtm: MainThreadMarker) -> Result<(), String> {
    let n = Notch::new(mtm);
    let screen = Bounds::new(0., 0., 1512., 982.);
    let display = Display {
        screen,
        area: screen,
        scale: 2.,
        camera: None,
    };
    let mut state = DesktopState {
        reduce_motion: true,
        ..DesktopState::sample()
    };
    let mut count = 0;
    for edge in [Edge::Right, Edge::Left, Edge::Top, Edge::Bottom] {
        state.edge = edge;
        for flags in 0..64 {
            autoreleasepool(|_| -> Result<(), String> {
                let menu = flags & 4 != 0;
                let expanded = flags & (1 | 2 | 4 | 32) != 0;
                let selected = (flags & 16 != 0 && expanded && !menu).then_some(0);
                let controls = flags & 8 != 0 && expanded;
                let p = Layout::on_display(display, &state, expanded, 0);
                n.panel.setFrame_display(p.frame.into(), false);
                let mut d = Drawing::new(p, &state, 0., Access::current(&state));
                d.interactive = !menu;
                d.update(p, &state, selected, controls, false, 0.);
                n.surface.ivars().replace(Some(d));
                n.sync_targets(&state);
                // The old controller used a stub 80pt cell. Center its
                // nine-point path around the real one instead.
                for (u, v) in [
                    (-10., -10.),
                    (20., 5.),
                    (24., 10.),
                    (24., 18.),
                    (36., 49.),
                    (63., 14.),
                    (8., 15.),
                    (115., 39.),
                    (-10., -10.),
                ] {
                    same_target(&n, p, p.anchor - 40. + u, v)?;
                    count += 1;
                }
                if edge == Edge::Right {
                    let (u, v) = p.orb(p.leading);
                    let account = p.control(p.leading, true).mid();
                    let (a, _) = p.stack(account.0, account.1);
                    let along = if flags & 16 != 0 { a } else { u };
                    same_target(&n, p, along, v)?;
                    count += 1;
                }
                if flags <= 1 {
                    let local = NSPoint::new(1.25, 2.75);
                    let back = n
                        .panel
                        .convertPointFromScreen(n.panel.convertPointToScreen(local));
                    let backing = n
                        .surface
                        .convertRectToBacking(NSRect::new(local, NSSize::new(2.5, 7.25)));
                    if n.panel.isVisible() || back != local || backing.size.width <= 0. {
                        return Err("Hidden panel coordinate round trip".into());
                    }
                    for (u, v, inside) in [(p.anchor, 3., true), (-50., -50., false)] {
                        let hit = n.surface.hitTest(paint::point(p.point(u, v)));
                        if hit.is_some() != inside {
                            return Err("Hosted panel accepted transparent space".into());
                        }
                    }
                }
                Ok(())
            })?;
        }
    }
    println!(
        "PASS {count} cursor and AppKit target comparisons, 8 hidden panel round trips, 16 hosted hits"
    );
    Ok(())
}

#[cfg(debug_assertions)]
fn preview_observers(n: &Notch, state: &DesktopState) -> Result<(), String> {
    use objc2_app_kit::{
        NSScrollView, NSViewBoundsDidChangeNotification,
        NSWindowDidChangeOcclusionStateNotification,
    };
    let mtm = n.panel.mtm();
    let rect = |height| Bounds::new(0., 0., 96., height).into();
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(60.));
    let document = NSView::initWithFrame(NSView::alloc(mtm), rect(180.));
    let preview = Preview::new(mtm, rect(48.), state);
    document.addSubview(&preview);
    scroll.setDocumentView(Some(&document));
    n.surface.addSubview(&scroll);
    let clip = scroll.contentView();
    let center = objc2_foundation::NSNotificationCenter::defaultCenter();
    let verify = |expected| -> Result<(), String> {
        let events = &preview.ivars().visibility_events;
        // SAFETY: Synchronously deliver the two AppKit notifications on the
        // main thread, each with the same sender used at registration.
        let counts = unsafe {
            events.set(0);
            center.postNotificationName_object(
                NSWindowDidChangeOcclusionStateNotification,
                Some(&n.panel),
            );
            let window_events = events.replace(0);
            center.postNotificationName_object(NSViewBoundsDidChangeNotification, Some(&clip));
            (window_events, events.get())
        };
        if counts != (expected, expected) {
            return Err(format!(
                "Preview callbacks {counts:?}, expected {expected} each"
            ));
        }
        Ok(())
    };
    preview.set_motion_stopped(false);
    verify(1)?;
    clip.scrollToPoint(NSPoint::new(0., 120.));
    preview.apply_visibility(true);
    if preview.running() || clip.bounds().origin.y <= preview.frame().size.height {
        return Err("Scrolled-out preview still active".into());
    }
    verify(1)?;
    preview.set_motion_stopped(true);
    verify(0)?;
    preview.set_motion_stopped(false);
    preview.set_motion_stopped(false);
    verify(1)?;
    clip.scrollToPoint(NSPoint::new(0., 0.));
    verify(1)?;
    preview.apply_visibility(true);
    if preview.running() == NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    {
        return Err("Preview did not resume after scrolling back".into());
    }
    scroll.removeFromSuperview();
    verify(0)?;
    if preview.running() {
        return Err("Detached scroll view retained preview display link".into());
    }
    println!("PASS preview observers on scroll, suspension, repeated resume and detach");
    Ok(())
}

pub(in crate::native) fn links(shell: &Shell, state: &DesktopState) -> Result<(), String> {
    let n = &shell.notch;
    #[cfg(debug_assertions)]
    preview_observers(n, state)?;
    let enabled = !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    let before = n.display_link.borrow().clone();
    if before.is_some() != enabled {
        return Err("Missing or unexpected gradient display link".into());
    }
    let preview = Preview::new(n.panel.mtm(), Bounds::new(4., 4., 210., 58.).into(), state);
    n.surface.addSubview(&preview);
    preview.set_motion_stopped(false);
    let exposed = n
        .panel
        .occlusionState()
        .contains(objc2_app_kit::NSWindowOcclusionState::Visible);
    if preview.running() != (exposed && enabled) {
        return Err("Preview did not respect window visibility and system motion".into());
    }
    // The smoke process can be entirely occluded. Also replay an exposure
    // change on the same view, without bringing another window forward.
    preview.apply_visibility(true);
    if preview.running() != enabled {
        return Err("Preview did not start on exposure".into());
    }
    preview.set_motion_stopped(true);
    if preview.running() {
        return Err("Preview survived motion reduction".into());
    }
    preview.set_motion_stopped(false);
    preview.apply_visibility(true);
    preview.removeFromSuperview();
    if preview.running() {
        return Err("Detached preview retained display link".into());
    }

    shell.apply(DesktopState {
        reduce_motion: true,
        ..state.clone()
    });
    if n.display_link.borrow().is_some() || n.animating() {
        return Err("Live display link after motion reduction".into());
    }
    shell.apply(state.clone());
    let after = n.display_link.borrow().clone();
    if enabled && (before == after || after.is_none()) {
        return Err("Did not replace suspended display link".into());
    }
    n.render(state);
    if after != *n.display_link.borrow() {
        return Err("Restarted a live gradient without cause".into());
    }
    n.sleep(false, true);
    if n.display_link.borrow().is_some() {
        return Err("Display link survived sleep".into());
    }
    n.sleep(false, false);
    n.render(state);
    n.hide();
    if n.display_link.borrow().is_some() {
        return Err("Display link survived hide".into());
    }
    println!(
        "PASS display-link ownership on motion reduction, resume, sleep and hide (preview exposed {exposed})"
    );
    Ok(())
}
