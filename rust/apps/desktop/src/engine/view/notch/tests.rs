//! Exercise the evaluated snapshot without starting monitors or the UI.
use super::*;
use crate::engine::tests::{Memory, paths};
use coderim_contracts::{LocalUsage, Tokens};

const MEASURED: i64 = 1_700_000_000;

fn fixture(dir: &tempfile::TempDir, id: &str) -> App {
    let (wake, _) = mpsc::channel();
    let mut app = App::open(
        paths(dir, Profile::Mac),
        wake,
        Some(Arc::new(Memory::default())),
        |_| panic!("Reading the notch must not check accounts"),
    )
    .unwrap();
    app.zone = TimeZone::UTC;
    app.prefs.ko = false;
    app.prefs.visible = true;
    app.prefs.compact = true;
    app.prefs.show_time = false;
    app.prefs.show_extra = false;
    app.prefs.connect(id).unwrap();
    let mut service = Service::new(id, &app.prefs.monitors[id].scope(), Profile::Mac).unwrap();
    let now = Timestamp::from_second(MEASURED).unwrap();
    let provider = &mut service.provider;
    provider.plan = Some("Saved plan".into());
    provider.limits.state = State::Ready;
    provider.limits.updated_at = Some(now);
    for name in ["primary", "secondary"] {
        provider.limits.windows.push(Window {
            id: name.into(),
            name: name.into(),
            used_percent: Some(95.),
            ..Default::default()
        });
    }
    provider.local_usage = Some(LocalUsage {
        state: State::Ready,
        periods_as_of: now,
        time_zone_identifier: "UTC".into(),
        updated_at: Some(now),
        totals: BTreeMap::from([(
            Period::Today,
            Tokens {
                input_tokens: 1_200,
                cached_input_tokens: 800,
                output_tokens: 35,
                ..Default::default()
            },
        )]),
        ..Default::default()
    });
    app.services.insert(id.to_owned(), service);
    app
}

fn ring(app: &App, age: i64) -> Ring {
    let now = Timestamp::from_second(MEASURED + age).unwrap();
    app.ring(&app.snapshot(now).providers[0], now)
}

#[test]
fn alert_thresholds_and_preview_colors_are_described_as_usage_even_in_remaining_mode() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "codex");
    app.prefs.remaining = true;
    app.prefs.style = RingStyle::Usage;
    for (ko, used, explanation) in [
        (false, "used", "alert thresholds"),
        (true, "사용", "한도 알림 기준"),
    ] {
        app.prefs.ko = ko;
        let mut rows = Rows {
            ko,
            list: Vec::new(),
            form: Default::default(),
        };
        app.notch(&mut rows);
        let alerts = rows
            .list
            .iter()
            .find(|r| r.action == Some(Action::ToggleAlerts))
            .unwrap();
        assert!(
            ["80%", "100%", used]
                .iter()
                .all(|s| alerts.title.contains(s))
        );
        assert!(rows.list.iter().any(|r| {
            ["50%", "70%", used, explanation]
                .iter()
                .all(|s| r.detail.contains(s))
        }));
    }
    assert!(app.stop());
}

#[test]
fn elapsed_reset_times_need_a_new_report_before_claiming_progress() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "codex");
    app.prefs.automatic_resets = true;
    let reset = Timestamp::from_second(MEASURED + 60).unwrap();
    for window in &mut app
        .services
        .get_mut("codex")
        .unwrap()
        .provider
        .limits
        .windows
    {
        window.resets_at = Some(reset);
    }
    for (ko, future, expired) in [
        (false, "in 1 min", "2023-11-14 22:14 · Unconfirmed"),
        (true, "1분 후", "2023-11-14 22:14 · 확인 필요"),
    ] {
        app.prefs.ko = ko;
        assert_eq!(ring(&app, 0).reset.as_deref(), Some(future));
        for age in [60, 3_600] {
            let old = ring(&app, age);
            assert!(old.card.stale);
            assert_eq!(old.reset.as_deref(), Some(expired));
            assert_eq!(old.card.limits[0].reset.as_deref(), Some(expired));
        }
    }
    assert!(app.stop());
}

#[test]
fn fresh_device_only_data_has_a_count_and_no_cached_quota() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "codex");
    let full = ring(&app, 0);
    assert_eq!(full.used_percent, Some(95.));
    assert!(full.card.extra.is_some() && full.card.device_tokens.is_none());
    app.prefs.limits_disabled.push("codex".into());
    app.services.get_mut("codex").unwrap().failure = Some(Failure::NeedsAuth);
    for age in [0, 300] {
        let local = ring(&app, age);
        assert_eq!(local.state, "Device usage only");
        assert_eq!(local.detail, "Account limits off");
        assert!(local.used_percent.is_none() && local.reset.is_none());
        assert!(local.card.limits.is_empty() && local.card.extra.is_none());
        assert!(local.card.plan.is_none() && local.card.measured.is_none());
        assert!(local.card.refresh.is_some() && !local.card.stale);
        assert_eq!(local.card.device_tokens, Some(1_235));
        assert_eq!(local.card.today.as_deref(), Some("1.2K"));
        assert_eq!(local.card.accessible_today().unwrap(), "1,235");
    }
    let old = ring(&app, 301);
    assert!(old.card.device_tokens.is_none() && old.card.stale);
    assert_eq!(old.card.today.as_deref(), Some("1.2K · Stale"));
    app.prefs.collection_disabled.push("codex".into());
    let off = ring(&app, 0);
    assert_eq!(off.state, "Collection off");
    assert!(off.card.today.is_none() && off.card.device_tokens.is_none());
    assert!(off.card.refresh.is_none());
    app.prefs.collection_disabled.clear();
    app.prefs.monitors.get_mut("codex").unwrap().paused = true;
    let paused = ring(&app, 0);
    assert_eq!(paused.state, "Paused");
    assert!(paused.card.today.is_none() && paused.card.device_tokens.is_none());
    assert!(paused.card.limits.is_empty() && paused.card.refresh.is_none());
    assert!(app.stop());
}

#[test]
fn partial_or_missing_readings_cannot_masquerade_as_a_live_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "claude");
    app.prefs.ko = true;
    app.services
        .get_mut("claude")
        .unwrap()
        .provider
        .limits
        .state = State::Partial;
    let partial = ring(&app, 0);
    assert_eq!(partial.state, "일부 기록");
    assert!(partial.card.partial && partial.card.measured.is_none());
    assert_eq!(partial.card.limits[0].used_percent, Some(95.));
    assert!(partial.card.device_tokens.is_none());
    app.services.get_mut("claude").unwrap().provider.limits = Default::default();
    assert!(ring(&app, 0).card.device_tokens.is_none());
    app.prefs.limits_disabled.push("claude".into());
    assert_eq!(ring(&app, 0).card.device_tokens, Some(1_235));
    for state in [State::Partial, State::Stale, State::Loading, State::Error] {
        let provider = &mut app.services.get_mut("claude").unwrap().provider;
        provider.local_usage.as_mut().unwrap().state = state;
        let local = ring(&app, 0);
        assert_eq!(
            local.state,
            if state.readable() {
                "기기 사용량만 표시"
            } else {
                "오늘 토큰 미확인"
            }
        );
        assert_eq!(local.card.today.is_some(), state.readable());
        assert!(local.card.device_tokens.is_none());
    }
    assert!(app.stop());
}

#[test]
fn only_an_idle_device_only_card_explains_a_missing_token_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "codex");
    app.services.get_mut("codex").unwrap().provider.local_usage = None;
    assert_eq!(ring(&app, 0).used_percent, Some(95.));
    app.prefs.limits_disabled.push("codex".into());
    for (ko, pending, off, device) in [
        (
            true,
            "오늘 토큰 미확인",
            "계정 한도 조회 꺼짐",
            "기기 사용량만 표시",
        ),
        (
            false,
            "Today’s tokens unavailable",
            "Account limits off",
            "Device usage only",
        ),
    ] {
        app.prefs.ko = ko;
        let idle = ring(&app, 0);
        assert_eq!(idle.state, pending);
        assert_eq!(idle.detail, off);
        assert_eq!(idle.card.guidance.as_deref(), Some(off));
        assert!(idle.card.today.is_none() && idle.card.device_tokens.is_none());
        assert!(idle.card.refresh.is_some() && idle.used_percent.is_none());

        let job = app.services.get_mut("codex").unwrap().local_job.begin();
        let busy = ring(&app, 0);
        assert!(busy.card.refreshing);
        assert_eq!(busy.state, device);
        assert!(
            app.services
                .get_mut("codex")
                .unwrap()
                .local_job
                .complete(&job)
        );
    }
    app.services.get_mut("codex").unwrap().account_consent = true;
    assert_eq!(ring(&app, 0).state, "Finish ChatGPT history setup");
    app.services.get_mut("codex").unwrap().account_consent = false;
    app.prefs.visible = false;
    assert_eq!(ring(&app, 0).state, "Device usage only");
    assert!(app.stop());
}

#[test]
fn a_new_local_day_or_zone_retires_the_old_today_label_but_not_valid_limits() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "codex");
    for (as_of, zone) in [(MEASURED - 86_400, "UTC"), (MEASURED, "Asia/Seoul")] {
        let local = app
            .services
            .get_mut("codex")
            .unwrap()
            .provider
            .local_usage
            .as_mut()
            .unwrap();
        local.periods_as_of = Timestamp::from_second(as_of).unwrap();
        local.time_zone_identifier = zone.into();
        for device_only in [false, true] {
            app.prefs.limits_disabled = if device_only {
                vec!["codex".into()]
            } else {
                vec![]
            };
            let current = ring(&app, 0);
            assert!(current.card.today.is_none() && current.card.accessible_today().is_none());
            assert_eq!(current.card.limits.is_empty(), device_only);
            assert_eq!(current.used_percent.is_none(), device_only);
        }
    }
    assert!(app.stop());
}

#[test]
fn a_device_zero_requires_a_checked_day_and_readable_history_for_this_provider() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = fixture(&dir, "claude");
    app.prefs.limits_disabled.push("claude".into());
    let local = app
        .services
        .get_mut("claude")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap();
    local.totals.insert(Period::Today, Tokens::default());
    app.stats.entry("codex".into()).or_default().events = 10;
    app.stats.entry("claude".into()).or_default().events = 0;
    assert!(ring(&app, 0).card.today.is_none());
    app.stats.get_mut("claude").unwrap().events = 1;
    assert_eq!(ring(&app, 0).card.device_tokens, Some(0));
    app.stats.get_mut("claude").unwrap().unavailable = 1;
    assert!(ring(&app, 0).card.today.is_none());
    app.stats.get_mut("claude").unwrap().unavailable = 0;
    let local = app
        .services
        .get_mut("claude")
        .unwrap()
        .provider
        .local_usage
        .as_mut()
        .unwrap();
    local.updated_at = Timestamp::from_second(MEASURED - 86_400).ok();
    assert!(ring(&app, 0).card.today.is_none());
    assert!(app.stop());
}
