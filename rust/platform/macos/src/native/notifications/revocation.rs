//! Pure queue and identifier tests only. Never call Notification Center.
use super::*;

fn message(serial: u64, task: bool) -> Notification {
    Notification {
        task,
        activity: task.then_some(serial),
        serial,
        title: "private".into(),
        body: String::new(),
        banner: true,
        sound: NotificationSound::Silent,
    }
}

#[test]
fn invalidation_revokes_prior_actions_even_after_the_jump_table_wraps() {
    let mut delivery = Delivery::default();
    let binding = Binding {
        id: 7,
        prefix: "coderim.500.7.".into(),
        revoked: delivery.revoked.clone(),
    };
    delivery.allow_limits(&(2..=150).step_by(2).collect());
    let mut keys = Vec::new();
    for serial in 1..=150 {
        let mut item = message(serial, serial % 2 == 1);
        if serial % 3 == 0 {
            item.activity = None;
        }
        delivery.posted_through = serial;
        let key = binding.key(&item);
        assert!(!key.contains("private"));
        assert!(binding.action(&key).is_some());
        keys.push(key);
    }
    delivery.clear();
    for key in &keys {
        assert!(!Removal::OlderLaunch.matches(&binding.prefix, key));
        assert!(binding.action(key).is_none());
    }
    assert!(delivery.revoked.withdrawn(true, 1) && delivery.revoked.withdrawn(false, 150));
    assert!(!delivery.revoked.withdrawn(true, 151));
    assert!(binding.action(&binding.key(&message(151, true))).is_some());
    for key in [
        "coderim.10.1.3.2",
        "coderim.100.2.33.usage",
        "coderim.90.2.5.task",
    ] {
        assert!(Removal::OlderLaunch.matches(&binding.prefix, key));
        assert!(binding.action(key).is_none());
    }
    for key in [
        "other.1.9.2.3",
        "coderim.500.7.1.extra",
        "coderim.a.9.2.3",
        "coderim.1.2.3.4.5",
        "coderim.500.7",
    ] {
        assert!(!Removal::OlderLaunch.matches(&binding.prefix, key));
    }
}

#[test]
fn task_block_drops_only_pending_and_posted_task_banners() {
    let mut queue = Delivery::default();
    let binding = Binding {
        id: 2,
        prefix: "coderim.500.2.".into(),
        revoked: queue.revoked.clone(),
    };
    assert_eq!(queue.enqueue(message(1, true), true), Some(0));
    let mut private = message(2, true);
    private.activity = None;
    assert_eq!(
        binding.action(&binding.key(&private)),
        Some(DesktopAction::OpenSection(Section::Usage))
    );
    assert_eq!(queue.enqueue(private.clone(), false), None);
    let quota = message(3, false);
    queue.allow_limits(&[3].into());
    assert_eq!(queue.enqueue(quota.clone(), true), None);
    queue.posted_through = 3;
    let scope = queue.allow_tasks(false).unwrap();
    assert!(scope.matches(&binding.prefix, &binding.key(&message(1, true))));
    assert!(scope.matches(&binding.prefix, &binding.key(&private)));
    assert!(!scope.matches(&binding.prefix, &binding.key(&quota)));
    assert!(!scope.matches(&binding.prefix, &binding.key(&message(4, true))));
    assert!(queue.revoked.withdrawn(true, 1));
    assert!(!queue.revoked.withdrawn(false, 3));
    assert_eq!(queue.enqueue(message(4, true), false), None);
    assert_eq!(
        binding.action(&binding.key(&quota)),
        Some(DesktopAction::OpenLimitAlert(3))
    );
    assert_eq!(queue.finish(0, true), [(quota, true)]);
    queue.allow_tasks(true);
    assert!(!queue.revoked.withdrawn(true, 5));
    assert!(queue.revoked.withdrawn(true, 1));
    assert!(binding.action(&binding.key(&private)).is_none());
    assert!(binding.action(&binding.key(&message(1, true))).is_none());
    assert_eq!(
        binding.action(&binding.key(&message(5, true))),
        Some(DesktopAction::FocusSession(5))
    );
}

#[test]
fn a_pre_opt_out_permission_reply_cannot_consume_a_new_task() {
    let mut queue = Delivery::default();
    let before = queue.enqueue(message(1, true), false).unwrap();
    queue.allow_tasks(false);
    queue.allow_tasks(true);
    let after = queue.enqueue(message(2, true), true).unwrap();
    assert!(queue.finish(before, true).is_empty());
    assert_eq!(queue.finish(after, true), [(message(2, true), true)]);
}

#[test]
fn every_providers_thresholds_and_recovery_survive_a_burst_of_tasks() {
    let mut queue = Delivery::default();
    let mut expected = Vec::new();
    let count = 3 * coderim_contracts::catalog().len() as u64;
    queue.allow_limits(&(1..=count).map(|id| id * 2).collect());
    for serial in 1..=count {
        let quota = message(serial * 2, false);
        expected.push((quota.clone(), true));
        queue.enqueue(quota, true);
        queue.enqueue(message(serial * 2 + 1, true), false);
    }
    let all = queue.finish(0, true);
    assert_eq!(all.iter().filter(|(n, _)| n.task).count(), 32);
    assert_eq!(
        all.into_iter().filter(|(n, _)| !n.task).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn older_permission_request_can_still_post_its_quota_but_never_a_new_task() {
    let mut delivery = Delivery::default();
    delivery.allow_limits(&[1].into());
    let before = delivery.enqueue(message(1, false), true).unwrap();
    delivery.enqueue(message(2, true), false);
    delivery.allow_tasks(false);
    delivery.allow_tasks(true);
    let after = delivery.enqueue(message(3, true), true).unwrap();
    assert_ne!(before, after);
    assert_eq!(delivery.finish(before, true), [(message(1, false), true)]);
    assert!(delivery.finish(before, true).is_empty());
    assert_eq!(delivery.finish(after, true), [(message(3, true), true)]);
    let binding = Binding {
        id: 1,
        prefix: "coderim.500.1.".into(),
        revoked: delivery.revoked.clone(),
    };
    assert!(binding.action("coderim.500.1.3.2").is_none());
    assert!(binding.action("coderim.500.1.3.3").is_some());
}

#[test]
fn banner_permission_is_distinct_from_the_task_switch() {
    use UNAlertStyle as Style;
    use UNAuthorizationStatus as Status;
    use UNNotificationSetting as Setting;
    for (status, setting, style, expected) in [
        (
            Status::NotDetermined,
            Setting::Disabled,
            Style::None,
            Authorization::Ask,
        ),
        (
            Status::Denied,
            Setting::Disabled,
            Style::None,
            Authorization::Denied,
        ),
        (
            Status::Authorized,
            Setting::Disabled,
            Style::Alert,
            Authorization::NoBanners,
        ),
        (
            Status::Authorized,
            Setting::Enabled,
            Style::None,
            Authorization::NoBanners,
        ),
        (
            Status::Authorized,
            Setting::Enabled,
            Style::Banner,
            Authorization::Allowed,
        ),
    ] {
        assert_eq!(authorization(status, setting, style), expected);
    }
}

#[test]
fn disconnect_during_authorization_withdraws_only_the_affected_limits_and_retires_old_clicks() {
    let mut delivery = Delivery::default();
    let binding = Binding {
        id: 3,
        prefix: "coderim.500.3.".into(),
        revoked: delivery.revoked.clone(),
    };
    let codex = message(101, false);
    let claude = message(102, false);
    let task = message(103, true);
    assert!(binding.action(&binding.key(&codex)).is_none());
    delivery.allow_limits(&[101, 102].into());
    let old = delivery.enqueue(codex.clone(), true).unwrap();
    delivery.enqueue(claude.clone(), true);
    delivery.enqueue(task.clone(), false);
    assert_eq!(
        binding.action(&binding.key(&codex)),
        Some(DesktopAction::OpenLimitAlert(101))
    );
    // Disconnect can invalidate both task targets and quotas in the same frame.
    delivery.allow_tasks(false);
    delivery.allow_tasks(true);
    assert_eq!(delivery.allow_limits(&[102].into()), [101]);
    assert_eq!(delivery.finish(old, true), [(claude.clone(), true)]);
    assert!(binding.action(&binding.key(&codex)).is_none());
    assert_eq!(
        binding.action(&binding.key(&claude)),
        Some(DesktopAction::OpenLimitAlert(102))
    );
    assert!(delivery.enqueue(codex.clone(), true).is_none());
    assert!(delivery.waiting.is_empty());
    // Revocation also covers posts in flight and stale clicks after re-adding.
    delivery.posted_through = 102;
    let later = delivery.enqueue(task.clone(), false).unwrap();
    assert_eq!(delivery.allow_limits(&[104].into()), [102]);
    assert!(binding.action(&binding.key(&claude)).is_none());
    assert!(binding.action(&binding.key(&codex)).is_none());
    assert!(!binding.revoked.withdrawn(false, 104));
    assert_eq!(delivery.finish(later, true), [(task, false)]);
}

#[test]
fn a_permission_reply_for_a_retracted_quota_does_not_complete_a_later_request() {
    let mut delivery = Delivery::default();
    delivery.allow_limits(&[1].into());
    let first = delivery.enqueue(message(1, false), true).unwrap();
    assert_eq!(delivery.allow_limits(&[2].into()), [1]);
    let second = delivery.enqueue(message(2, false), false).unwrap();
    assert_ne!(first, second);
    assert!(delivery.finish(first, false).is_empty());
    assert_eq!(delivery.finish(second, true), [(message(2, false), false)]);

    delivery.allow_limits(&[3].into());
    let pending = delivery.enqueue(message(3, false), false).unwrap();
    delivery.enqueue(message(4, true), true);
    delivery.allow_limits(&[5].into());
    assert!(delivery.enqueue(message(5, false), false).is_none());
    assert_eq!(
        delivery.finish(pending, true),
        [(message(4, true), true), (message(5, false), false)]
    );
}
