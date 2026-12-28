//! Explorer's v4 balloon callbacks identify the tray icon, not the message.
//! Hand out one at a time so a click cannot pick a newer session by mistake.
use crate::model::text;
use coderim_presentation::{DesktopAction, Notification, NotificationSound, Section};
use std::collections::VecDeque;

const MAX_PENDING: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sound {
    Shell,
    Silent,
    NeedsInput,
    Finished,
}

pub(crate) struct Balloon {
    pub title: String,
    pub body: String,
    pub sound: Sound,
    target: Option<u64>,
}

struct Active {
    target: Option<u64>,
    sound: Sound,
    shown: bool,
}

#[derive(Default)]
pub(crate) struct Queue {
    serial: Option<u64>,
    current: Option<Active>,
    waiting: VecDeque<Balloon>,
}

impl Queue {
    pub fn enqueue(&mut self, note: &Notification, private: bool, ko: bool) {
        if self.serial.is_some_and(|latest| note.serial <= latest) {
            return;
        }
        self.serial = Some(note.serial);
        if self.waiting.len() == MAX_PENDING {
            self.waiting.pop_front();
        }
        let activity = if private { None } else { note.activity };
        let sound = match note.sound {
            NotificationSound::Silent => Sound::Silent,
            NotificationSound::System => Sound::Shell,
            NotificationSound::NeedsInput(_) => Sound::NeedsInput,
            NotificationSound::Finished(_) => Sound::Finished,
        };
        self.waiting.push_back(Balloon {
            title: if private {
                "CodeRim".into()
            } else {
                note.title.clone()
            },
            body: if private {
                text(ko, "Open CodeRim for details", "CodeRim에서 확인하세요").into()
            } else {
                note.body.clone()
            },
            sound,
            target: activity,
        });
    }

    pub fn reserve(&mut self) -> Option<Balloon> {
        if self.current.is_some() {
            return None;
        }
        let next = self.waiting.pop_front()?;
        self.current = Some(Active {
            target: next.target,
            sound: next.sound,
            shown: false,
        });
        Some(next)
    }

    /// Quiet-time suppression does not produce a SHOW event. Play the
    /// activity chime exactly once only when Explorer shows the balloon.
    pub fn shown(&mut self) -> Sound {
        let Some(active) = &mut self.current else {
            return Sound::Silent;
        };
        if active.shown {
            return Sound::Silent;
        }
        active.shown = true;
        active.sound
    }

    pub fn dismiss(&mut self, clicked: bool, private: bool) -> Option<DesktopAction> {
        let active = self.current.take()?;
        if !clicked {
            return None;
        }
        Some(match active.target {
            Some(serial) if active.shown && !private => DesktopAction::FocusSession(serial),
            _ => DesktopAction::OpenSection(Section::Usage),
        })
    }

    /// Drop old labels and targets on screen-sharing or Explorer changes.
    /// Remember the serial so a redraw never replays a discarded alert.
    pub fn clear(&mut self) -> bool {
        self.waiting.clear();
        self.current.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(serial: u64, waiting: bool) -> Notification {
        Notification {
            task: true,
            serial,
            banner: true,
            activity: Some(serial + 100),
            sound: if waiting {
                NotificationSound::NeedsInput("Funk".into())
            } else {
                NotificationSound::Finished("Glass".into())
            },
            title: "private service".into(),
            body: "private conversation".into(),
        }
    }

    #[test]
    fn callbacks_are_bound_to_the_shown_balloon_and_chime_once() {
        let mut q = Queue::default();
        q.enqueue(&note(1, true), false, false);
        q.enqueue(&note(2, false), false, false);
        q.enqueue(&note(2, false), false, false);
        let first = q.reserve().unwrap();
        assert_eq!(first.title, "private service");
        assert_eq!(first.body, "private conversation");
        assert!(q.reserve().is_none());
        assert_eq!(q.shown(), Sound::NeedsInput);
        assert_eq!(q.shown(), Sound::Silent);
        assert_eq!(
            q.dismiss(true, false),
            Some(DesktopAction::FocusSession(101))
        );
        let second = q.reserve().unwrap();
        assert_eq!(second.sound, Sound::Finished);
        assert_eq!(q.shown(), Sound::Finished);
        assert_eq!(
            q.dismiss(true, false),
            Some(DesktopAction::FocusSession(102))
        );
        assert!(q.reserve().is_none());
        assert!(q.dismiss(true, false).is_none());
    }

    #[test]
    fn suppression_and_screen_sharing_never_restore_old_targets() {
        let mut q = Queue::default();
        q.enqueue(&note(1, false), false, false);
        let _ = q.reserve().unwrap();
        q.enqueue(&note(2, true), false, false);
        assert!(q.clear());
        assert_eq!(q.shown(), Sound::Silent);
        assert!(q.dismiss(true, false).is_none());
        q.enqueue(&note(2, true), false, false);
        assert!(q.reserve().is_none());
        q.enqueue(&note(3, true), true, true);
        let redacted = q.reserve().unwrap();
        assert_eq!(redacted.title, "CodeRim");
        assert!(!redacted.body.contains("private"));
        assert_eq!(q.shown(), Sound::NeedsInput);
        assert_eq!(
            q.dismiss(true, false),
            Some(DesktopAction::OpenSection(Section::Usage))
        );
        let quiet = Notification {
            sound: NotificationSound::Silent,
            ..note(4, true)
        };
        q.enqueue(&quiet, false, false);
        assert_eq!(q.reserve().unwrap().sound, Sound::Silent);
        assert_eq!(q.shown(), Sound::Silent);
        assert_eq!(
            q.dismiss(true, true),
            Some(DesktopAction::OpenSection(Section::Usage))
        );
        q.enqueue(&note(5, false), false, false);
        let _ = q.reserve();
        assert!(q.dismiss(false, false).is_none());
        assert_eq!(q.shown(), Sound::Silent);
    }

    #[test]
    fn queue_is_bounded_and_an_unseen_notification_cannot_jump() {
        let mut q = Queue::default();
        for serial in 0..40 {
            q.enqueue(&note(serial, false), false, false);
        }
        assert_eq!(q.waiting.len(), MAX_PENDING);
        let _ = q.reserve();
        assert_eq!(
            q.dismiss(true, false),
            Some(DesktopAction::OpenSection(Section::Usage))
        );
        assert!(!q.clear());
        assert!(q.reserve().is_none());
    }
}
