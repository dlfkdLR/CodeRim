//! Synthetic Mac quota policy and post-migration recovery paths.
//! Count actual provider calls after the worker has completed, not UI events.
use super::*;
use coderim_runtime::activity::{Phase, Session};
use std::io::Write;

fn probe(req: &providers::Request) -> std::result::Result<Provider, Failure> {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(req.data_root.join("attempts"))
        .unwrap();
    writeln!(f, "{}", req.id).unwrap();
    if req.data_root.join("offline").exists() {
        Err(Failure::Unavailable)
    } else {
        sample(req)
    }
}

fn attempts(app: &App) -> usize {
    fs::read_to_string(app.paths.root.join("attempts"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn connected(dir: &tempfile::TempDir, profile: Profile) -> App {
    let p = paths(dir, profile);
    input(&p);
    let mut app = build(p, Arc::default());
    app.fetch = probe;
    app.dispatch(Action::Connect("codex".into())).unwrap();
    pump(&mut app);
    assert_eq!(attempts(&app), 1);
    app
}

#[test]
fn automatic_timer_separates_idle_and_active_quota_from_local_scans() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac);
    app.prefs.cadence = Cadence::Automatic;
    app.prefs.visible = true;
    app.schedule();
    assert!(
        app.next_refresh
            .unwrap()
            .duration_since(Instant::now())
            .as_secs()
            >= 58
    );
    let (_, due) = &app.idle_limit_due["codex"];
    assert!(due.duration_since(Instant::now()).as_secs() >= 298);
    // Move only the monotonic quota deadline. No sleeping or system clock changes.
    for minute in 1..=5 {
        let at = Instant::now() + Duration::from_secs((5 - minute) * 60);
        app.idle_limit_due.get_mut("codex").unwrap().1 = at;
        app.refresh("codex", Reason::Timer);
        assert!(app.services["codex"].local_job.busy());
        pump(&mut app);
        assert_eq!(attempts(&app), if minute == 5 { 2 } else { 1 });
        if minute < 5 {
            assert_eq!(app.idle_limit_due["codex"].1, at);
        }
    }
    for (provider, phase, visible, expected) in [
        ("claude", Phase::Running, true, 2),
        ("codex", Phase::Running, false, 2),
        ("codex", Phase::Running, true, 3),
        ("codex", Phase::Compacting, true, 4),
        ("codex", Phase::Waiting, true, 4),
        ("codex", Phase::Done, true, 4),
    ] {
        app.prefs.visible = visible;
        app.activity.current.sessions = vec![Session {
            provider,
            phase,
            ..Session::default()
        }];
        app.refresh("codex", Reason::Timer);
        pump(&mut app);
        assert_eq!(attempts(&app), expected, "{provider} {phase:?} {visible}");
    }
    app.refresh("codex", Reason::FileChanged);
    assert!(app.services["codex"].local_job.busy());
    pump(&mut app);
    assert_eq!(attempts(&app), 4);
    // Explicit checks and wake keep their existing behavior.
    for reason in [Reason::User, Reason::Wake] {
        app.refresh("codex", reason);
        pump(&mut app);
    }
    assert_eq!(attempts(&app), 6);
    assert!(app.stop());
}

#[test]
fn fixed_manual_and_windows_quota_policy_do_not_use_the_mac_idle_gate() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = connected(&dir, profile);
        let mut n = 1;
        for (cadence, seconds) in [
            (Cadence::Every30s, 30),
            (Cadence::Every1m, 60),
            (Cadence::Every2m, 120),
            (Cadence::Every5m, 300),
            (Cadence::Every15m, 900),
            (Cadence::Every30m, 1800),
        ] {
            app.prefs.cadence = cadence;
            app.schedule();
            assert_eq!(cadence.seconds(), Some(seconds));
            app.refresh("codex", Reason::Timer);
            pump(&mut app);
            n += 1;
            assert_eq!(attempts(&app), n);
        }
        if profile == Profile::Windows {
            app.prefs.cadence = Cadence::Automatic;
            app.refresh("codex", Reason::Timer);
            pump(&mut app);
            n += 1;
            assert_eq!(attempts(&app), n);
        }
        app.prefs.cadence = Cadence::Manual;
        app.schedule();
        assert!(app.next_refresh.is_none());
        for reason in [Reason::Timer, Reason::Wake, Reason::FileChanged] {
            app.refresh("codex", reason);
            pump(&mut app);
        }
        assert_eq!(attempts(&app), n);
        app.refresh("codex", Reason::User);
        pump(&mut app);
        assert_eq!(attempts(&app), n + 1);
        assert!(app.stop());
    }
}

#[test]
fn idle_failure_keeps_the_measured_time_and_explanation_without_a_retry_storm() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac);
    app.prefs.show_time = false;
    app.prefs.cadence = Cadence::Automatic;
    let last = app.services["codex"].provider.limits.clone();
    fs::write(app.paths.root.join("offline"), []).unwrap();
    app.idle_limit_due.get_mut("codex").unwrap().1 = Instant::now();
    for _ in 0..3 {
        app.refresh("codex", Reason::Timer);
        pump(&mut app);
    }
    assert_eq!(attempts(&app), 2);
    let stale = &app.services["codex"].provider.limits;
    assert_eq!(stale.state, State::Stale);
    assert_eq!(stale.updated_at, last.updated_at);
    assert_eq!(stale.windows[0].used_percent, Some(60.));
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    let rows = app.render().rows;
    let time = app.time(last.updated_at);
    assert!(rows.iter().any(|r| r.title == "Account limits · measured"
        && r.detail.contains(&time)
        && r.detail.contains("Stale")));
    assert!(
        rows.iter()
            .any(|r| r.detail == "Check connectivity and retry.")
    );
    assert!(app.stop());
}

#[test]
fn mac_migration_explains_offline_steps_before_and_after_switch_until_each_resume() {
    for occupied in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let original = legacy_history(dir.path(), Profile::Mac);
        let mut app = if occupied {
            connected(&dir, Profile::Mac)
        } else {
            build(p.clone(), Arc::default())
        };
        app.fetch = probe;
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        select_original(&mut app, &original);
        let review = rendered(&app);
        for phrase in [
            "Paused providers",
            "claude, codex",
            "Resume monitoring",
            "Manage accounts",
            "Read ChatGPT account history",
            "Providers → Claude Code → Connect status line",
            "General → Open at login",
            "Diagnostics → Install CLI or Unlink CLI",
            "General → iPhone",
        ] {
            assert!(review.contains(phrase), "missing {phrase}");
        }
        app.prefs.ko = true;
        let review = rendered(&app);
        for phrase in [
            "조회 재개",
            "계정 관리",
            "ChatGPT 계정 이력 조회",
            "Claude 상태 줄 연결",
            "로그인 시 실행",
            "진단 → CLI 설치",
            "일반 → iPhone",
        ] {
            assert!(review.contains(phrase), "missing {phrase}");
        }
        app.prefs.ko = false;
        command(&mut app, "import-apply");
        pump(&mut app);
        assert!(app.transfer.review.is_none(), "{}", app.banner);
        assert!(!app.prefs.mobile_paired);
        assert!(
            app.prefs
                .ordered
                .iter()
                .all(|id| app.prefs.monitors[id].paused && !app.prefs.monitors[id].account_history)
        );
        assert_eq!(attempts(&app), usize::from(occupied));
        assert!(app.stop());
        drop(app);
        let mut app = build(p, Arc::default());
        app.fetch = probe;
        pump(&mut app);
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(rendered(&app).contains("Optional account history"));
        app.prefs.privacy = true;
        assert!(!rendered(&app).contains("Optional account history"));
        app.prefs.privacy = false;
        for (i, id) in ["codex", "claude"].iter().enumerate() {
            app.dispatch(Action::OpenSection(Section::Providers))
                .unwrap();
            app.dispatch(Action::SelectProvider((*id).into())).unwrap();
            let action = app
                .render()
                .rows
                .into_iter()
                .find(|row| row.title == "Resume monitoring")
                .and_then(|row| row.action)
                .unwrap();
            app.dispatch(action).unwrap();
            pump(&mut app);
            assert_eq!(attempts(&app), usize::from(occupied) + i + 1);
            app.dispatch(Action::OpenSection(Section::Diagnostics))
                .unwrap();
            let info = rendered(&app);
            assert!(!info.contains("Optional account history"));
            assert_eq!(
                info.contains("Providers → Claude Code → Connect status line"),
                i == 0
            );
            assert_eq!(info.contains("Paused providers"), i == 0);
        }
        assert!(app.stop());
    }
}

#[test]
fn scheduled_check_respects_idle_deadlines_last_success_and_explicit_consent() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = connected(&dir, Profile::Mac);
    let now = Timestamp::now();
    let success = app.services["codex"].last_success;
    assert!(success.is_some());
    assert!(app.next_limit_check("codex", now).is_none());
    app.prefs.show_time = true;
    app.prefs.cadence = Cadence::Automatic;
    app.schedule();
    app.prefs.save(&app.paths.root).unwrap();
    let idle = app.next_limit_check("codex", now).unwrap();
    assert!((290..=301).contains(&(idle.as_second() - now.as_second())));
    app.dispatch(Action::SelectProvider("codex".into()))
        .unwrap();
    assert!(rendered(&app).contains("Last success · last attempt"));
    assert!(rendered(&app).contains("Next scheduled limit check"));
    fs::write(app.paths.root.join("offline"), []).unwrap();
    app.refresh("codex", Reason::User);
    pump(&mut app);
    assert_eq!(app.services["codex"].last_success, success);
    assert!(app.services["codex"].last_attempt.unwrap() >= success.unwrap());
    app.prefs.monitor("codex").unwrap().paused = true;
    assert!(app.next_limit_check("codex", now).is_none());
    assert!(rendered(&app).contains("Monitoring paused"));
    app.prefs.save(&app.paths.root).unwrap();
    let paid = contract::catalog()
        .iter()
        .find(|item| item.paid)
        .unwrap()
        .id
        .clone();
    app.dispatch(Action::Connect(paid.clone())).unwrap();
    app.dispatch(Action::SelectProvider(paid.clone())).unwrap();
    assert!(app.next_limit_check(&paid, now).is_none());
    assert!(rendered(&app).contains("Only after one-time approval"));
    assert_eq!(attempts(&app), 2);
    assert!(app.stop());
}
