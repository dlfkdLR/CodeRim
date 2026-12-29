//! Notification Center retains banners beyond the short-lived session jump
//! table and even across restarts. Enumerate only this app's requests. Capture
//! a serial boundary so a delayed callback cannot remove newer notifications.
use super::{RcBlock, UNNotification, UNNotificationRequest, UNUserNotificationCenter};
use objc2_foundation::{NSArray, NSString};
use std::ptr::NonNull;

#[derive(Clone, Copy)]
pub(super) enum Removal {
    OlderLaunch,
    Privacy(u64),
    Tasks(u64),
}

impl Removal {
    pub(super) fn matches(self, prefix: &str, key: &str) -> bool {
        let mut parts = key.split('.');
        let (Some("coderim"), Some(epoch), Some(shell), Some(serial), Some(target), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return false;
        };
        let Ok(serial) = serial.parse::<u64>() else {
            return false;
        };
        if epoch.parse::<u128>().is_err()
            || shell.parse::<u64>().is_err()
            || (!matches!(target, "usage" | "task") && target.parse::<u64>().is_err())
        {
            return false;
        }
        let current = key.starts_with(prefix);
        match self {
            Self::OlderLaunch => !current,
            Self::Privacy(through) => !current || serial <= through,
            Self::Tasks(through) => current && target != "usage" && serial <= through,
        }
    }
    pub(super) fn apply(self, prefix: &str) {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let first = prefix.to_owned();
        let pending = RcBlock::new(move |items: NonNull<NSArray<UNNotificationRequest>>| {
            // SAFETY: UserNotifications owns this non-null array during the
            // callback. Only owned identifiers are used to withdraw requests.
            let list = unsafe { items.as_ref() };
            withdraw(
                list.iter()
                    .map(|item| item.identifier().to_string())
                    .filter(|key| self.matches(&first, key)),
            );
        });
        let second = prefix.to_owned();
        let delivered = RcBlock::new(move |items: NonNull<NSArray<UNNotification>>| {
            // SAFETY: The notification array is valid for this callback.
            let list = unsafe { items.as_ref() };
            withdraw(
                list.iter()
                    .map(|item| item.request().identifier().to_string())
                    .filter(|key| self.matches(&second, key)),
            );
        });
        center.getPendingNotificationRequestsWithCompletionHandler(&pending);
        center.getDeliveredNotificationsWithCompletionHandler(&delivered);
    }
}

pub(super) fn withdraw(keys: impl IntoIterator<Item = String>) {
    let ids = keys
        .into_iter()
        .map(|s| NSString::from_str(&s))
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return;
    }
    let ids = NSArray::from_retained_slice(&ids);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.removePendingNotificationRequestsWithIdentifiers(&ids);
    center.removeDeliveredNotificationsWithIdentifiers(&ids);
}
