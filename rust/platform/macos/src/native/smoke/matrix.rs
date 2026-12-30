use super::*;
use objc2_app_kit::NSScrollerStyle;

fn bounds(shell: &Shell) -> Result<usize, String> {
    let s = &shell.settings;
    let root = s.window.contentView().ok_or("Missing settings root")?;
    root.layoutSubtreeIfNeeded();
    let content = root.bounds().size;
    let page = s.scroll.documentView().ok_or("Missing document")?;
    let size = page.bounds().size;
    let scroll = s.scroll.frame();
    require(
        !s.scroll.hasHorizontalScroller() && size.width <= s.scroll.contentSize().width + 1.,
        "Horizontal overflow",
    )?;
    require(
        scroll.origin.y >= 0.
            && scroll.origin.y + scroll.size.height <= content.height + 0.5
            && scroll.origin.x + scroll.size.width <= content.width + 0.5,
        "Scroll view overlaps window chrome",
    )?;
    require(
        s.window.toolbar().is_some()
            && s.window.contentLayoutRect().size.height + 0.5 >= content.height,
        "Toolbar intrusion",
    )?;
    let mut checked = 0;
    for v in page.subviews().iter().filter(|v| !v.isHidden()) {
        let r = v.frame();
        let right = r.origin.x + r.size.width;
        let end = r.origin.y + r.size.height;
        if r.origin.x < -0.5
            || r.origin.y < -0.5
            || right > size.width + 0.5
            || end > size.height + 0.5
        {
            return Err(format!("View outside content bounds {r:?} in {size:?}"));
        }
        if let Some(text) = v.downcast_ref::<NSTextField>() {
            let need = text.sizeThatFits(NSSize::new(r.size.width, 10000.)).height;
            if need > r.size.height + 1. {
                return Err(format!(
                    "Clipped label {:?}, needs {need} at {r:?}",
                    text.stringValue().to_string()
                ));
            }
            checked += 1;
        }
    }
    require(checked > 0, "Section has no readable labels")?;
    Ok(checked)
}

// Use the same synthetic account for the list, the limits tab and the
// time-aligned token/cost detail. Verify actual AppKit controls after layout.
fn paired_views(shell: &Shell, scene: &str, regular: bool) -> Result<(), String> {
    use super::super::{button::Button, chart::Plot};
    let scroll = &shell.settings.scroll;
    let page = scroll.documentView().ok_or("Missing usage document")?;
    let views = page.subviews();
    let sends = |action: DesktopAction| {
        views
            .iter()
            .filter(|v| v.downcast_ref::<Button>().is_some_and(|b| b.sends(&action)))
            .count()
    };
    let labels = |text: &str| {
        views.iter().any(|v| {
            v.downcast_ref::<NSTextField>()
                .is_some_and(|field| field.stringValue().to_string().contains(text))
        })
    };
    match scene {
        "local-setup-search-ko" => require(
            sends(DesktopAction::SelectProvider("claude".into())) == 1
                && sends(DesktopAction::Connect("claude".into())) == 0,
            "Claude setup search should offer settings without connecting",
        )?,
        "local-recovery-ko" => require(
            sends(DesktopAction::OpenSection(Section::Diagnostics)) >= 1
                && sends(DesktopAction::OpenAccounts("codex".into())) == 0,
            "Interrupted deletion must lead to recovery rather than another provider",
        )?,
        "local-setup-codex-ko"
        | "local-setup-claude-ko"
        | "local-setup-paired-ko"
        | "local-setup-optout-ko" => {
            let id = if scene == "local-setup-claude-ko" {
                "claude"
            } else {
                "codex"
            };
            let paired = scene == "local-setup-paired-ko";
            let detect = scene == "local-setup-claude-ko" || scene == "local-setup-codex-ko";
            require(
                sends(DesktopAction::Command(format!("connect-device/{id}"))) == 1
                    && sends(DesktopAction::Connect(id.into())) == 1
                    && labels("기기 사용량만")
                    && labels("기기 사용량과 계정 한도")
                    && labels("iPhone 공유 대상") == paired
                    && views.iter().any(|v| {
                        v.downcast_ref::<objc2_app_kit::NSSwitch>()
                            .is_some_and(|s| s.state() == isize::from(detect))
                    }),
                &format!(
                    "Missing local-only choice, discovery preference or phone guidance in {scene}"
                ),
            )?;
        }
        "local-empty-ko" => require(
            labels("이 Mac에서 찾은 서비스 없음")
                && sends(DesktopAction::Command("detect-local".into())) == 1
                && sends(DesktopAction::SelectProvider("codex".into())) == 1
                && sends(DesktopAction::SelectProvider("claude".into())) == 1
                && !labels("확인 중")
                && !labels("example.com"),
            "No-login guidance must include one usable Check again button",
        )?,
        "local-general-ko" | "local-search-usage-ko" | "method-general" => {
            use coderim_presentation::widget::{Page, Route};
            for id in ["codex", "claude"] {
                let expected = usize::from(id != "codex" || scene != "local-search-usage-ko");
                require(
                    sends(DesktopAction::OpenAccounts(id.into())) == expected
                        && sends(DesktopAction::OpenWidget(Route {
                            provider: id.into(),
                            page: Page::Overview,
                        })) == expected,
                    "Each detected service must have one Usage button and one Accounts button",
                )?;
            }
            if scene == "method-general" {
                require(
                    labels("API key connection") && !labels("example.invalid"),
                    "An unnamed connection retained a previous account label",
                )?;
            }
        }
        "disabled-general" => require(
            labels("Device usage and account limits off")
                && sends(DesktopAction::OpenAccounts("codex".into())) == 0
                && sends(DesktopAction::SelectProvider("codex".into())) == 1,
            "A disabled local service must point to its settings",
        )?,
        "providers" => {
            for (id, reading) in [("codex", "60%"), ("claude", "35%")] {
                require(
                    sends(DesktopAction::Command(format!("list-mute/{id}"))) == 1
                        && labels(reading),
                    "Missing provider headline or inline mute control",
                )?;
            }
        }
        "limits" => {
            require(
                sends(DesktopAction::OpenAccounts("codex".into())) >= 2 && labels("40% left"),
                "Account shortcut or remaining percentage missing",
            )?;
        }
        "week-coverage-ko" | "week-coverage-en" => {
            let plot = views
                .iter()
                .find_map(|v| v.downcast::<Plot>().ok())
                .ok_or("Missing overview week")?;
            let points = plot.subviews();
            require(points.count() == 7, "Expected seven unfiltered days")?;
            let ko = scene.ends_with("-ko");
            let note = if ko { "일부 기록" } else { "Partial" };
            let legend = if ko {
                "● 일부 집계   — 미확인"
            } else {
                "● Partial   — Unknown"
            };
            let shared = views
                .iter()
                .filter_map(|v| {
                    v.downcast_ref::<NSTextField>()
                        .map(|field| field.stringValue().to_string())
                })
                .filter(|text| text.ends_with(note))
                .collect::<Vec<_>>();
            require(
                labels(legend)
                    && shared.len() == 1
                    && shared[0] != note
                    && views
                        .iter()
                        .filter(|v| {
                            v.downcast_ref::<Button>().is_some_and(|b| {
                                b.accessibilityLabel()
                                    .is_some_and(|s| s.to_string().ends_with(note))
                            })
                        })
                        .count()
                        == 3,
                "Expect one visible history note, an accessible note per metric and a week key",
            )?;
            for (i, expected) in [
                (4, if ko { "0 토큰" } else { "0 tokens" }),
                (
                    5,
                    if ko {
                        "확인된 토큰 없음"
                    } else {
                        "No verified tokens"
                    },
                ),
                (
                    6,
                    if ko {
                        "1,200 토큰 · 일부 기록"
                    } else {
                        "1,200 tokens on this Mac · Partial history"
                    },
                ),
            ] {
                let point = points.objectAtIndex(i);
                require(
                    point.accessibilityLabel().is_some_and(|label| {
                        label.to_string().contains(expected)
                            && point.toolTip().as_ref() == Some(&label)
                    }),
                    "Incorrect overview day accessibility or tooltip",
                )?;
            }
            // Date labels are siblings of the plot. Bring them into the
            // compact screenshot with their corresponding bars.
            let mut region = plot.frame();
            region.size.height += 30.;
            page.scrollRectToVisible(region);
            let visible = scroll.documentVisibleRect();
            require(
                region.origin.y >= visible.origin.y - 1.
                    && region.origin.y + region.size.height
                        <= visible.origin.y + visible.size.height + 1.,
                "Week or adjacent date axis cannot be brought into view",
            )?;
        }
        "today" => {
            let plots: Vec<_> = views
                .iter()
                .filter_map(|v| v.downcast_ref::<Plot>().map(|v| v.frame()))
                .collect();
            require(
                plots.len() == 2
                    && plots[0].origin.x == plots[1].origin.x
                    && plots[0].size.width == plots[1].size.width
                    && labels("1,200"),
                "Paired time axes or exact total missing",
            )?;
            if regular {
                require(
                    plots[1].origin.y + plots[1].size.height + 18. <= scroll.contentSize().height,
                    "Cost plot or time axis below the initial viewport",
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

// Check the model, the visible label and the VoiceOver string together.
// This runs in both languages at the smallest supported content size.
fn partial_interval(shell: &Shell, scene: &str, model: &DesktopState) -> Result<(), String> {
    use super::super::button::Button;
    use coderim_presentation::usage::Item;
    let usage = model.usage.as_ref().ok_or("Missing usage model")?;
    let warnings: Vec<_> = usage
        .sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Warning(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let [message] = warnings.as_slice() else {
        return Err(format!(
            "Expected one range warning in {scene}, got {warnings:?}"
        ));
    };
    let selected = scene.starts_with("partial-day-");
    let key = match (selected, scene.ends_with("-ko")) {
        (true, true) => "이전 누적값",
        (true, false) => "earlier token count",
        (false, _) => "1 MiB",
    };
    require(
        message.contains(key),
        &format!("Wrong warning in {scene}: {message}"),
    )?;
    let page = shell
        .settings
        .scroll
        .documentView()
        .ok_or("Missing usage document")?;
    let views = page.subviews();
    let mut matching = views
        .iter()
        .filter_map(|view| view.downcast::<NSTextField>().ok())
        .filter(|field| field.stringValue().to_string() == *message);
    let field = matching.next().ok_or("Missing visible range warning")?;
    require(
        matching.next().is_none()
            && field
                .accessibilityLabel()
                .is_some_and(|label| label.to_string() == *message),
        "Duplicate range warning or incomplete VoiceOver label",
    )?;
    let clear = DesktopAction::Command("usage/clear-date".into());
    require(
        views
            .iter()
            .filter(|v| v.downcast_ref::<Button>().is_some_and(|b| b.sends(&clear)))
            .count()
            == usize::from(selected),
        "Wrong number of clear-interval actions",
    )?;
    field.scrollRectToVisible(field.bounds());
    require(
        field.visibleRect().size.height + 1. >= field.bounds().size.height,
        "Warning not fully visible",
    )?;
    Ok(())
}

// Time only the main-thread work from the actual menu press through native
// layout. These are not display-link samples or a substitute for screen tests.
fn reopen(
    shell: &Shell,
    frames: &[DesktopState],
    extras: &[(&str, DesktopState)],
) -> Result<(), String> {
    let s = &shell.settings;
    let root = s.window.contentView().ok_or("Settings window missing")?;
    s.window.setContentSize(NSSize::new(980., 680.));
    let mut windows = None;
    let mut reopen = Vec::new();
    let mut navigate = Vec::new();
    let mut update = Vec::new();
    let mut samples = frames.iter().chain(extras.iter().map(|(_, m)| m)).cycle();
    for index in 0..101 {
        autoreleasepool(|_| {
            s.window.close();
            require(!s.window.isVisible(), "Settings did not close")?;
            let start = std::time::Instant::now();
            shell.show_settings();
            root.layoutSubtreeIfNeeded();
            let opened = start.elapsed();
            require(
                s.window.isVisible() && s.window.delegate().is_some(),
                "Settings lost delegate on reopen",
            )?;
            let mut next = samples.next().ok_or("Empty settings fixture")?.clone();
            next.request = None;
            next.status = "CodeRim Preview".into();
            let start = std::time::Instant::now();
            shell.apply(next.clone());
            root.layoutSubtreeIfNeeded();
            let changed = start.elapsed();
            let doc = s.scroll.documentView().ok_or("No settings document")?;
            let top = s.scroll.documentVisibleRect().origin.y;
            next.status = format!("Checked {index}");
            let start = std::time::Instant::now();
            shell.apply(next);
            root.layoutSubtreeIfNeeded();
            let patched = start.elapsed();
            require(
                s.scroll
                    .documentView()
                    .is_some_and(|new| std::ptr::eq(&*new, &*doc))
                    && (s.scroll.documentVisibleRect().origin.y - top).abs() < 0.5,
                "Status update replaced the document or moved scroll",
            )?;
            if index > 0 {
                reopen.push(opened);
                navigate.push(changed);
                update.push(patched);
            }
            let count = shell
                .app
                .windows()
                .iter()
                .filter(|w| std::ptr::eq(&**w, &*s.window))
                .count();
            require(count == 1, "Expected exactly one settings window")?;
            if let Some(first) = windows {
                require(first == count, "Extra settings windows after reopening")?;
            } else {
                windows = Some(count);
            }
            Ok::<_, String>(())
        })?;
    }
    s.window.close();
    for (name, mut times) in [("open", reopen), ("navigate", navigate), ("status", update)] {
        times.sort();
        let ms = |i: usize| times[i].as_secs_f64() * 1000.;
        println!(
            "PASS 100 AppKit {name} cycles p50={:.3}ms p95={:.3}ms max={:.3}ms",
            ms(49),
            ms(94),
            ms(99)
        );
    }
    Ok(())
}

fn exercise(
    shell: &Shell,
    frames: &[DesktopState],
    extras: &[(&str, DesktopState)],
) -> Result<(), String> {
    let s = &shell.settings;
    let mut cases = 0;
    let mut labels = 0;
    let root = s.window.contentView().ok_or("Missing settings root")?;
    let scroller = s.scroll.scrollerStyle();
    for dark in [true, false] {
        // SAFETY: only the two immutable built-in appearance constants.
        let style = unsafe {
            if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        s.window
            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
        for (width, height) in [(464., 380.), (840., 560.), (872., 604.), (980., 680.)] {
            s.scroll.setScrollerStyle(if width == 464. {
                NSScrollerStyle::Legacy
            } else {
                NSScrollerStyle::Overlay
            });
            s.window.setContentSize(NSSize::new(width, height));
            for scale in [1., 1.5] {
                for model in frames {
                    let lang = if model.ko { "ko" } else { "en" };
                    let theme = if dark { "dark" } else { "light" };
                    let id = format!("{:?}-{width}-{lang}-{theme}", model.section);
                    labels += autoreleasepool(|_| {
                        s.render_scaled(model, true, scale);
                        if model.section == Section::Providers {
                            paired_views(shell, "providers", false)?;
                        }
                        let measured = bounds(shell).map_err(|e| format!("{id} @ {scale}: {e}"))?;
                        if (width == 980. || width == 464.) && scale == 1. && (dark != model.ko) {
                            capture(&root, &format!("{id}.png"))?;
                        }
                        Ok::<_, String>(measured)
                    })?;
                    cases += 1;
                }
            }
        }
    }
    require(cases == 192, "Incomplete settings matrix")?;
    println!(
        "PASS {cases} settings layouts, {labels} measured text fields, two appearances and languages, 100% and 150% type"
    );
    // The ordinary settings matrix uses generic service models. Also
    // exercise the actual first-run states in the light appearance.
    let mut light_cases = 0;
    for (width, height) in [(980., 680.), (464., 380.)] {
        s.window.setContentSize(NSSize::new(width, height));
        for (scene, model) in extras.iter().filter(|(label, _)| {
            matches!(
                *label,
                "local-empty-ko"
                    | "local-setup-codex-ko"
                    | "local-setup-claude-ko"
                    | "local-setup-paired-ko"
                    | "local-setup-optout-ko"
                    | "local-general-ko"
                    | "local-overview-ko"
                    | "local-codex-ko"
                    | "local-providers-ko"
                    | "local-search-usage-ko"
                    | "local-diagnostics-ko"
                    | "local-diagnostics-open-ko"
                    | "local-save-retry-ko"
                    | "method-general"
                    | "disabled-general"
            )
        }) {
            for scale in [1., 1.5] {
                autoreleasepool(|_| {
                    s.render_scaled(model, true, scale);
                    paired_views(shell, scene, false)?;
                    bounds(shell).map_err(|e| format!("light {scene} {width} @ {scale}: {e}"))?;
                    if width == 980. && scale == 1. || width == 464. && scale == 1.5 {
                        capture(&root, &format!("light-{scene}-{width}.png"))?;
                    }
                    Ok::<(), String>(())
                })?;
                light_cases += 1;
            }
        }
    }
    require(
        light_cases == 60,
        "Incomplete automatic discovery appearance coverage",
    )?;
    println!("PASS {light_cases} first-run and login layouts in light appearance");
    s.scroll.setScrollerStyle(scroller);
    // SAFETY: use the built-in dark appearance for direct comparisons.
    s.window.setAppearance(
        NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref(),
    );
    for (width, height) in [(980., 680.), (464., 380.)] {
        s.window.setContentSize(NSSize::new(width, height));
        for (label, model) in extras {
            autoreleasepool(|_| {
                for scale in [1.5, 1.] {
                    s.render_scaled(model, true, scale);
                    paired_views(shell, label, width == 980. && scale == 1.)?;
                    bounds(shell).map_err(|e| format!("{label} {width} @ {scale}: {e}"))?;
                    if label.starts_with("partial-") {
                        partial_interval(shell, label, model)?;
                        if width == 464. && scale == 1.5 {
                            capture(&root, &format!("large-{label}-{width}.png"))?;
                        }
                    }
                }
                capture(&root, &format!("{label}-{width}.png"))
            })?;
        }
    }
    println!(
        "PASS {} additional provider, navigation and analytics layouts",
        extras.len() * 4
    );
    outer(shell, extras)?;
    reopen(shell, frames, extras)
}
pub fn verify_layout(
    frames: &[DesktopState],
    extras: &[(&str, DesktopState)],
    initial: DesktopState,
    update: impl FnMut(DesktopAction) -> Result<DesktopState, String>,
) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("Layout inspection requires the main thread")?;
    autoreleasepool(|_| {
        let (tx, rx) = mpsc::channel();
        let shell = Shell::install(mtm, DesktopState::default(), tx, true)?;
        shell.app.finishLaunching();
        shell.start();
        require(shell.settings.get().is_none(), "Startup loaded settings")?;
        shell.apply(frames[0].clone());
        require(
            shell.settings.get().is_none(),
            "Background refresh loaded settings",
        )?;
        let start = std::time::Instant::now();
        shell.show_settings();
        let elapsed = start.elapsed();
        require(
            shell.settings.window.isVisible() && shell.settings.scroll.documentView().is_some(),
            "First menu action did not create settings",
        )?;
        println!(
            "PASS deferred settings, first AppKit open {:.3}ms",
            elapsed.as_secs_f64() * 1000.
        );
        // performClick can flush implicit Core Animation transactions.
        // Capture the hidden window before the toolbar field switches to layer compositing.
        objc2_quartz_core::CATransaction::begin();
        let result = settings_paths::first_launch(&shell, &rx, initial, update)
            .and_then(|()| exercise(&shell, frames, extras));
        objc2_quartz_core::CATransaction::commit();
        shell.shutdown();
        result
    })
}

// The reference dimensions are outer window frames. This is independent of
// the legacy content-size matrix above, including its 464×380 compact case.
fn outer(shell: &Shell, extras: &[(&str, DesktopState)]) -> Result<(), String> {
    use crate::native::button::Button;
    use objc2_app_kit::NSPopUpButton;
    let s = &shell.settings;
    let root = s.window.contentView().ok_or("No window content")?;
    // First-use windows exercise the toolbar and sidebar together with the
    // real account, search and device-only controls. Content-size tests alone
    // cannot catch an inaccessible search field or compact toolbar overflow.
    let dashboard = [
        "overview", "today", "limits", "controls", "projects", "sessions", "seven",
    ];
    let local = [
        "local-empty-ko",
        "local-setup-codex-ko",
        "local-setup-claude-ko",
        "local-setup-paired-ko",
        "local-setup-optout-ko",
        "local-setup-search-ko",
        "local-recovery-ko",
        "local-general-ko",
        "local-overview-ko",
        "local-search-usage-ko",
        "local-providers-ko",
        "local-codex-ko",
        "local-notch-ko",
        "local-diagnostics-ko",
        "local-diagnostics-both-ko",
        "local-save-retry-ko",
        "local-about-ko",
    ];
    let cases = [
        (980., 680., 1., false),
        (840., 560., 1., false),
        (980., 680., 1.25, false),
        (667., 560., 1., false),
        (668., 560., 1., false),
        (980., 680., 1., true),
    ];
    let mut checks = 0;
    for (width, requested_height, scale, light) in cases {
        // SAFETY: use only the immutable built-in AppKit appearances.
        let style = unsafe {
            if light {
                NSAppearanceNameAqua
            } else {
                NSAppearanceNameDarkAqua
            }
        };
        s.window
            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
        // A 768pt desktop can leave only 674pt between the menu bar and Dock.
        // Request the reference frame, then exercise the same screen fitting
        // as the settings window. Keep checking the entire visible viewport.
        let screen = s.window.screen().ok_or("No settings screen")?;
        let height = screen.visibleFrame().size.height.min(requested_height);
        let mut frame = s.window.frame();
        frame.size = NSSize::new(width, requested_height);
        s.window.setFrame_display(frame, false);
        crate::native::settings::constrain(&s.window);
        let check_scene = |scene: &&str| -> Result<(), String> {
            let model = &extras
                .iter()
                .find(|(name, _)| name == scene)
                .ok_or_else(|| format!("Missing outer window state {scene}"))?
                .1;
            s.render_scaled(model, true, scale);
            // SAFETY: This retained test window owns the titlebar and content.
            let frame = unsafe { root.superview() }.ok_or("No titlebar host")?;
            // The content subtree alone can retain the previous toolbar title
            // width after a change from e.g. Codex to Claude Code.
            s.window.layoutIfNeeded();
            s.window.displayIfNeeded();
            frame.layoutSubtreeIfNeeded();
            bounds(shell).map_err(|e| format!("outer {scene} {width} @{scale}: {e}"))?;
            let size = s.scroll.contentSize();
            let expected = if width == 667. { 54. } else { 216. };
            require(
                (s.window.frame().size.width - width).abs() < 1.
                    && (s.window.frame().size.height - height).abs() < 1.
                    && (s.scroll.frame().size.height - s.window.contentLayoutRect().size.height)
                        .abs()
                        < 1.
                    && (scale != 1. || (s.scroll.frame().origin.x - expected).abs() < 0.5),
                &format!(
                    "Incorrect outer size or sidebar on {width}×{height} @{scale}, actual {:?}, viewport {:?}",
                    s.window.frame(),
                    s.scroll.frame()
                ),
            )?;
            if model.can_search() {
                let r = s.search.convertRect_toView(s.search.bounds(), None);
                require(
                    s.search.window().as_ref() == Some(&s.window)
                        && !s.search.isHiddenOrHasHiddenAncestor()
                        && r.origin.x >= 0.
                        && r.origin.x + r.size.width <= width + 0.5
                        && r.origin.y >= s.window.contentLayoutRect().size.height - 0.5,
                    &format!("Toolbar input outside title area, {scene} {width} @{scale} {r:?}"),
                )?;
            }
            let doc = s.scroll.documentView().ok_or("No document")?;
            let views = doc.subviews();
            let visible =
                |v: &NSView| v.frame().origin.y + v.frame().size.height <= size.height + 0.5;
            let action = |action: DesktopAction| {
                views
                    .iter()
                    .filter_map(|v| v.downcast::<Button>().ok())
                    .any(|b| b.sends(&action) && visible(&b))
            };
            let text = |value: &str| {
                views
                    .iter()
                    .filter_map(|v| v.downcast::<NSTextField>().ok())
                    .any(|t| t.stringValue().to_string().contains(value) && visible(&t))
            };
            if scale == 1.
                && (width >= 840.
                    || matches!(
                        *scene,
                        "local-general-ko" | "local-search-usage-ko" | "local-codex-ko"
                    ))
            {
                let appearance = if light { "light-" } else { "" };
                capture(&frame, &format!("outer-{appearance}{scene}-{width}.png"))?;
            }
            if local.contains(scene) {
                paired_views(shell, scene, false)?;
            }
            if scale == 1. && width >= 840. {
                match *scene {
                    "local-empty-ko" => require(
                        action(DesktopAction::Command("detect-local".into())),
                        "Check again is not visible on first launch",
                    )?,
                    "local-setup-codex-ko" | "local-setup-claude-ko" | "local-setup-paired-ko" => {
                        let id = if *scene == "local-setup-claude-ko" {
                            "claude"
                        } else {
                            "codex"
                        };
                        require(
                            action(DesktopAction::Command(format!("connect-device/{id}")))
                                && action(DesktopAction::Connect(id.into())),
                            &format!("Setup choices for {id} not both visible at {width}"),
                        )?;
                    }
                    "local-general-ko" | "local-search-usage-ko" => {
                        use coderim_presentation::widget::{Page, Route};
                        for id in ["codex", "claude"] {
                            if id == "codex" && *scene == "local-search-usage-ko" {
                                continue;
                            }
                            require(
                                action(DesktopAction::OpenAccounts(id.into()))
                                    && action(DesktopAction::OpenWidget(Route {
                                        provider: id.into(),
                                        page: Page::Overview,
                                    })),
                                &format!("Missing initial {id} actions in {scene} at {width}"),
                            )?;
                        }
                    }
                    "local-codex-ko" => require(
                        action(DesktopAction::OpenAccounts("codex".into()))
                            && text("계정 한도 조회"),
                        "Local service settings must show Accounts and the limit preference",
                    )?,
                    "today" => paired_views(shell, scene, true)?,
                    "overview" => {
                        require(
                            ["projects", "sessions", "usage"].iter().all(|id| {
                                action(DesktopAction::Command(format!("usage/open/{id}")))
                            }),
                            "Overview navigation below the fold",
                        )?;
                        let popup = views
                            .iter()
                            .find_map(|v| v.downcast::<NSPopUpButton>().ok())
                            .ok_or("Missing provider selector")?;
                        require(
                            popup.frame().size == NSSize::new(142., 34.),
                            &format!("Default selector frame {:?}", popup.frame()),
                        )?;
                    }
                    "projects" | "sessions" => {
                        require(
                            text("2,100")
                                && text("Orion")
                                && text("Pegasus")
                                && text("900")
                                && text("1.2K"),
                            &format!(
                                "Both synthetic records are not visible on {scene} at {width}"
                            ),
                        )?;
                    }
                    "seven" => require(text("1,200"), "7-day total differs")?,
                    "limits" => require(
                        action(DesktopAction::Command("usage/all-limits".into()))
                            && action(DesktopAction::SelectProvider("codex".into())),
                        "Limits navigation below the fold",
                    )?,
                    "controls" => require(
                        action(DesktopAction::SetSize(Size::Small))
                            && action(DesktopAction::SetEdge(coderim_presentation::Edge::Top))
                            && text(model.sample_title())
                            && views.iter().any(|v| {
                                v.downcast_ref::<crate::native::notch::Preview>().is_some()
                                    && visible(&v)
                            }),
                        "Notch position, size or preview below fold",
                    )?,
                    _ => {}
                }
            }
            if *scene == "overview" {
                println!(
                    "PASS outer {width}x{height} @{scale}, viewport {:.0}x{:.0}pt",
                    size.width, size.height
                );
            }
            Ok(())
        };
        for scene in local.iter().chain(dashboard.iter().filter(|_| !light)) {
            autoreleasepool(|_| check_scene(scene))?;
            checks += 1;
        }
    }
    require(
        checks == cases.len() * local.len() + (cases.len() - 1) * dashboard.len(),
        "Missing outer frame cases",
    )?;
    println!(
        "PASS {checks} AppKit outer frames, 667/668 switch, first use, local search, service settings, projects, sessions, 7 days, paired plots, limits and notch preview"
    );
    Ok(())
}
