//! Explorer's v4 balloon callbacks identify the tray icon, not the message.
//! Hand out one at a time so a click cannot pick a newer session by mistake.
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
    pub fn enqueue(&mut self, note: &Notification) {
        if self.serial.is_some_and(|latest| note.serial <= latest) {
            return;
        }
        self.serial = Some(note.serial);
        if self.waiting.len() == MAX_PENDING {
            self.waiting.pop_front();
        }
        let sound = match note.sound {
            NotificationSound::Silent => Sound::Silent,
            NotificationSound::System => Sound::Shell,
            NotificationSound::NeedsInput(_) => Sound::NeedsInput,
            NotificationSound::Finished(_) => Sound::Finished,
        };
        self.waiting.push_back(Balloon {
            title: note.title.clone(),
            body: note.body.clone(),
            sound,
            target: note.activity,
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

    pub fn dismiss(&mut self, clicked: bool) -> Option<DesktopAction> {
        let active = self.current.take()?;
        if !clicked {
            return None;
        }
        Some(match active.target {
            Some(serial) if active.shown => DesktopAction::FocusSession(serial),
            _ => DesktopAction::OpenSection(Section::Usage),
        })
    }

    /// Drop old labels and targets when Explorer restarts.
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
        q.enqueue(&note(1, true));
        q.enqueue(&note(2, false));
        q.enqueue(&note(2, false));
        let first = q.reserve().unwrap();
        assert_eq!(first.title, "private service");
        assert_eq!(first.body, "private conversation");
        assert!(q.reserve().is_none());
        assert_eq!(q.shown(), Sound::NeedsInput);
        assert_eq!(q.shown(), Sound::Silent);
        assert_eq!(q.dismiss(true), Some(DesktopAction::FocusSession(101)));
        let second = q.reserve().unwrap();
        assert_eq!(second.sound, Sound::Finished);
        assert_eq!(q.shown(), Sound::Finished);
        assert_eq!(q.dismiss(true), Some(DesktopAction::FocusSession(102)));
        assert!(q.reserve().is_none());
        assert!(q.dismiss(true).is_none());
    }

    #[test]
    fn clearing_old_targets_preserves_new_notifications() {
        let mut q = Queue::default();
        q.enqueue(&note(1, false));
        let _ = q.reserve().unwrap();
        q.enqueue(&note(2, true));
        assert!(q.clear());
        assert_eq!(q.shown(), Sound::Silent);
        assert!(q.dismiss(true).is_none());
        q.enqueue(&note(2, true));
        assert!(q.reserve().is_none());
        q.enqueue(&note(3, true));
        let next = q.reserve().unwrap();
        assert_eq!(next.title, "private service");
        assert_eq!(next.body, "private conversation");
        assert_eq!(q.shown(), Sound::NeedsInput);
        assert_eq!(q.dismiss(true), Some(DesktopAction::FocusSession(103)));
        let quiet = Notification {
            sound: NotificationSound::Silent,
            ..note(4, true)
        };
        q.enqueue(&quiet);
        assert_eq!(q.reserve().unwrap().sound, Sound::Silent);
        assert_eq!(q.shown(), Sound::Silent);
        assert_eq!(q.dismiss(true), Some(DesktopAction::FocusSession(104)));
        q.enqueue(&note(5, false));
        let _ = q.reserve();
        assert!(q.dismiss(false).is_none());
        assert_eq!(q.shown(), Sound::Silent);
    }

    #[test]
    fn queue_is_bounded_and_an_unseen_notification_cannot_jump() {
        let mut q = Queue::default();
        for serial in 0..40 {
            q.enqueue(&note(serial, false));
        }
        assert_eq!(q.waiting.len(), MAX_PENDING);
        let _ = q.reserve();
        assert_eq!(
            q.dismiss(true),
            Some(DesktopAction::OpenSection(Section::Usage))
        );
        assert!(!q.clear());
        assert!(q.reserve().is_none());
    }
}
