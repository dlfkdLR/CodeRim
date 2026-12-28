#[test]
fn recheck_mac_overview_ranges() {
    use coderim_runtime::analytics::Range;
    let dir = tempfile::tempdir().unwrap();
    let fixture = paths(&dir, Profile::Mac);
    let folder = fixture.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let now = Timestamp::now().as_millisecond();
    for (name, amount, days) in [("Orion", 1200, 0), ("Pegasus", 900, 10)] {
        let at = Timestamp::from_millisecond(now - days * 86_400_000).unwrap();
        fs::write(
            folder.join(format!("{name}.jsonl")),
            analysis::usage_log(name, &format!("/synthetic/{name}"), amount, at),
        )
        .unwrap();
    }
    let mut app = analysis::open_usage(fixture);
    press(&mut app, "usage/overview");
    press(&mut app, "usage/open/today");
    assert!(matches!(app.selection.range, Range::Calendar(_)));
    assert_eq!(total(&app), 1200);
    press(&mut app, "usage/back");
    for (key, wider, expected) in [
        ("projects", "30", Range::Thirty),
        ("sessions", "all", Range::All),
    ] {
        press(&mut app, &format!("usage/open/{key}"));
        assert_eq!(app.selection.range, Range::Seven);
        assert_eq!(total(&app), 1200);
        press(&mut app, &format!("usage/range/{wider}"));
        assert_eq!(app.selection.range, expected);
        assert_eq!(total(&app), 2100);
        press(&mut app, "usage/back");
        assert!(page(&app).tabs[0].selected);
    }
    assert!(app.stop());
}
