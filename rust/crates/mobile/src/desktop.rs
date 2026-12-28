use std::collections::VecDeque;

use coderim_contracts::{Profile, Snapshot as Companion};
use jiff::{Timestamp, tz::TimeZone};

use crate::{
    Credential, Endpoint, Error, Offer, PairingLink, Relay, Result, Session, Snapshot, Transport,
    model::clean,
    timestamp,
    transport::{Acknowledgement, Label},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    OfferReady,
    Connected,
    Renamed,
    Published,
    Disconnected,
    Expired,
    Unconfirmed,
    Failed(Error),
}

enum Work {
    Start(Endpoint, Label, Timestamp),
    Poll(PairingLink),
    Rename(Credential, Label),
    Share(Credential, Snapshot),
    Revoke(Credential, bool),
    Timeout,
}
enum Done {
    Start(Result<Offer>),
    Poll(Result<Option<Credential>>),
    Rename(Result<String>),
    Share(Result<(Snapshot, Acknowledgement)>),
    Revoke(Result<()>, bool),
}
/// Opaque one-shot job. Move to a worker, then return its completion to the
/// owner. Credentials and snapshot contents are never included in Debug.
#[must_use]
pub struct Job {
    id: u64,
    work: Work,
}
#[must_use]
pub struct Completion {
    id: u64,
    done: Done,
}
impl Job {
    pub fn is_snapshot(&self) -> bool {
        matches!(self.work, Work::Share(..))
    }
    pub fn is_revocation(&self) -> bool {
        matches!(self.work, Work::Revoke(..))
    }
    pub fn run<T: Transport>(self, relay: &Relay<T>) -> Completion {
        let done = match self.work {
            Work::Start(endpoint, name, now) => Done::Start(relay.start(endpoint, name, now)),
            Work::Poll(link) => Done::Poll(relay.poll(link)),
            Work::Rename(c, label) => Done::Rename(relay.rename(&c, &label).map(|_| label.name)),
            Work::Share(c, body) => Done::Share(relay.publish(&c, &body).map(|ack| (body, ack))),
            Work::Revoke(c, explicit) => Done::Revoke(relay.revoke(&c), explicit),
            Work::Timeout => Done::Poll(Err(Error::Expired)),
        };
        Completion { id: self.id, done }
    }
}

pub struct Desktop {
    profile: Profile,
    label: Label,
    serial: u64,
    running: Option<u64>,
    starting: Option<Endpoint>,
    offer: Option<Offer>,
    poll_due: f64,
    credential: Option<Credential>,
    named: Option<String>,
    rename_due: f64,
    sample_due: f64,
    titles_allowed: bool,
    latest: Option<(Snapshot, Timestamp)>,
    heartbeat: f64,
    notice: Option<String>,
    // Cancel invalidates the outstanding serial. A late grant is never stored,
    // and is independently revoked on the next tick.
    revocations: VecDeque<(Credential, bool)>,
}
impl Desktop {
    pub fn new(profile: Profile, name: &str) -> Self {
        Self {
            profile,
            label: label(profile, name),
            serial: 0,
            running: None,
            starting: None,
            offer: None,
            credential: None,
            named: None,
            latest: None,
            notice: None,
            heartbeat: 300.,
            poll_due: 0.,
            rename_due: 0.,
            sample_due: 0.,
            titles_allowed: false,
            revocations: VecDeque::new(),
        }
    }
    pub fn name(&self) -> &str {
        &self.label.name
    }
    pub fn set_name(&mut self, name: &str) {
        self.label = label(self.profile, name);
        self.rename_due = 0.;
    }
    pub fn is_connected(&self) -> bool {
        self.credential.is_some()
    }
    pub fn is_pairing(&self) -> bool {
        self.starting.is_some()
    }
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }
    pub fn credential(&self) -> Option<&Credential> {
        self.credential.as_ref()
    }
    /// Re-evaluate immediately after account changes or local deletion.
    /// A prior queued snapshot must not replace the new account projection.
    pub fn invalidate_projection(&mut self) {
        self.latest = None;
        self.sample_due = 0.;
    }
    pub fn needs_source(&self, now: Timestamp, share_titles: bool) -> bool {
        self.is_connected()
            && !self.is_busy()
            && (timestamp(now) >= self.sample_due || self.titles_allowed && !share_titles)
    }
    pub fn last_sent_at(&self) -> Option<Timestamp> {
        self.latest.as_ref().map(|(_, t)| *t)
    }
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
    pub fn start(&mut self, endpoint: Endpoint) -> Result<()> {
        if self.is_connected() || self.is_pairing() {
            return Err(Error::Busy);
        }
        self.starting = Some(endpoint);
        self.poll_due = 0.;
        Ok(())
    }
    pub fn cancel(&mut self) {
        if self.starting.take().is_some() {
            self.offer = None;
            self.running = None;
        }
    }
    /// Restore only when persistent pairing is enabled. A nominally expired
    /// token is valid until the relay responds with an actual 401.
    pub fn restore(&mut self, credential: Credential) {
        self.clear();
        self.credential = Some(credential);
    }
    fn clear(&mut self) {
        self.running = None;
        self.credential = None;
        self.starting = None;
        self.offer = None;
        self.notice = None;
        self.latest = None;
        self.named = None;
        self.heartbeat = 300.;
        self.rename_due = 0.;
        self.sample_due = 0.;
        self.titles_allowed = false;
    }
    /// Clear the local vault and paired flag as soon as this is called. Keep
    /// ticking while disconnected so the queued server cleanup can finish.
    pub fn disconnect(&mut self) {
        if let Some(c) = self.credential.take() {
            self.revocations.push_back((c, true));
        }
        self.clear();
    }

    fn issue(&mut self, work: Work) -> Job {
        self.serial = self.serial.wrapping_add(1);
        self.running = Some(self.serial);
        Job {
            id: self.serial,
            work,
        }
    }
    /// Drain only server removals on shutdown. Do not start new connections.
    pub fn next_revocation(&mut self) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        while let Some((c, explicit)) = self.revocations.pop_front() {
            if Some(&c) != self.credential.as_ref() {
                return Some(self.issue(Work::Revoke(c, explicit)));
            }
        }
        None
    }

    /// Replace an obsolete disclosure after draining the ordinary queue.
    /// No pairing, renaming, activity titles or sessions are allowed on exit.
    pub fn final_redaction(
        &mut self,
        source: &Companion,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Job> {
        if self.is_busy() {
            return None;
        }
        let credential = self.credential.clone()?;
        let body = Snapshot::project(source, self.profile, &[], false, now, zone);
        Some(self.issue(Work::Share(credential, body)))
    }

    /// Poll this on each engine tick and after completions, including when the
    /// notch is hidden. No network or device monitoring starts before opt-in.
    pub fn next(
        &mut self,
        now: Timestamp,
        source: Option<&Companion>,
        sessions: &[Session],
        share_titles: bool,
        zone: &TimeZone,
    ) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        let at = timestamp(now);
        if let Some(job) = self.next_revocation() {
            return Some(job);
        }
        if let Some(endpoint) = &self.starting {
            let work = match &self.offer {
                None => Work::Start(endpoint.clone(), self.label.clone(), now),
                Some(offer) if offer.expired(now) => Work::Timeout,
                Some(_) if at < self.poll_due => return None,
                Some(offer) => Work::Poll(offer.link.clone()),
            };
            return Some(self.issue(work));
        }
        let c = self.credential.as_ref()?;
        if self.named.as_ref() != Some(&self.label.name) && at >= self.rename_due {
            return Some(self.issue(Work::Rename(c.clone(), self.label.clone())));
        }
        let source = source?;
        let redact_now = self.titles_allowed && !share_titles;
        self.titles_allowed = share_titles;
        if at < self.sample_due && !redact_now {
            return None;
        }
        self.sample_due = at + 15.;
        let body = Snapshot::project(source, self.profile, sessions, share_titles, now, zone);
        if let Some((previous, then)) = &self.latest
            && at - timestamp(*then) < self.heartbeat
            && body.same_content(previous)
        {
            return None;
        }
        Some(self.issue(Work::Share(c.clone(), body)))
    }

    /// On Connected, persist credential().to_storage() in the vault before
    /// asking for more work. If that fails disconnect immediately to revoke.
    pub fn complete(&mut self, completion: Completion, now: Timestamp) -> Event {
        if self.running != Some(completion.id) {
            if let Done::Poll(Ok(Some(late))) = completion.done
                && Some(&late) != self.credential.as_ref()
            {
                self.revocations.push_back((late, false));
            }
            return Event::None;
        }
        self.running = None;
        let at = timestamp(now);
        if self.offer.as_ref().is_some_and(|offer| offer.expired(now))
            && matches!(&completion.done, Done::Poll(_))
        {
            if let Done::Poll(Ok(Some(late))) = completion.done {
                self.revocations.push_back((late, false));
            }
            self.clear();
            return Event::Expired;
        }
        match completion.done {
            Done::Start(Ok(offer)) if !offer.expired(now) => {
                self.offer = Some(offer);
                Event::OfferReady
            }
            Done::Start(Ok(_) | Err(Error::Expired))
            | Done::Poll(Err(Error::Expired))
            | Done::Rename(Err(Error::Expired))
            | Done::Share(Err(Error::Expired)) => {
                self.clear();
                Event::Expired
            }
            Done::Start(Err(error)) => {
                self.clear();
                Event::Failed(error)
            }
            Done::Poll(Ok(None)) => {
                self.poll_due = at + 1.;
                Event::None
            }
            Done::Poll(Ok(Some(c))) => {
                if c.expires_at <= at || c.expires_at > at + 366. * 86_400. {
                    self.clear();
                    self.revocations.push_back((c, false));
                    return Event::Expired;
                }
                self.restore(c);
                Event::Connected
            }
            Done::Poll(Err(error)) => {
                if matches!(error, Error::Offline | Error::Rejected(429 | 500..=599)) {
                    self.poll_due = at + 3.;
                } else {
                    self.clear();
                }
                Event::Failed(error)
            }
            Done::Rename(Ok(name)) => {
                self.named = Some(name);
                Event::Renamed
            }
            Done::Rename(Err(error)) => {
                self.rename_due = at + 15.;
                Event::Failed(error)
            }
            Done::Share(Err(error)) => {
                self.sample_due = at + 15.;
                Event::Failed(error)
            }
            Done::Share(Ok((body, ack))) => {
                self.latest = Some((body, now));
                self.heartbeat = ack.interval.unwrap_or(300.).clamp(60., 3600.);
                self.notice = ack.notice.map(|s| clean(&s, 256)).filter(|s| !s.is_empty());
                self.sample_due = at + 15.;
                Event::Published
            }
            Done::Revoke(_, false) => Event::None,
            Done::Revoke(Ok(()) | Err(Error::Expired), true) => Event::Disconnected,
            Done::Revoke(Err(_), true) => Event::Unconfirmed,
        }
    }
}

fn label(profile: Profile, name: &str) -> Label {
    let (platform, fallback) = match profile {
        Profile::Mac => ("macOS", "Mac"),
        Profile::Windows => ("windows", "PC"),
    };
    let name = clean(name, 24);
    Label {
        platform,
        name: if name.is_empty() {
            fallback.into()
        } else {
            name
        },
    }
}
