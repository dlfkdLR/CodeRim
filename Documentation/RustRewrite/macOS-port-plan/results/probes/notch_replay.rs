// Inject into native/notch.rs only in a private, temporary build.
pub fn run_probe() {
    use coderim_presentation::Size;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{NSApplication, NSBitmapImageFileType};
    let root = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let input = std::fs::read_to_string(root.join("sw.txt")).unwrap();
    let mtm = MainThreadMarker::new().unwrap();
    let _app = NSApplication::sharedApplication(mtm);
    for series in input
        .lines()
        .collect::<Vec<_>>()
        .chunk_by(|a, b| a.split(' ').next() == b.split(' ').next())
    {
        autoreleasepool(|_| {
            let first = series[0].split_whitespace().collect::<Vec<_>>();
            let edge = match first[1] {
                "right" => Edge::Right,
                "left" => Edge::Left,
                "top" => Edge::Top,
                "bottom" => Edge::Bottom,
                _ => panic!(),
            };
            let size = match first[2] {
                "medium" => Size::Medium,
                "small" => Size::Small,
                "large" => Size::Large,
                _ => panic!(),
            };
            let count: usize = first[3].parse().unwrap();
            let camera = (first[4] == "1").then_some((200., 32.));
            let screen = Bounds::new(0., 0., 1512., 982.);
            let display = Display {
                screen,
                area: screen,
                scale: 2.,
                camera,
            };
            let mut model = DesktopState {
                edge,
                size,
                ..DesktopState::sample()
            };
            model.rings[0].card.limits[0].reset = None;
            model.rings[0].color = model.accent.rgb();
            for i in 1..count {
                let mut r = model.rings[0].clone();
                r.id = ["codex", "claude", "cursor"][i].into();
                r.label = ["Codex", "Claude", "Cursor"][i].into();
                r.card.refresh = Some(coderim_presentation::DesktopAction::Command(format!(
                    "ring-refresh/{}/{}", r.id, r.card.scope
                )));
                r.used_percent = Some([60., 20., 80.][i]);
                r.card.limits[0].used_percent = r.used_percent;
                r.card.limits[0].reading = format!("{}% used", r.used_percent.unwrap());
                model.rings.push(r);
            }
            let notch = Notch::new(mtm);
            let mut p = Layout::on_display(display, &model, false, 0);
            notch.panel.setFrame_display(p.frame.into(), false);
            let mut scene = Drawing::new(p, &model, 0.);
            scene.update(p, &model, None, false, false, 0.);
            assert!(!scene.access.reduce);
            notch.surface.ivars().replace(Some(scene));
            let mut trigger = 0.;
            let mut stage = "";
            let mut selected = None;
            let mut controls = false;
            for line in series {
                let f = line.split_whitespace().collect::<Vec<_>>();
                if stage != f[5] {
                    stage = f[5];
                    trigger += f[7].parse::<f64>().unwrap() / 1000.;
                    match stage {
                        "initial" | "menu-pin" | "folded" => {}
                        "entered" | "always-outranks-peek" => p.open = true,
                        "unpin-fold" => p.open = false,
                        "open" | "reopen" => p.open = true,
                        "close" | "shut" => p.open = false,
                        "first" => selected = Some(0),
                        "second" => selected = Some(1),
                        "third" => selected = Some(2),
                        "dismiss" => selected = None,
                        "hot" => controls = true,
                        "cold" => controls = false,
                        "spin" => model.rings[0].card.refreshing = true,
                        "release" => model.rings[0].card.refreshing = false,
                        "read" => model.rings[0].used_percent = Some(90.),
                        "clear" => model.rings[0].used_percent = Some(0.),
                        _ => panic!(),
                    }
                    notch
                        .surface
                        .ivars()
                        .borrow_mut()
                        .as_mut()
                        .unwrap()
                        .update(p, &model, selected, controls, false, trigger);
                    notch.sync_targets(&model);
                }
                let t = trigger + f[9].parse::<f64>().unwrap() / 1000.;
                notch.present_frame(t);
                autoreleasepool(|_| {
                    let view = &notch.surface;
                    view.layoutSubtreeIfNeeded();
                    let bounds = view.bounds();
                    let bitmap = view.bitmapImageRepForCachingDisplayInRect(bounds).unwrap();
                    view.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
                    let data = unsafe {
                        bitmap.representationUsingType_properties(
                            NSBitmapImageFileType::PNG,
                            &NSDictionary::new(),
                        )
                    }
                    .unwrap();
                    std::fs::write(
                        root.join("rs")
                            .join(format!("{}-{stage}-{}.png", f[0], f[6])),
                        data.to_vec(),
                    )
                    .unwrap();
                    assert!(!notch.panel.isVisible());
                    let st = view.ivars().borrow();
                    let d = st.as_ref().unwrap();
                    let (amt, spin, press) = scene::values(d);
                    let reading = crate::layout::percent_text(&d.cells[0].ring, d.remaining);
                    let mut centers = String::new();
                    for r in &d.frame.rings {
                        let ax = view
                            .hitTest(NSPoint::new(r.center.0, r.center.1))
                            .and_then(|v| v.accessibilityIdentifier())
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        centers.push(match ax.as_str() {
                            "notch.ring.codex" => '1',
                            "notch.ring.claude" => '2',
                            "notch.ring.cursor" => '3',
                            _ => '-',
                        });
                    }
                    let handle = p.handle();
                    let shape = d.frame.shape;
                    let mut hits = String::new();
                    for i in 0..count {
                        let probe = p.ring_center(i, 0.);
                        let ax = view
                            .hitTest(NSPoint::new(probe.0, probe.1))
                            .and_then(|v| v.accessibilityIdentifier())
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        hits.push(match ax.as_str() {
                            "notch.ring.codex" => '1',
                            "notch.ring.claude" => '2',
                            "notch.ring.cursor" => '3',
                            _ => '-',
                        });
                    }
                    let targets = (0..count)
                        .map(|i| {
                            if d.frame.rings[i].bounds.is_some() {
                                '1'
                            } else {
                                '0'
                            }
                        })
                        .collect::<String>();
                    let (along, depth) = if p.vertical() {
                        (handle.height, handle.width)
                    } else {
                        (handle.width, handle.height)
                    };
                    println!(
                        "{} {stage} {} {} {} {} {} {} {} {} {} {} {} {} {} {targets} {hits} {} {} {} {} {} {} {} {reading} {centers}",
                        f[0],
                        f[6],
                        p.frame.width,
                        p.frame.height,
                        p.anchor,
                        p.ring_along(0),
                        p.spacing,
                        along,
                        depth,
                        shape.length,
                        shape.depth,
                        d.fold.value(t),
                        d.orb.unit(t),
                        d.account.unit(t),
                        amt,
                        spin,
                        press,
                        d.frames(),
                        bitmap.pixelsWide(),
                        bitmap.pixelsHigh(),
                        notch.panel.isVisible()
                    );
                });
            }
        });
    }
}
