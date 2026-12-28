//! Drive the worker/result stream with synthetic readings. The only output is
//! the presentation model. No system delivery or notification permission.
use super::*;

fn connected(dir: &tempfile::TempDir, profile: Profile, ids: &[&str]) -> App {
    let mut app = build(paths(dir, profile), Arc::default());
    for id in ids {
        app.dispatch(Action::Connect((*id).into())).unwrap();
    }
    pump(&mut app);
    if !app.prefs.thresholds {
        app.dispatch(Action::ToggleAlerts).unwrap();
    }
    app
}

#[test]
fn threshold_uses_the_accepted_headline_in_both_locales_and_both_reading_modes() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = connected(&dir, profile, &["codex"]);
        let mut at = Timestamp::now().as_millisecond() + 100;
        for ko in [true, false] {
            for remaining in [true, false] {
                app.prefs.ko = ko;
                app.prefs.remaining = remaining;
                for n in [79., 91.] {
                    at += 1;
                    let mut p = quota("codex", at, 12., n);
                    p.limits.headline_id = Some("secondary".into());
                    send(&mut app, "codex", owner('b'), Ok(p));
                }
                let state = app.render();
                let warning = state.notification.unwrap();
                assert!(!warning.task && warning.activity.is_none() && warning.banner);
                assert_eq!(
                    warning.body,
                    if ko {
                        "한도 91% 사용 (80% 경고)"
                    } else {
                        "91% of the limit used (80% threshold)"
                    }
                );
                assert_eq!(state.remaining, remaining);
                assert_eq!(
                    app.services["codex"]
                        .provider
                        .headline(profile)
                        .unwrap()
                        .used_percent,
                    Some(91.)
                );
            }
        }
        assert!(app.stop());
    }
}

#[test]
fn jumping_directly_to_full_only_warns_once_but_distinct_crossings_warn_twice() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    let mut at = Timestamp::now().as_millisecond() + 100;
    let mut delivered = Vec::new();
    let mut previous = None;
    for n in [
        79., 100., 100., 79., 81., 85., 100., 109., 79., 99.999, 113.25,
    ] {
        at += 1;
        send(&mut app, "codex", owner('b'), Ok(quota("codex", at, n, 5.)));
        if let Some(note) = app.render().notification
            && previous != Some(note.serial)
        {
            previous = Some(note.serial);
            delivered.push(note.body);
        }
    }
    assert_eq!(
        delivered,
        [
            "100% of the limit used",
            "81% of the limit used (80% threshold)",
            "100% of the limit used",
            "99.999% of the limit used (80% threshold)",
            "113.25% of the limit used (100% threshold)",
        ]
    );
    assert!(app.stop());
}

#[test]
fn parallel_provider_results_have_independent_frames_and_persistent_crossings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex", "claude"]);
    let now = Timestamp::now().as_millisecond() + 100;
    for (id, used) in [("codex", 91.), ("claude", 100.)] {
        send(&mut app, id, owner('b'), Ok(quota(id, now, 79., 40.)));
        let job = app
            .services
            .get_mut(id)
            .unwrap()
            .request(Reason::User, Cadence::Manual, 0)
            .unwrap()
            .with_measured_account(owner('b'));
        app.post.send(Completed::Limit(
            id.into(),
            job,
            Box::new(Ok(quota(id, now + 1, used, 40.))),
        ));
    }
    let mut serial = 0;
    let mut warnings = Vec::new();
    for _ in 0..8 {
        app.dispatch(Action::Background).unwrap();
        if let Some(n) = app.render().notification
            && n.serial > serial
        {
            serial = n.serial;
            warnings.push((n.title, n.body));
        }
        if warnings.len() == 2 {
            break;
        }
    }
    assert_eq!(
        warnings,
        [
            (
                "Codex".into(),
                "91% of the limit used (80% threshold)".into()
            ),
            ("Claude Code".into(), "100% of the limit used".into()),
        ]
    );
    for (id, n) in [("codex", 92.), ("claude", 100.)] {
        send(&mut app, id, owner('b'), Ok(quota(id, now + 2, n, 40.)));
        assert_eq!(app.render().notification.unwrap().serial, serial);
    }
    send(
        &mut app,
        "codex",
        owner('b'),
        Ok(quota("codex", now + 3, 100., 40.)),
    );
    let next = app.render().notification.unwrap();
    assert!(next.serial > serial);
    assert_eq!(next.title, "Codex");
    assert_eq!(next.body, "100% of the limit used");
    assert!(app.stop());
}

#[test]
fn muting_thresholds_leaves_an_armed_recovery_active_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    let now = Timestamp::now().as_millisecond() + 100;
    command(&mut app, "mute");
    assert!(app.prefs.monitors["codex"].muted);
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now, 100., 40.)),
    );
    assert!(app.render().notification.is_none());
    app.dispatch(toggle(&app, "Private short", "Off")).unwrap();
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now, 5., 40.)),
    );
    assert!(app.render().notification.is_none());
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now + 1, 5., 40.)),
    );
    let alert = app.render().notification.unwrap();
    assert!(alert.body.contains("Quota is available again") && !alert.task);
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now + 2, 2., 40.)),
    );
    assert_eq!(app.render().notification, Some(alert));
    assert!(app.stop());
}

#[test]
fn task_opt_out_keeps_the_latest_quota_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    command(&mut app, "completion");
    let now = Timestamp::now().as_millisecond() + 100;
    send(
        &mut app,
        "codex",
        owner('b'),
        Ok(quota("codex", now, 91., 40.)),
    );
    let warning = app.render().notification.unwrap();
    assert!(!warning.task && warning.activity.is_none());
    command(&mut app, "completion-banners");
    assert_eq!(app.render().notification.as_ref(), Some(&warning));
    command(&mut app, "completion");
    assert_eq!(app.render().notification, Some(warning));
    assert!(app.stop());
}
