use super::*;
#[test]
fn usage_note_keeps_distinct_counts_and_describes_missing_limits_without_a_unit() {
    let mut ring = DesktopState::sample().rings.remove(0);
    assert_eq!(
        reading_note(&ring, true, false),
        "1,200 tokens · Reset 14:00"
    );
    ring.detail = "40% left".into();
    assert_eq!(reading_note(&ring, true, false), "Test · Reset 14:00");
    assert_eq!(ring_text(&ring, true, false).matches("40%").count(), 1);
    ring.detail = "60% 사용 · 1,200 토큰".into();
    assert_eq!(
        reading_note(&ring, false, true),
        "1,200 토큰 · 초기화 14:00"
    );
    ring.used_percent = None;
    ring.detail = "75 credits left".into();
    assert_eq!(
        reading_note(&ring, true, false),
        "75 credits left · Reset 14:00"
    );
    ring.detail = "—".into();
    ring.state = "Sign in".into();
    for (ko, fragment, expected) in [
        (false, "in progress…", "Reset in progress…"),
        (true, "진행 중…", "초기화 진행 중…"),
    ] {
        ring.reset = Some(fragment.into());
        assert!(reading_note(&ring, true, ko).ends_with(expected));
        assert_eq!(ring_text(&ring, true, ko).matches(expected).count(), 1);
    }
    ring.reset = None;
    assert_eq!(reading_note(&ring, true, false), "Sign in");
}

#[test]
fn usage_color_boundaries_do_not_change_fixed_or_gradient_preferences() {
    let mut ring = Ring {
        color: [12, 89, 200],
        ..Ring::default()
    };
    let normal = ring.color;
    for (used, expected) in [
        (49.99, normal),
        (50., [242, 255, 0]),
        (70., [255, 63, 0]),
        (126., [255, 63, 0]),
    ] {
        ring.used_percent = Some(used);
        assert_eq!(style_color(RingStyle::Usage, &ring), expected);
        assert_eq!(style_color(RingStyle::Fixed, &ring), normal);
        assert_eq!(style_color(RingStyle::Gradient, &ring), normal);
    }
}

#[test]
fn values_and_accessibility_distinguish_unknown_overage_and_zero() {
    let mut ring = Ring {
        label: "Codex".into(),
        state: "Ready".into(),
        ..Ring::default()
    };
    for invalid in [None, Some(-1.), Some(f64::NAN), Some(f64::INFINITY)] {
        ring.used_percent = invalid;
        assert_eq!(percent_text(&ring, false), "—");
        assert!(!ring_text(&ring, true, true).contains('%'));
    }
    ring.used_percent = Some(120.);
    assert_eq!(percent_text(&ring, false), "120%");
    assert_eq!(percent_text(&ring, true), "0%");
    assert!(ring_text(&ring, false, true).contains("120% 사용"));
    ring.used_percent = Some(0.);
    assert_eq!(percent_text(&ring, true), "100%");
}

fn screen(scale: f64) -> Display {
    Display {
        screen: Bounds::new(-1440., -125., 1440., 900.),
        area: Bounds::new(-1398., -65., 1398., 810.),
        camera: None,
        scale,
    }
}
fn contains(outer: Bounds, inner: Bounds) {
    let area = outer.inset(-0.001, -0.001);
    assert!(
        area.contains(inner.x, inner.y) && area.contains(inner.right(), inner.top()),
        "{outer:?} did not contain {inner:?}"
    );
}
const EDGES: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
const SIZES: [(Size, f64); 3] = [(Size::Small, 0.8), (Size::Medium, 1.), (Size::Large, 1.25)];

#[test]
fn four_edges_three_sizes_have_a_stationary_bezel_anchor_and_correct_rotation() {
    for edge in EDGES {
        for (size, factor) in SIZES {
            for scale in [1., 2.] {
                let display = screen(scale);
                let model = DesktopState {
                    edge,
                    size,
                    ..DesktopState::sample()
                };
                let closed = Layout::on_display(display, &model, false, 0);
                let open = Layout::on_display(display, &model, true, 0);
                assert!(!closed.open && open.open);
                assert_eq!(closed.frame, open.frame);
                assert_eq!(open.scale, factor);
                contains(display.area, open.frame);
                let (x, y) = open.point(open.anchor, 0.);
                let actual = if open.vertical() {
                    y + open.frame.y
                } else {
                    x + open.frame.x
                };
                let center = if open.vertical() {
                    display.screen.mid().1
                } else {
                    display.screen.mid().0
                };
                assert!((actual - center).abs() <= 0.5 / scale);
                assert_eq!(open.stack(x, y), (open.anchor, 0.));
                let (rx, ry) = open.ring_center(0, 0.);
                assert!(open.slot(0).contains(rx, ry));
                assert_eq!(closed.folded, (px(210.) * factor, px(26.) * factor));
                for phase in [0., 0.1, 0.4, 0.9, 1., 1.02] {
                    let shape = open.shape(phase);
                    assert!((shape.start + shape.length / 2. - open.anchor).abs() < 1e-5);
                    assert!(shape.contains(open.anchor, shape.depth));
                    assert!(!shape.contains(shape.start + 0.001, shape.depth));
                    assert!(!shape.contains(open.anchor, shape.depth + 0.1));
                    assert!(shape.curl + shape.corner <= shape.depth + 1e-5);
                }
                let always = DesktopState {
                    hover: false,
                    ..model
                };
                assert_eq!(Layout::on_display(display, &always, false, 0), open);
            }
        }
    }
}

#[test]
fn option_drag_uses_points_and_clamps_the_active_controls_and_card() {
    for edge in EDGES {
        for controls in [Controls::Automatic, Controls::Leading, Controls::Trailing] {
            for (size, _) in SIZES {
                let model = DesktopState {
                    edge,
                    size,
                    controls,
                    ..DesktopState::sample()
                };
                let display = screen(2.);
                let mut p = Layout::on_display(display, &model, true, 0);
                let local = Bounds::new(0., 0., p.frame.width, p.frame.height);
                for value in [-1e6, -52., 0., 0.5, 37., 1e6] {
                    let saved = p.drag(0., value, -value);
                    if value.abs() < 100. {
                        assert_eq!(saved, value);
                    }
                    contains(display.area, p.frame);
                    contains(local, p.control(p.leading, true));
                    contains(local, p.control(p.leading, false));
                    let (x, y) = p.control(p.leading, false).mid();
                    assert!(p.over_orb(x, y));
                    let (x, y) = p.control(p.leading, true).mid();
                    assert!(!p.over_orb(x, y));
                    let persisted = DesktopState {
                        macos_offset_points: Some(saved),
                        ..model.clone()
                    };
                    let restored = Layout::on_display(display, &persisted, true, 0);
                    assert!((saved - restored.offset_points()).abs() <= 0.5);
                    for height in [145., 530., 750.] {
                        let a = p.ring_along(0);
                        let card = p.card(a, height, 0.);
                        contains(local, card.body);
                        contains(local, card.bridge);
                        let (x, y) = p.point(a, p.depth + TAIL_GAP * 0.5);
                        assert!(card.bridge.contains(x, y));
                        assert_eq!(card.tip, a);
                    }
                }
            }
        }
    }
}

#[test]
fn seventy_services_can_page_in_both_directions_even_on_compact_displays() {
    for (w, h) in [(530., 365.), (1024., 640.), (1440., 900.)] {
        let area = Bounds::new(0., 0., w, h);
        let display = Display {
            screen: area,
            area,
            scale: 1.,
            camera: None,
        };
        for edge in EDGES {
            for (size, _) in SIZES {
                let model = DesktopState {
                    edge,
                    size,
                    rings: vec![Ring::default(); 70],
                    folded_arcs: true,
                    ..Default::default()
                };
                let mut p = Layout::on_display(display, &model, true, 0);
                assert_eq!(p.page(false, 70), None);
                let mut visited = 0;
                loop {
                    let local = Bounds::new(0., 0., p.frame.width, p.frame.height);
                    contains(area, p.frame);
                    assert!(p.arc_handle);
                    assert_eq!(p.first, visited);
                    assert!(p.capacity >= p.count && p.count > 0);
                    for i in 0..p.count {
                        let (x, y) = p.ring_center(i, 0.);
                        let (u, v) = p.stack(x, y);
                        assert!(p.shape(1.).contains(u, v));
                        assert!(p.slot(i).contains(x, y));
                        contains(local, p.card(p.ring_along(i), p.card_height, 0.).body);
                    }
                    visited += p.count;
                    let Some(first) = p.page(true, 70) else {
                        break;
                    };
                    let previous = p.first;
                    p = Layout::on_display(display, &model, true, first);
                    assert_eq!(p.page(false, 70), Some(previous));
                }
                assert_eq!(visited, 70);
                assert_eq!(p, Layout::on_display(display, &model, true, usize::MAX));
            }
        }
    }
}

#[test]
fn only_top_camera_fold_is_physical_and_its_ring_and_controls_clear_the_inset() {
    let display = Display {
        camera: Some((190., 37.)),
        ..screen(2.)
    };
    for edge in EDGES {
        for (size, _) in SIZES {
            let model = DesktopState {
                edge,
                size,
                folded_arcs: true,
                ..DesktopState::sample()
            };
            let p = Layout::on_display(display, &model, true, 0);
            if edge == Edge::Top {
                assert_eq!(p.frame.top(), display.screen.top());
                assert_eq!(p.folded, (190., 37.));
                assert!(!p.arc_handle);
                let (x, y) = p.ring_center(0, 0.);
                assert!(p.stack(x, y).1 >= 37. + 22. * p.scale);
                assert!(p.orb(p.leading).1 > 37.);
                contains(
                    Bounds::new(0., 0., p.frame.width, p.frame.height),
                    p.control(p.leading, true),
                );
                contains(
                    Bounds::new(0., 0., p.frame.width, p.frame.height),
                    p.control(p.leading, false),
                );
            } else {
                assert_eq!(p.inset, 0.);
                assert!(p.arc_handle);
                contains(display.area, p.frame);
            }
        }
    }
}

#[test]
fn empty_state_retains_a_reachable_slot_and_ignores_non_finite_offsets() {
    for edge in EDGES {
        let state = DesktopState {
            edge,
            folded_arcs: true,
            offset: f64::NAN,
            macos_offset_points: Some(f64::INFINITY),
            ..Default::default()
        };
        let p = Layout::on_display(screen(1.), &state, true, 100);
        assert_eq!((p.first, p.count, p.capacity), (0, 1, 1));
        assert_eq!(p.offset_points(), 0.);
        assert!(!p.arc_handle);
        assert_eq!(p.page(true, 0), None);
        assert_eq!(p.page(false, 0), None);
    }
}

#[test]
fn notch_percent_preserves_real_limits_and_complementary_rounding() {
    // Replayed from macOS-recheck/features/percent.csv. 99.6 is still usable.
    let mut ring = Ring::default();
    for (used, before, after) in [
        (0., "0%", "100%"),
        (0.04, "<0.1%", ">99.9%"),
        (0.4, "0.4%", "99.6%"),
        (0.6, "0.6%", "99.4%"),
        (1., "1%", "99%"),
        (9.5, "10%", "90%"),
        (12.5, "13%", "87%"),
        (60., "60%", "40%"),
        (99.6, "99.6%", "0.4%"),
        (99.96, ">99.9%", "<0.1%"),
        (100., "100%", "0%"),
        (110., "110%", "0%"),
    ] {
        ring.used_percent = Some(used);
        for (remaining, expected) in [(false, before), (true, after)] {
            assert_eq!(percent_text(&ring, remaining), expected, "{used}");
            assert!(ring_text(&ring, remaining, false).contains(expected));
        }
    }
    ring.used_percent = Some(1200.);
    assert_eq!(percent_text(&ring, false), "999+");
    assert!(ring_text(&ring, false, false).contains("1200% used"));
}

#[test]
fn folded_target_matches_the_handle_plus_a_twelve_point_wake_band() {
    for edge in EDGES {
        for (size, scale) in SIZES {
            let state = DesktopState {
                edge,
                size,
                ..DesktopState::sample()
            };
            let layout = Layout::on_display(screen(2.), &state, false, 0);
            let wake = layout.handle();
            for (along, depth, enters) in [
                (0., px(26.) * scale + 12., true),
                (0., px(26.) * scale + 13., false),
                (px(105.) * scale + 1., 1., false),
                (px(105.) * scale - 1., 1., true),
            ] {
                let (x, y) = layout.point(layout.anchor + along, depth);
                assert_eq!(
                    wake.contains(x, y),
                    enters,
                    "{edge:?} {size:?} {along}, {depth}"
                );
            }
        }
    }
}

#[test]
fn hit_bands_follow_ring_centers_on_both_axes_at_every_offset() {
    for edge in EDGES {
        for (size, _) in SIZES {
            let model = DesktopState {
                edge,
                size,
                rings: vec![Ring::default(); 3],
                ..Default::default()
            };
            let mut layout = Layout::on_display(screen(2.), &model, true, 0);
            for shift in [-100., 0., 38.75, 151.] {
                layout.anchor += shift;
                for i in 0..2 {
                    let mid = (layout.ring_along(i) + layout.ring_along(i + 1)) / 2.;
                    for step in -30..=30 {
                        let (x, y) = layout.point(mid + f64::from(step) / 2., layout.depth / 2.);
                        let expected = i + usize::from(step >= 0);
                        assert_eq!(layout.ring_index(layout.stack(x, y).0), Some(expected));
                        assert!(
                            layout
                                .ring_band(expected)
                                .inset(-1e-7, -1e-7)
                                .contains(x, y)
                        );
                    }
                }
            }
        }
    }
}

mod viewports;

#[test]
fn clipped_rounded_targets_never_inherit_their_dirty_rectangle() {
    let first = Bounds::new(4., 6., 20., 20.);
    let second = Bounds::new(17., 11., 18., 8.);
    assert_eq!(first.union(second), Bounds::new(4., 6., 31., 20.));
    assert_eq!(
        first.intersection(second),
        Some(Bounds::new(17., 11., 7., 8.))
    );
    assert_eq!(first.intersection(Bounds::new(24., 6., 4., 4.)), None);
    for (x, y, inside) in [
        (4., 6., false),
        (4., 16., true),
        (14., 6., true),
        (14., 16., true),
        (22., 24., false),
        (30., 15., false),
    ] {
        assert_eq!(first.contains_rounded(x, y, 10.), inside);
        assert_eq!(first.contains_rounded(x, y, 50.), inside);
    }
}
