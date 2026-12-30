use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use block2::{DynBlock, RcBlock};
use coderim_presentation::focus::Authorization;
use coderim_presentation::{DesktopAction, Notification, NotificationSound, Section};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_app_kit::NSSound;
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAlertStyle, UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
    UNNotification, UNNotificationDefaultActionIdentifier,
    UNNotificationPresentationOptions as Options, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSetting, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::enqueue;

// Center callbacks may run off the main queue while removal is still pending.
// Share only revocation boundaries and live opaque quota serials. Account
// and provider identities stay in the desktop engine.
#[derive(Default)]
struct Revocations {
    all: AtomicU64,
    tasks: AtomicU64,
    limits: RwLock<BTreeSet<u64>>,
}

impl Revocations {
    fn withdrawn(&self, task: bool, serial: u64) -> bool {
        serial <= self.all.load(Ordering::Acquire)
            || task && serial <= self.tasks.load(Ordering::Acquire)
            || !task && !self.limits.read().is_ok_and(|live| live.contains(&serial))
    }
}

struct Binding {
    id: u64,
    prefix: String,
    revoked: Arc<Revocations>,
}

impl Binding {
    fn key(&self, note: &Notification) -> String {
        // Only opaque numeric identifiers cross into Notification Center.
        // The launch prefix prevents an old alert jumping to a reused serial.
        let action = match (note.task, note.activity) {
            (true, Some(serial)) => serial.to_string(),
            (true, None) => "task".to_owned(),
            (false, _) => "usage".to_owned(),
        };
        format!("{}{}.{}", self.prefix, note.serial, action)
    }
    fn action(&self, key: &str) -> Option<DesktopAction> {
        let (sequence, target) = key.strip_prefix(&self.prefix)?.split_once('.')?;
        let serial = sequence.parse::<u64>().ok()?;
        if self.revoked.withdrawn(target != "usage", serial) {
            return None;
        }
        if target == "usage" {
            Some(DesktopAction::OpenLimitAlert(serial))
        } else if target == "task" {
            Some(DesktopAction::OpenSection(Section::Usage))
        } else {
            let jump = target.parse::<u64>().ok()?;
            (serial == jump).then_some(DesktopAction::FocusSession(jump))
        }
    }
}

define_class!(
    // SAFETY: Notification Center can invoke this NSObject on any queue.
    // Binding is immutable, and all AppKit work is enqueued on the main queue.
    #[unsafe(super=NSObject)]
    #[name = "CodeRimRustNotificationDelegate"]
    #[ivars=Binding]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _: &UNUserNotificationCenter,
            notification: &UNNotification,
            finish: &DynBlock<dyn Fn(Options)>,
        ) {
            let key = notification.request().identifier().to_string();
            let options = if self.ivars().action(&key).is_some() {
                Options::List | Options::Banner | Options::Sound
            } else {
                Options::empty()
            };
            finish.call((options,));
        }
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn receive(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            finish: &DynBlock<dyn Fn()>,
        ) {
            // SAFETY: This UserNotifications constant is immutable and available
            // throughout the lifetime of the linked framework.
            let default = unsafe { UNNotificationDefaultActionIdentifier };
            if response.actionIdentifier().isEqualToString(default) {
                let key = response.notification().request().identifier().to_string();
                if let Some(action) = self.ivars().action(&key) {
                    enqueue(self.ivars().id, move |shell| {
                        if shell.can_navigate()
                            && shell.notifications.as_ref().is_some_and(|hub| {
                                hub.delegate.ivars().action(&key).as_ref() == Some(&action)
                            })
                        {
                            shell.dispatch(action);
                        }
                    });
                }
            }
            finish.call(());
        }
    }
);

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

mod removal;
use removal::{Removal, withdraw};

/// Authorization can take longer than a burst of completions. Keep each
/// notification bound to its original jump target and sound decision.
#[derive(Default)]
struct Delivery {
    generation: u64,
    waiting: VecDeque<(Instant, Notification, bool, u64)>,
    posted_through: u64,
    revoked: Arc<Revocations>,
    tasks_blocked: bool,
}
impl Delivery {
    fn enqueue(&mut self, note: Notification, sound: bool) -> Option<u64> {
        if (note.task && self.tasks_blocked) || self.revoked.withdrawn(note.task, note.serial) {
            return None;
        }
        let start = !self.waiting.iter().any(|item| item.3 == self.generation);
        // Match the engine's session jump table. Reserve two threshold
        // crossings and one recovery per service independently of tasks.
        let budget = if note.task {
            32
        } else {
            3 * coderim_contracts::catalog().len()
        };
        let same_class = |item: &(Instant, Notification, bool, u64)| item.1.task == note.task;
        if self.waiting.iter().filter(|item| same_class(item)).count() >= budget
            && let Some(i) = self.waiting.iter().position(same_class)
        {
            self.waiting.remove(i);
        }
        self.waiting
            .push_back((Instant::now(), note, sound, self.generation));
        start.then_some(self.generation)
    }
    fn finish(&mut self, generation: u64, granted: bool) -> Vec<(Notification, bool)> {
        let (completed, remaining): (VecDeque<_>, VecDeque<_>) = self
            .waiting
            .drain(..)
            .partition(|item| item.3 == generation);
        self.waiting = remaining;
        completed
            .into_iter()
            .filter_map(|(at, note, sound, _)| {
                (granted
                    && at.elapsed() < Duration::from_secs(90)
                    && !self.revoked.withdrawn(note.task, note.serial))
                .then_some((note, sound))
            })
            .collect()
    }
    fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.waiting.clear();
        self.revoked
            .all
            .store(self.posted_through, Ordering::Release);
    }
    fn allow_limits(&mut self, live: &BTreeSet<u64>) -> Vec<u64> {
        let pending = self.waiting.iter().any(|item| item.3 == self.generation);
        self.waiting
            .retain(|(_, note, _, _)| note.task || live.contains(&note.serial));
        // A permission reply from a fully withdrawn batch cannot consume
        // a later batch. Keep the same generation for surviving tasks.
        if pending && !self.waiting.iter().any(|item| item.3 == self.generation) {
            self.generation = self.generation.wrapping_add(1);
        }
        let mut previous = self
            .revoked
            .limits
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let removed = previous.difference(live).copied().collect();
        previous.clone_from(live);
        removed
    }

    fn allow_tasks(&mut self, enabled: bool) -> Option<Removal> {
        let blocked = !enabled;
        if self.tasks_blocked == blocked {
            return None;
        }
        self.tasks_blocked = blocked;
        if enabled {
            return None;
        }
        self.waiting.retain(|(_, note, _, _)| !note.task);
        self.generation = self.generation.wrapping_add(1);
        self.revoked
            .tasks
            .store(self.posted_through, Ordering::Release);
        Some(Removal::Tasks(self.posted_through))
    }
}
pub(super) struct Hub {
    queue: RefCell<Delivery>,
    delegate: Retained<Delegate>,
    registered: bool,
    status_request: std::cell::Cell<u64>,
    pub(super) authorization: std::cell::Cell<Authorization>,
    playing: RefCell<Option<Retained<NSSound>>>,
}

fn load_sound(file: &std::path::Path) -> Option<Retained<NSSound>> {
    NSSound::initWithContentsOfFile_byReference(
        NSSound::alloc(),
        &NSString::from_str(file.to_str()?),
        false,
    )
}

/// Resolve local playback first. Banner permission can be denied, delayed,
/// or unavailable when running an unbundled CLI build.
fn route(note: &Notification, mut play: impl FnMut(&str) -> bool) -> Option<bool> {
    let fallback = match &note.sound {
        NotificationSound::Silent => false,
        NotificationSound::System => true,
        NotificationSound::NeedsInput(name) | NotificationSound::Finished(name) => {
            let default = if matches!(note.sound, NotificationSound::NeedsInput(_)) {
                "Funk"
            } else {
                "Glass"
            };
            !(play(name) || (name != default && play(default)))
        }
    };
    note.banner.then_some(fallback)
}

fn authorization(
    status: UNAuthorizationStatus,
    setting: UNNotificationSetting,
    style: UNAlertStyle,
) -> Authorization {
    match status {
        UNAuthorizationStatus::NotDetermined => Authorization::Ask,
        UNAuthorizationStatus::Denied => Authorization::Denied,
        UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional => {
            if setting == UNNotificationSetting::Enabled && style != UNAlertStyle::None {
                Authorization::Allowed
            } else {
                Authorization::NoBanners
            }
        }
        _ => Authorization::Unknown,
    }
}

impl Hub {
    pub(super) fn install(id: u64, smoke: bool, task_banners: bool) -> Option<Self> {
        if smoke {
            return None;
        }
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let queue = Delivery {
            tasks_blocked: !task_banners,
            ..Default::default()
        };
        let binding = Binding {
            id,
            prefix: format!("coderim.{epoch}.{id}."),
            revoked: queue.revoked.clone(),
        };
        let obj = Delegate::alloc().set_ivars(binding);
        // SAFETY: NSObject's designated initializer takes no arguments.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(obj), init] };
        let registered = NSBundle::mainBundle().bundleIdentifier().is_some();
        if registered {
            UNUserNotificationCenter::currentNotificationCenter()
                .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Removal::OlderLaunch.apply(&delegate.ivars().prefix);
        }
        Some(Self {
            delegate,
            registered,
            status_request: std::cell::Cell::new(0),
            authorization: Default::default(),
            queue: RefCell::new(queue),
            playing: RefCell::default(),
        })
    }
    /// Read the OS state without prompting. A stale callback must never roll
    /// back a later selection in System Settings or interrupt a native sheet.
    pub(super) fn read_status(&self) {
        if !self.registered {
            return;
        }
        let id = self.delegate.ivars().id;
        let serial = self.status_request.get().wrapping_add(1);
        self.status_request.set(serial);
        let callback = RcBlock::new(move |settings: std::ptr::NonNull<UNNotificationSettings>| {
            // SAFETY: The framework owns this non-null object for this callback.
            let settings = unsafe { settings.as_ref() };
            let notifications = authorization(
                settings.authorizationStatus(),
                settings.alertSetting(),
                settings.alertStyle(),
            );
            enqueue(id, move |shell| {
                if let Some(hub) = &shell.notifications
                    && hub.status_request.get() == serial
                {
                    hub.authorization.set(notifications);
                    shell.publish_host_status();
                }
            });
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&callback);
    }

    pub(super) fn detach(&self) {
        self.invalidate();
        if self.registered {
            UNUserNotificationCenter::currentNotificationCenter().setDelegate(None);
        }
        self.playing.borrow_mut().take();
    }
    pub(super) fn play(&self, name: &str) -> bool {
        if let Some(path) = crate::chime::path(name)
            && let Some(sound) = load_sound(&path)
            && sound.play()
        {
            self.playing.replace(Some(sound));
            true
        } else {
            false
        }
    }
    pub(super) fn deliver(&self, note: Notification) {
        // An old frame can be in transit when the UI disables task banners.
        // A new sound-only task still follows the independent chime setting.
        {
            let queue = self.queue.borrow();
            if (note.task && note.banner && queue.tasks_blocked)
                || !note.task && queue.revoked.withdrawn(false, note.serial)
            {
                return;
            }
        }
        let Some(system_sound) = route(&note, |name| self.play(name)) else {
            return;
        };
        if !self.registered {
            return;
        }
        let Some(generation) = self.queue.borrow_mut().enqueue(note, system_sound) else {
            return;
        };
        self.authorize(Some(generation));
    }

    pub(super) fn request_access(&self) {
        if self.registered && self.authorization.get() == Authorization::Ask {
            self.authorize(None);
        }
    }

    fn authorize(&self, generation: Option<u64>) {
        let id = self.delegate.ivars().id;
        let callback = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            let allowed = granted.as_bool() && error.is_null();
            enqueue(id, move |shell| {
                let Some(hub) = &shell.notifications else {
                    return;
                };
                hub.read_status();
                let Some(generation) = generation else {
                    return;
                };
                let waiting = hub.queue.borrow_mut().finish(generation, allowed);
                for (note, sound) in waiting {
                    hub.post(note, sound);
                }
            });
        });
        let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(options, &callback);
    }
    fn post(&self, note: Notification, system_sound: bool) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&note.title));
        content.setBody(&NSString::from_str(&note.body));
        if system_sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let key = self.delegate.ivars().key(&note);
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&key),
            &content,
            None,
        );
        let mut queue = self.queue.borrow_mut();
        let (task, serial) = (note.task, note.serial);
        queue.posted_through = queue.posted_through.max(serial);
        let revoked = queue.revoked.clone();
        drop(queue);
        let done = RcBlock::new(move |error: *mut NSError| {
            if error.is_null() && revoked.withdrawn(task, serial) {
                withdraw([key.clone()]);
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
    pub(super) fn invalidate(&self) {
        self.queue.borrow_mut().clear();
    }
    pub(super) fn allow_limits(&self, live: &BTreeSet<u64>) {
        let removed = self.queue.borrow_mut().allow_limits(live);
        if self.registered && !removed.is_empty() {
            let prefix = &self.delegate.ivars().prefix;
            withdraw(
                removed
                    .into_iter()
                    .map(|serial| format!("{prefix}{serial}.usage")),
            );
        }
    }

    pub(super) fn allow_tasks(&self, enabled: bool) {
        let removal = self.queue.borrow_mut().allow_tasks(enabled);
        if let Some(removal) = removal
            && self.registered
        {
            removal.apply(&self.delegate.ivars().prefix);
        }
    }
}

/// Load the two existing macOS UI sounds without playing them. No notification
/// registration, permission sheet or system volume change in self-test mode.
pub(super) fn verify() -> bool {
    let binding = Binding {
        id: 1,
        prefix: "test.4.".into(),
        revoked: Arc::default(),
    };
    binding.revoked.limits.write().unwrap().insert(5);
    let note = Notification {
        task: true,
        activity: Some(42),
        banner: true,
        serial: 42,
        title: "private-title".into(),
        body: "private-body".into(),
        sound: NotificationSound::NeedsInput("Funk".into()),
    };
    let key = binding.key(&note);
    binding.action(&key) == Some(DesktopAction::FocusSession(42))
        && binding.action("test.3.5.42").is_none()
        && binding.action("test.4.5.usage") == Some(DesktopAction::OpenLimitAlert(5))
        && binding.action("test.4.6.usage").is_none()
        && !key.contains("private")
        && ["Funk.aiff", "Glass.aiff"].into_iter().all(|name| {
            load_sound(&std::path::Path::new("/System/Library/Sounds").join(name))
                .is_some_and(|sound| sound.duration() > 0.)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_preserves_live_targets_and_discards_late_private_callbacks() {
        let mut queue = Delivery::default();
        let note = |serial| Notification {
            task: true,
            serial,
            activity: Some(serial),
            title: "sample".into(),
            body: String::new(),
            banner: true,
            sound: NotificationSound::Silent,
        };
        assert_eq!(queue.enqueue(note(1), true), Some(0));
        for i in 2..=35 {
            assert_eq!(queue.enqueue(note(i), false), None);
        }
        let items = queue.finish(0, true);
        assert_eq!(items.len(), 32);
        assert_eq!(items[0].0.activity, Some(4));
        assert_eq!(items[31].0.activity, Some(35));
        assert!(items.iter().all(|(_, sound)| !*sound));
        queue.enqueue(note(36), true);
        queue.posted_through = 36;
        queue.clear();
        assert_eq!(queue.enqueue(note(37), false), Some(1));
        assert!(queue.finish(0, true).is_empty());
        assert_eq!(queue.finish(1, true), [(note(37), false)]);
        queue.enqueue(note(38), true);
        assert!(queue.finish(1, false).is_empty());
        queue.enqueue(note(39), true);
        queue.waiting[0].0 -= Duration::from_secs(91);
        assert!(queue.finish(1, true).is_empty());
    }

    #[test]
    fn a_chime_needs_no_banner_and_never_doubles_a_granted_banner() {
        for (sound, expected) in [
            (NotificationSound::Finished("Blow".into()), "Blow"),
            (NotificationSound::NeedsInput("Ping".into()), "Ping"),
        ] {
            for banner in [false, true] {
                let note = Notification {
                    task: true,
                    activity: None,
                    serial: 2,
                    banner,
                    sound: sound.clone(),
                    title: String::new(),
                    body: String::new(),
                };
                let mut played = Vec::new();
                let result = route(&note, |name| {
                    played.push(name.to_owned());
                    true
                });
                assert_eq!(played, [expected]);
                assert_eq!(result, banner.then_some(false));
            }
        }
    }

    #[test]
    fn a_removed_sound_uses_its_original_tone_and_system_fallback_only_on_failure() {
        let mut note = Notification {
            task: true,
            activity: None,
            serial: 1,
            banner: true,
            sound: NotificationSound::NeedsInput("Removed".into()),
            title: String::new(),
            body: String::new(),
        };
        let mut requests = Vec::new();
        assert_eq!(
            route(&note, |name| {
                requests.push(name.to_string());
                name == "Funk"
            }),
            Some(false)
        );
        assert_eq!(requests, ["Removed", "Funk"]);
        assert_eq!(route(&note, |_| false), Some(true));
        note.sound = NotificationSound::System;
        assert_eq!(route(&note, |_| unreachable!()), Some(true));
        note.sound = NotificationSound::Silent;
        assert_eq!(route(&note, |_| unreachable!()), Some(false));
    }
}

#[cfg(test)]
mod revocation;
