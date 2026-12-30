use super::*;

fn local(app: &App) -> &contract::LocalUsage {
    app.services["codex"].provider.local_usage.as_ref().unwrap()
}

fn clock_fixture(dir: &tempfile::TempDir) -> App {
    let p = paths(dir, Profile::Mac);
    input(&p);
    let mut app = analysis::open_usage(p);
    app.prefs.cadence = Cadence::Every30m;
    app.prefs.limits_disabled = vec!["codex".into()];
    app.prefs.save(&app.paths.root).unwrap();
    app.fetch = |_| panic!("a calendar read must not enable quota requests");
    app.schedule();
    app
}

fn add_record(app: &App, at: Timestamp) {
    let log = analysis::usage_log("second", "/synthetic", 400, at);
    fs::write(app.paths.codex.join("sessions/second.jsonl"), log).unwrap();
}

#[test]
fn rollover_keeps_due_scans_and_targeted_refresh_but_respects_manual_and_paused_modes() {
    for mode in ["wake", "timer", "usage", "manual", "paused", "disabled"] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = clock_fixture(&dir);
        let checked = local(&app).updated_at;
        add_record(&app, Timestamp::now());
        app.calendar_day = app.calendar_day.yesterday().unwrap();
        app.next_clock = Instant::now();
        match mode {
            "manual" => app.prefs.cadence = Cadence::Manual,
            "paused" => app.prefs.monitor("codex").unwrap().paused = true,
            "disabled" => app.prefs.collection_disabled.push("codex".into()),
            _ => {}
        }
        app.prefs.save(&app.paths.root).unwrap();
        match mode {
            "timer" => app.next_refresh = Some(Instant::now()),
            "usage" => command(&mut app, "usage-refresh/codex"),
            _ => app.dispatch(Action::Wake).unwrap(),
        }
        app.tick();
        pump(&mut app);
        let scan = matches!(mode, "wake" | "timer" | "usage");
        let expected = if scan { 1600 } else { 1200 };
        assert_eq!(
            local(&app).totals[&Period::AllTime].total(),
            expected,
            "{mode}"
        );
        assert_eq!(
            app.analysis.as_ref().unwrap().data.usage.total(),
            expected,
            "{mode}"
        );
        if !scan {
            assert_eq!(local(&app).updated_at, checked, "{mode}");
        }
        assert!(app.stop());
    }
}

#[test]
fn pending_rebuild_survives_wake_and_follow_up_scans_coalesce_and_recheck_consent() {
    for (rollover, disable) in [(true, false), (true, true), (false, false)] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = clock_fixture(&dir);
        app.local("codex", jobs::Operation::Rebuild);
        // Retain a completed but unaccepted result, just as if the process
        // were suspended before its next event-loop turn.
        let pending = loop {
            let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            if matches!(
                &event,
                Completed::Local(_, _, jobs::Operation::Rebuild, Some(_))
            ) {
                break event;
            }
            app.complete(event).unwrap();
        };
        add_record(&app, Timestamp::now());
        if rollover {
            app.calendar_day = app.calendar_day.yesterday().unwrap();
        }
        app.dispatch(Action::Wake).unwrap();
        app.refresh("codex", Reason::Timer);
        app.refresh("codex", Reason::FileChanged);
        assert!(matches!(&pending, Completed::Local(_, ticket, _, _) if ticket.active()));
        if disable {
            app.prefs.collection_disabled.push("codex".into());
            app.prefs.save(&app.paths.root).unwrap();
        }
        app.complete(pending).unwrap();
        let mut follow_up = vec![];
        while app.services["codex"].local_job.busy() {
            let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
            if let Completed::Local(_, _, operation, _) = &event {
                follow_up.push(*operation);
            }
            app.complete(event).unwrap();
        }
        pump(&mut app);
        assert_eq!(
            follow_up,
            [if disable {
                jobs::Operation::Reopen
            } else {
                jobs::Operation::Scan
            }]
        );
        assert_eq!(app.stats["codex"].events, if disable { 1 } else { 2 });
        assert!(app.stop());
    }
}

#[test]
fn calendar_checks_use_real_midnight_and_the_next_eligible_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = clock_fixture(&dir);
    let due = Timestamp::from_second(Timestamp::now().as_second() + 600).unwrap();
    add_record(&app, due);
    command(&mut app, "usage-refresh/codex");
    pump(&mut app);
    assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);
    assert_eq!(
        app.calendar_reads.get("codex"),
        Some(&jobs::CalendarRead::At(due.as_millisecond()))
    );

    let wait = Duration::from_secs(60);
    let before = Timestamp::from_second(due.as_second() - 2).unwrap();
    app.calendar_day = app.zone.to_datetime(before).date();
    assert!(!app.calendar_changed(before));
    assert!(app.calendar_changed(due));
    assert!(app.calendar_timeout(wait, before) <= Duration::from_secs(2));

    // Exercise the cached rows in both directions without changing the host
    // clock. The timestamp of the last source scan must never advance.
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&app.paths.root).unwrap();
    let checked = local(&app).updated_at;
    for (at, total) in [(due, 1600), (before, 1200), (due, 1600)] {
        assert!(app.sync_calendar(at, app.zone.clone()));
        pump(&mut app);
        assert_eq!(local(&app).periods_as_of, at);
        assert_eq!(local(&app).updated_at, checked);
        assert_eq!(local(&app).totals[&Period::AllTime].total(), total);
        assert_eq!(
            app.services["codex"]
                .provider
                .history
                .as_ref()
                .unwrap()
                .total_tokens,
            total
        );
        assert!(!app.sync_calendar(at, app.zone.clone()));
    }

    // Neither a 23-hour day nor a 25-hour day ends 24 hours after midnight.
    app.calendar_reads.clear();
    app.zone = TimeZone::get("America/Los_Angeles").unwrap();
    for utc in ["2026-03-09T06:59:58Z", "2026-11-02T07:59:58Z"] {
        let at = utc.parse::<Timestamp>().unwrap();
        app.calendar_day = app.zone.to_datetime(at).date();
        assert_eq!(app.calendar_timeout(wait, at), Duration::from_secs(2));
    }
    assert!(app.stop());
}

#[test]
fn future_evidence_updates_coverage_without_a_new_token_or_scan() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = clock_fixture(&dir);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&app.paths.root).unwrap();
    app.local("codex", jobs::Operation::Reopen);
    pump(&mut app);
    let checked = local(&app).updated_at.unwrap();
    let before = Timestamp::from_second(Timestamp::now().as_second() + 120).unwrap();
    let due = Timestamp::from_millisecond(before.as_millisecond() + 1).unwrap();
    let mut db = coderim_storage::Store::open(&app.paths.db(Source::Codex), Source::Codex).unwrap();
    let mut tx = db.begin(db.version().unwrap()).unwrap();
    tx.evidence(
        "fixture",
        &coderim_ingest::Evidence {
            position: 1,
            occurred_ms: before.as_millisecond(),
            sub_ms_ns: 1,
            reason: coderim_ingest::UNRESOLVED_BASELINE.into(),
        },
    )
    .unwrap();
    tx.commit().unwrap();
    drop(db);
    let clock = before.to_zoned(app.zone.clone());
    app.calendar_day = clock.date();
    app.recompute_periods(&clock);
    pump(&mut app);
    assert_eq!(app.next_calendar_event_ms(), Some(due.as_millisecond()));
    assert!(!app.calendar_changed(before));
    for at in [due, before, due] {
        assert!(app.sync_calendar(at, app.zone.clone()));
        pump(&mut app);
        assert_eq!(local(&app).updated_at, Some(checked));
        assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);
        let flags = app.services["codex"].coverage_at(at).unwrap();
        assert_eq!(flags.periods[0], at == due);
        assert_eq!(flags.week.unwrap()[6], at == due);
        assert_eq!(
            app.next_calendar_event_ms(),
            (at == before).then_some(due.as_millisecond())
        );
    }
    assert!(app.stop());
}

#[test]
fn accepted_scan_and_rebuild_advance_the_clock_but_superseded_jobs_and_reopens_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let file = input(&p);
    let old = Timestamp::from_second(Timestamp::now().as_second() - 600).unwrap();
    let mut log = fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    log[1]["timestamp"] = serde_json::json!(old);
    fs::write(&file, format!("{}\n{}\n", log[0], log[1])).unwrap();
    let mut app = build(p.clone(), Arc::default());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    let first = local(&app).updated_at.unwrap();
    assert!(first.as_second() >= old.as_second() + 600);
    assert_eq!(app.stats["codex"].latest_ms, Some(old.as_millisecond()));
    assert_eq!(local(&app).state, State::Ready);
    assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);

    // Let the writer finish the scan but replace the ticket before the
    // result reaches the app owner. Only the original check may survive.
    app.local("codex", jobs::Operation::Scan);
    let stale = loop {
        let event = app.results.recv_timeout(Duration::from_secs(5)).unwrap();
        if matches!(&event,Completed::Local(id,_,jobs::Operation::Scan,Some(_)) if id=="codex") {
            break event;
        }
        app.complete(event).unwrap();
    };
    app.local("codex", jobs::Operation::Reopen);
    app.complete(stale).unwrap();
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(first));
    app.local("codex", jobs::Operation::Rebuild);
    pump(&mut app);
    let rebuilt = local(&app).updated_at.unwrap();
    assert!(rebuilt > first);
    assert_eq!(app.stats["codex"].latest_ms, Some(old.as_millisecond()));
    fs::remove_file(file).unwrap();
    app.local("codex", jobs::Operation::Scan);
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    command(&mut app, "week");
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    assert!(app.stop());
    drop(app);
    let mut app = build(p, Arc::default());
    pump(&mut app);
    assert_eq!(local(&app).updated_at, Some(rebuilt));
    let key = opaque_id().unwrap();
    let monitor = app.prefs.monitor("codex").unwrap();
    monitor.accounts.push(key.clone());
    monitor.selected = Some(key);
    app.prefs.save(&app.paths.root).unwrap();
    app.local("codex", jobs::Operation::Reopen);
    pump(&mut app);
    assert_eq!(
        local(&app).updated_at,
        None,
        "selected profile is unavailable"
    );
    assert_eq!(local(&app).totals[&Period::AllTime].total(), 1200);
    assert!(app.stop());
}
