//! Keep the reference independent of production constants. These are the
//! unscaled measurements in NotchLayout.swift and the visibleCapacity and
//! endSpread calculations in NotchViewModel.swift. The 17 pt line height
//! belongs to the Swift fixture, not the system font of the test runner.
use super::*;

fn swift(vertical: bool, camera: bool, scale: f64, extent: usize, n: usize) -> (usize, f64) {
    const PX: f64 = 44. / 117.;
    let cell = if vertical { 44. + 26.9 * PX + 17. } else { 44. };
    let flare = if camera { 28. } else { 103. };
    let end = (if vertical { 200. } else { 600. * PX }) + 2. * 49.5 * PX;
    // Both control pairs are shorter than these two tooltip reservations.
    let slack = end.max(600. * PX * scale);
    for count in (1..=n).rev() {
        let drawn =
            (2. * flare + 69.5 + 50.1 + 83.5 * (count - 1) as f64) * PX + count as f64 * cell;
        let length = if camera {
            drawn.max(216. + 2. * 78.8 * PX)
        } else {
            drawn
        } * scale;
        if length + slack <= extent as f64 || count == 1 {
            return (count, length);
        }
    }
    unreachable!("Input includes at least one provider")
}

fn camera_clear(p: Layout, camera: (f64, f64)) {
    let (width, inset) = camera;
    assert_eq!(p.folded, camera);
    assert!(!p.arc_handle && p.length >= width);
    let below = |r: Bounds| {
        assert!(
            r.top() <= p.frame.height - inset + 1e-7,
            "Control intersects camera: {r:?}"
        )
    };
    below(p.handle());
    for leading in [false, true] {
        below(p.control(leading, false));
        below(p.control(leading, true));
    }
    for i in 0..p.count {
        below(p.ring_band(i));
        // The ring translates only toward the bezel. Its label stays below
        // the glyph even at maximum travel and maximum press size.
        for shift in [0., px(28.) * p.scale] {
            let (_, y) = p.ring_center(i, shift);
            let top = y + 22. * p.scale;
            let label_top = y - (22. + LABEL_GAP) * p.scale;
            assert!(top <= p.frame.height - inset && label_top < top);
            assert!(label_top - LABEL * p.scale >= p.frame.height - p.depth - 1e-7);
        }
    }
}

#[test]
fn reference_viewports_and_camera_clearance() {
    // The standalone Rust workspace has the complete oracle above. In
    // repository builds also cross-check every historical CSV row.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../Documentation/RustRewrite/migration-full-rust-review/notch.csv");
    let mut rows = std::collections::BTreeMap::new();
    if path.try_exists().unwrap() {
        for line in std::fs::read_to_string(path).unwrap().lines().skip(1) {
            let columns = line.split(',').collect::<Vec<_>>();
            assert_eq!(columns.len(), 10);
            let key = columns[..5].join(",");
            let values = (
                columns[5].parse::<usize>().unwrap(),
                columns[7].parse::<f64>().unwrap(),
                columns[8].parse::<f64>().unwrap(),
            );
            assert!(rows.insert(key, values).is_none());
        }
        assert_eq!(rows.len(), 1470);
    }
    let historical = rows.len();
    let (mut cases, mut differences, mut matched) = (0, 0, 0);
    for (edge, camera) in [
        (Edge::Left, false),
        (Edge::Right, false),
        (Edge::Bottom, false),
        (Edge::Top, false),
        (Edge::Top, true),
    ] {
        let vertical = matches!(edge, Edge::Left | Edge::Right);
        for (size, scale) in SIZES {
            for extent in [
                720, 768, 800, 900, 982, 1024, 1080, 1200, 1280, 1440, 1512, 1728, 1920, 2560,
            ] {
                let screen = if vertical {
                    Bounds::new(0., 0., 1440., extent as f64)
                } else {
                    Bounds::new(0., 0., extent as f64, 900.)
                };
                let display = Display {
                    screen,
                    area: screen,
                    scale: 2.,
                    camera: camera.then_some((216., 38.)),
                };
                for n in [1, 2, 3, 4, 5, 10, 70] {
                    let state = DesktopState {
                        edge,
                        size,
                        rings: vec![Ring::default(); n],
                        folded_arcs: true,
                        ..Default::default()
                    };
                    let p = Layout::on_display(display, &state, true, 0);
                    let (capacity, length) = swift(vertical, camera, scale, extent, n);
                    let key = format!(
                        "{edge:?},{},{},{extent},{n}",
                        (100. * scale) as u8,
                        u8::from(camera)
                    )
                    .to_lowercase();
                    assert_eq!(p.capacity, capacity, "capacity {key}");
                    if historical > 0 {
                        let (old, reference, preview) = rows.remove(&key).unwrap();
                        assert_eq!(old, capacity, "reference capacity {key}");
                        assert!((reference - length).abs() < 1e-6, "Swift reference {key}");
                        assert!((p.length - preview).abs() < 1e-6, "Rust reference {key}");
                    }
                    let exception = camera && n <= 3 && size != Size::Medium;
                    assert_eq!((length - p.length).abs() > 0.01, exception, "length {key}");
                    if let Some(hardware) = display.camera {
                        camera_clear(p, hardware);
                        let smaller = (200., 32.);
                        camera_clear(
                            Layout::on_display(
                                Display {
                                    camera: Some(smaller),
                                    ..display
                                },
                                &state,
                                true,
                                0,
                            ),
                            smaller,
                        );
                    } else {
                        let pad = if vertical { 69.5 } else { 59.8 };
                        let start =
                            p.anchor - length / 2. + ((103. + pad) * 44. / 117. + 22.) * scale;
                        let pitch = (44.
                            + 83.5 * 44. / 117.
                            + if vertical {
                                26.9 * 44. / 117. + 17.
                            } else {
                                0.
                            })
                            * scale;
                        for i in 0..capacity {
                            assert!((p.ring_along(i) - start - i as f64 * pitch).abs() < 1e-6);
                        }
                    }
                    cases += 1;
                    differences += usize::from(exception);
                    matched += usize::from(!exception);
                }
            }
        }
    }
    assert!(rows.is_empty());
    assert_eq!((cases, matched, differences), (1470, 1386, 84));
    println!(
        "PASS {cases} capacities, {matched} lengths, {differences} camera exceptions, {historical} archived rows"
    );
}

// The native renderer derives panel extents from its providers. Exercise the
// original multi-screen origins and offsets with real provider counts.
#[test]
fn window_frames_and_clipped_controls_on_fractional_and_disjoint_displays() {
    let screens = [
        (
            Bounds::new(0., 0., 1512., 982.),
            Bounds::new(0., 72., 1512., 873.),
        ),
        (
            Bounds::new(-1920., -320., 1920., 1080.),
            Bounds::new(-1849., -320., 1849., 1056.),
        ),
        (
            Bounds::new(-24.5, 982.25, 1024.5, 768.75),
            Bounds::new(-24.5, 982.25, 974.25, 744.25),
        ),
        (
            Bounds::new(1512., -1200., 1920., 1200.),
            Bounds::new(1512., -1200., 1920., 1200.),
        ),
        (
            Bounds::new(-50., 50., 2., 1.),
            Bounds::new(-50., 50., 2., 1.),
        ),
    ];
    let mut frames = 0;
    let mut shapes = 0;
    let mut points = 0;
    for edge in EDGES {
        for (screen, usable) in screens {
            for n in [0, 1, 2, 5, 70] {
                let mut state = DesktopState {
                    edge,
                    rings: vec![Ring::default(); n],
                    ..Default::default()
                };
                for delta in [-2000., -0.5, 0., 0.5, 4000.] {
                    state.macos_offset_points = Some(delta);
                    for area in [screen, usable] {
                        let p = Layout::on_display(
                            Display {
                                screen,
                                area,
                                camera: None,
                                scale: 2.,
                            },
                            &state,
                            true,
                            0,
                        );
                        contains(area, p.frame);
                        assert!(p.frame.width > 0. && p.frame.height > 0. && p.anchor.is_finite());
                        let (x, y) = p.point(p.anchor, 0.);
                        let (u, v) = p.stack(x, y);
                        assert!((u - p.anchor).abs() + v.abs() < 1e-6);
                        frames += 1;
                    }
                }
            }
        }
        for scale in [0.5, 1., 1.25, 1.5, 2., 3.] {
            for n in [0, 1, 2, 5] {
                let state = DesktopState {
                    edge,
                    rings: vec![Ring::default(); n],
                    ..Default::default()
                };
                let mut p = Layout::on_display(screen(scale), &state, true, 0);
                // The pointer hit function supports intermediate display scales,
                // including ones outside the three selectable artwork sizes.
                p.scale = scale;
                for opened in [0., 1.] {
                    let shape = p.shape(opened);
                    assert!(shape.contains(p.anchor, shape.depth / 2.));
                    assert!(!shape.contains(p.anchor, shape.depth + 0.001));
                    shapes += 1;
                }
                let (x, y) = p.control(p.leading, false).mid();
                let (x2, y2) = p.control(p.leading, true).mid();
                let radius = (HOT + px(18.)) * scale / 2.;
                for point in [
                    None,
                    Some((0., 0.)),
                    Some((x, y)),
                    Some((x2, y2)),
                    Some(((x + x2) / 2., (y + y2) / 2.)),
                    Some((x + radius - 1e-5, y)),
                    Some((x + radius + 1e-5, y)),
                    Some((-10.5, 800.)),
                ] {
                    let found = point.is_some_and(|(u, v)| p.over_orb(u, v));
                    assert_eq!(
                        found,
                        point.is_some_and(|(u, v)| (u - x).hypot(v - y) <= radius)
                    );
                    points += 1;
                }
            }
        }
    }
    assert_eq!((frames, shapes, points), (1000, 192, 768));
}
