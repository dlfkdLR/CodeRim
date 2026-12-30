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
            None,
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

#[test]
fn mac_limit_clicks_follow_the_originating_service_and_ignore_retired_logins() {
    use crate::engine::usage::Tab;
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex", "claude"]);
    let now = Timestamp::now().as_millisecond() + 100;
    send(
        &mut app,
        "claude",
        owner('a'),
        Ok(quota("claude", now, 96., 89.)),
    );
    let claude = app.render().notification.unwrap().serial;
    send(
        &mut app,
        "codex",
        owner('b'),
        Ok(quota("codex", now, 91., 52.)),
    );
    let codex = app.render().notification.unwrap().serial;
    let frame = app.render();
    assert_ne!(codex, claude);
    assert_eq!(frame.limit_alerts, [codex, claude].into());
    let saved = app.prefs.clone();
    for (serial, source) in [(codex, Source::Codex), (claude, Source::Claude)] {
        app.dispatch(Action::OpenLimitAlert(serial)).unwrap();
        assert_eq!(app.section, Section::Usage);
        assert_eq!(app.source, source);
        assert!(app.usage.current.tab == Tab::Limits);
        let request = app.render().request.unwrap();
        assert_eq!(request.effect, Effect::ShowSettings);
        app.dispatch(Action::Reply(request.serial, Reply::Success))
            .unwrap();
        assert_eq!(app.prefs, saved);
    }
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    app.dispatch(Action::Search("cached input".into())).unwrap();
    send(
        &mut app,
        "claude",
        owner('c'),
        Ok(quota("claude", now + 1, 7., 8.)),
    );
    assert_eq!(app.render().limit_alerts, [codex].into());
    app.dispatch(Action::OpenLimitAlert(claude)).unwrap();
    assert_eq!(app.section, Section::General);
    assert_eq!(app.search, "cached input");
    assert!(app.effect.is_none());
    app.pending = Some(Pending::Clear("claude".into()));
    app.dispatch(Action::OpenLimitAlert(codex)).unwrap();
    assert_eq!(app.section, Section::General);
    assert!(matches!(app.pending, Some(Pending::Clear(_))));
    command(&mut app, "cancel");
    app.dispatch(Action::Disconnect("codex".into())).unwrap();
    assert!(app.render().limit_alerts.is_empty());
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    send(
        &mut app,
        "codex",
        owner('b'),
        Ok(quota("codex", now + 2, 17., 16.)),
    );
    app.dispatch(Action::OpenSection(Section::Diagnostics))
        .unwrap();
    app.dispatch(Action::OpenLimitAlert(codex)).unwrap();
    assert_eq!(app.section, Section::Diagnostics);
    assert!(app.effect.is_none() && app.render().limit_alerts.is_empty());
    assert!(app.stop());
}

#[test]
fn disabling_warnings_prevents_an_older_limit_alert_from_reappearing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    let now = Timestamp::now().as_millisecond() + 100;
    send(
        &mut app,
        "codex",
        owner('b'),
        Ok(quota("codex", now, 91., 40.)),
    );
    let serial = app.render().notification.unwrap().serial;
    assert!(app.render().limit_alerts.contains(&serial));
    app.dispatch(Action::ToggleAlerts).unwrap();
    assert!(app.render().limit_alerts.is_empty());
    app.dispatch(Action::ToggleAlerts).unwrap();
    assert!(app.render().limit_alerts.is_empty());
    let before = app.render();
    app.dispatch(Action::OpenLimitAlert(serial)).unwrap();
    let after = app.render();
    assert_eq!(after.request, before.request);
    assert_eq!(after.section, before.section);
    assert!(app.stop());
}

#[test]
fn old_thresholds_cannot_follow_recovery_expiry_or_another_anonymous_reading() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    let now = Timestamp::now().as_millisecond() + 100;
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now, 100., 20.)),
    );
    let full = app.render().notification.unwrap().serial;
    assert!(app.render().limit_alerts.contains(&full));
    app.dispatch(toggle(&app, "Private short", "Off")).unwrap();
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now + 1, 5., 20.)),
    );
    let recovered = app.render().notification.unwrap().serial;
    assert_ne!(recovered, full);
    assert_eq!(app.render().limit_alerts, [recovered].into());
    let future = Timestamp::from_millisecond(now + 301_000).unwrap();
    assert!(app.live_limit_alerts(future).is_empty());
    let mut row = quota("codex", now + 2, 100., 20.);
    row.limits.windows[0].resets_at = Timestamp::from_millisecond(now + 50_000).ok();
    send(&mut app, "codex", owner('a'), Ok(row));
    let renewed = app.render().notification.unwrap().serial;
    assert_eq!(app.render().limit_alerts, [renewed].into());
    assert!(
        app.live_limit_alerts(Timestamp::from_millisecond(now + 50_000).unwrap())
            .is_empty()
    );
    send(
        &mut app,
        "codex",
        MeasuredAccount::Unknown,
        Ok(quota("codex", now + 3, 91., 40.)),
    );
    let anonymous = app.render().notification.unwrap().serial;
    assert_eq!(app.render().limit_alerts, [anonymous].into());
    send(
        &mut app,
        "codex",
        MeasuredAccount::Unknown,
        Ok(quota("codex", now + 4, 92., 40.)),
    );
    assert!(!app.render().limit_alerts.contains(&anonymous));
    assert!(app.render().notification.is_none());
    assert!(app.stop());
}

#[test]
fn a_hidden_weekly_recovery_opens_its_own_row_without_changing_global_preferences() {
    use crate::engine::usage::Tab;
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac, &["codex"]);
    let now = Timestamp::now().as_millisecond() + 100;
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now, 100., 100.)),
    );
    app.dispatch(toggle(&app, "Private weekly", "Off")).unwrap();
    if app.prefs.show_extra {
        command(&mut app, "extra");
    }
    let prefs = app.prefs.clone();
    send(
        &mut app,
        "codex",
        owner('a'),
        Ok(quota("codex", now + 1, 100., 10.)),
    );
    let recovery = app.render().notification.unwrap();
    assert!(recovery.body.contains("Private weekly"));
    app.dispatch(Action::OpenLimitAlert(recovery.serial))
        .unwrap();
    assert!(app.section == Section::Usage && app.usage.current.tab == Tab::Limits);
    assert_eq!(app.prefs, prefs);
    let key = format!("usage/codex/{}", app.notch_scope("codex").unwrap());
    assert!(app.usage.expanded_limits.contains(&key));
    assert!(!app.prefs.show_extra);
    app.dispatch(Action::OpenSection(Section::General)).unwrap();
    assert!(app.usage.expanded_limits.is_empty());
    assert!(app.stop());
}
