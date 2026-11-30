// Existing non-Wasm Relay hosts and restored rows requiring JavaScript coercion
// use the same effect contract as the shipping Worker's numeric Wasm policy.
export const ACTIVITY_LIFETIME = 8 * 3600;
const IDLE_END = 120;
export const END = 1, BEGIN_IDLE = 2, CLEAR_IDLE = 3;
export const RETRY = 0, REMOVE = 1, RECORD = 2, CLEAR_CONTENT = 3;
export function refusedUpdateToken(reason) { return reason === 'BadDeviceToken' || reason === 'DeviceTokenNotForTopic'; }

export const jsActivityDelivery = {
  age(now, created) {
    return now - created >= ACTIVITY_LIFETIME ? 2 : now - created >= ACTIVITY_LIFETIME - 360 ? 1 : 0;
  },
  phase(mustEnd, ending, busy, now, manual, idle) {
    if (mustEnd) return END;
    if (ending) return 0;
    if (busy || manual > now) return idle ? CLEAR_IDLE : 0;
    if (!idle) return BEGIN_IDLE;
    return now - idle >= IDLE_END ? END : 0;
  },
  wake(ending, busy, now, manual, idle, stale, fresh, created) {
    const next = ending ? Infinity : Math.min(manual > now ? manual :
      idle ? idle + IDLE_END : busy ? stale : Infinity, fresh);
    return Math.min(next, created + ACTIVITY_LIFETIME - 360);
  },
  hold(now, sent, enqueued, retry, urgent, changed, wake) {
    if (!urgent && !changed) return wake;
    if (!urgent && now - sent < 15) return sent + 15;
    if (Math.floor(enqueued) >= Math.floor(now)) return now + 1;
    if (retry && now < retry) return retry;
    return undefined;
  },
  reply(status, refused, sentEnd, currentEnd) {
    if (status === 410 || (status === 400 && refused) || (status === 200 && sentEnd)) return REMOVE;
    if (status !== 200) return RETRY;
    return currentEnd ? CLEAR_CONTENT : RECORD;
  },
  retry(now) { return now + 60; },
  envelope(notice, alreadyNotified, waiting) { return notice && !alreadyNotified ? 2 : waiting ? 1 : 0; },
};

export function wasmActivityDelivery(getExports) {
  let policy;
  return (row, now) => {
    // JSON from older or damaged stores can contain strings, nulls or arrays.
    // Retain their original +, truthiness and Math.min semantics.
    if (!Number.isFinite(now) || !Number.isFinite(row.createdAt) || !Number.isFinite(row.sentAt)
        || (row.manualUntil !== undefined && !Number.isFinite(row.manualUntil))
        || (row.idleSince !== undefined && !Number.isFinite(row.idleSince))
        || (row.retryAfter !== undefined && !Number.isFinite(row.retryAfter))
        || (row.lastEnqueuedAt != null && !Number.isFinite(row.lastEnqueuedAt))) return jsActivityDelivery;
    if (!policy) {
      const api = getExports();
      policy = {
        age: api.activity_age,
        phase: (mustEnd, ending, busy, now, manual, idle) =>
          api.activity_phase(mustEnd, Boolean(ending), busy, now, manual, idle ?? 0),
        wake(ending, busy, now, manual, idle, stale, fresh, created) {
          if (busy && !Number.isFinite(stale)) return jsActivityDelivery.wake(ending, busy, now, manual, idle, stale, fresh, created);
          return api.activity_wake(Boolean(ending), busy, now, manual, idle ?? 0, stale, fresh, created);
        },
        hold(now, sent, enqueued, retry, urgent, changed, wake) {
          if (!urgent && !changed && Number.isNaN(wake)) return wake;
          const due = api.activity_hold(now, sent, Math.floor(enqueued), Math.floor(now), retry ?? 0, urgent, changed, wake);
          return Number.isNaN(due) ? undefined : due;
        },
        // APNs supplies an integer HTTP status. Other values are transient.
        reply: (status, refused, sentEnd, currentEnd) =>
          api.activity_reply(status === 200 || status === 400 || status === 410 ? status : 0,
            refused, Boolean(sentEnd), Boolean(currentEnd)),
        retry: api.activity_retry,
        envelope: api.activity_envelope,
      };
    }
    return policy;
  };
}
