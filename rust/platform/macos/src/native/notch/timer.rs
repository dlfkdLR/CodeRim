//! A queued main-thread callback owns a ticket, never a particular view.
//! Even two schedules at the same instant must not alias after a reset.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Deadline {
    serial: u64,
    due: f64,
}

impl Deadline {
    pub fn new(t: f64, delay: f64) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            due: t + delay,
        }
    }
    pub fn fire(self, slot: &Cell<Option<Self>>, t: f64) -> bool {
        if t < self.due || slot.get() != Some(self) {
            return false;
        }
        slot.set(None);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadlines_ignore_early_reentered_cross_window_and_recreated_panels() {
        for (delay, ms) in [(motion::CARD_GRACE, 250), (motion::FOLD_GRACE, 450)] {
            let old = Deadline::new(0., delay);
            let other = Deadline::new(0., delay);
            let first = Cell::new(Some(old));
            let second = Cell::new(Some(other));
            let early = f64::from(ms - 1) / 1000.;
            let now = f64::from(ms) / 1000.;
            assert!(!old.fire(&first, early));
            assert!(!old.fire(&second, now));
            first.set(None);
            assert!(!old.fire(&first, now));
            let reentry = Deadline::new(0., delay);
            first.set(Some(reentry));
            assert!(!old.fire(&first, now));
            assert!(reentry.fire(&first, now));
            assert!(!reentry.fire(&first, now + 1.));
            assert!(other.fire(&second, now));
            let fresh = Cell::new(Some(Deadline::new(0., delay)));
            assert!(!reentry.fire(&fresh, now + 10.));
        }
    }
}
