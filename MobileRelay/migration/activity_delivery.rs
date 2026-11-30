//! Policy for an existing ActivityKit update token. Storage, payloads and APNs
//! remain in the host. All values are copied before returning to the event loop.
const LIFETIME: f64 = 8.0 * 3600.0;
const END_LEAD: f64 = 360.0;
const IDLE_END: f64 = 120.0;

// The time classification runs before any session or content read.
#[unsafe(no_mangle)]
pub extern "C" fn activity_age(now: f64, created: f64) -> u32 {
    if now - created >= LIFETIME {
        2
    } else if now - created >= LIFETIME - END_LEAD {
        1
    } else {
        0
    }
}

// Return the single mutation that precedes computation of the outgoing state.
#[unsafe(no_mangle)]
pub extern "C" fn activity_phase(
    must_end: bool,
    ending: bool,
    busy: bool,
    now: f64,
    manual: f64,
    idle: f64,
) -> u32 {
    if must_end {
        return 1;
    }
    if ending {
        return 0;
    }
    if busy || manual > now {
        return if idle != 0.0 { 3 } else { 0 };
    }
    if idle == 0.0 {
        2
    } else if now - idle >= IDLE_END {
        1
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn activity_wake(
    ending: bool,
    busy: bool,
    now: f64,
    manual: f64,
    idle: f64,
    stale: f64,
    fresh: f64,
    created: f64,
) -> f64 {
    let wake = if ending {
        f64::INFINITY
    } else {
        let due = if manual > now {
            manual
        } else if idle != 0.0 {
            idle + IDLE_END
        } else if busy {
            stale
        } else {
            f64::INFINITY
        };
        due.min(fresh)
    };
    wake.min(created + LIFETIME - END_LEAD)
}

// A NaN is the send decision. The host supplies valid numeric deadlines and
// keeps legacy values that require JavaScript coercion on the compatibility path.
#[unsafe(no_mangle)]
pub extern "C" fn activity_hold(
    now: f64,
    sent: f64,
    enqueued_second: f64,
    now_second: f64,
    retry: f64,
    urgent: bool,
    changed: bool,
    wake: f64,
) -> f64 {
    if !urgent && !changed {
        return wake;
    }
    if !urgent && now - sent < 15.0 {
        return sent + 15.0;
    }
    if enqueued_second >= now_second {
        return now + 1.0;
    }
    if retry != 0.0 && now < retry {
        return retry;
    }
    f64::NAN
}

// Delete, persist content, clear content after a concurrent end, or defer.
#[unsafe(no_mangle)]
pub extern "C" fn activity_reply(
    status: i32,
    bad_token: bool,
    sent_end: bool,
    current_end: bool,
) -> u32 {
    if status == 410 || (status == 400 && bad_token) || (status == 200 && sent_end) {
        1
    } else if status == 200 && current_end {
        3
    } else if status == 200 {
        2
    } else {
        0
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn activity_retry(now: f64) -> f64 {
    now + 60.0
}

// A new daily notice adds an alert and raises APNs priority. Waiting for input
// also raises the priority but should not repeat a notice already delivered.
#[unsafe(no_mangle)]
pub extern "C" fn activity_envelope(notice: bool, already_notified: bool, waiting: bool) -> u32 {
    if notice && !already_notified {
        2
    } else if waiting {
        1
    } else {
        0
    }
}
