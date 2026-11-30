import { START_COOLDOWN, START_RETRY } from './activity-registration.mjs';
import { refusedUpdateToken } from './activity-delivery.mjs';

const KEEP = 0, REPLACED = 1, REMOVE = 2, RETRY = 3;
const REARM = 0, WAKE = 1, REPLACEMENT = 2;

const native = {
  result(status, refused, sameToken, sameAttempt) {
    if (!sameToken) return REPLACED;
    if (status === 410 || (status === 400 && refused)) return REMOVE;
    return sameAttempt ? RETRY : KEEP;
  },
  time(action, now, started) {
    if (action === REARM) return now - START_COOLDOWN + START_RETRY;
    if (action === WAKE) return now + START_RETRY;
    return Math.max(now + 1, started + START_COOLDOWN);
  },
};

export function wasmStarterSettlement(getExports) {
  return {
    result(status, refused, sameToken, sameAttempt) {
      return getExports().starter_result(status === 410 || status === 400 ? status : 0, refused, sameToken, sameAttempt);
    },
    time(action, now, started) {
      if (typeof now !== 'number' || typeof started !== 'number')
        return native.time(action, now, started);
      return getExports().starter_time(action, now, started, START_COOLDOWN, START_RETRY);
    },
  };
}

// Read again after APNs replies. The phone may already have replaced the token or
// the attempt. A refusal deletes only the exact saved registration sent to APNs.
export function settleStarter(store, starter, now, result, policy = native) {
  if (result.status === 200) return Infinity;
  const current = store.starter(starter.session);
  if (!current) return Infinity;
  const action = policy.result(result.status, result.status === 400 && refusedUpdateToken(result.reason),
    current.data.token === starter.data.token, current.data.startedAt === now);
  switch (action) {
    case REMOVE:
      store.run('DELETE FROM starters WHERE session=? AND data=?', starter.session, JSON.stringify(starter.data));
      return Infinity;
    case RETRY:
      current.data.startedAt = policy.time(REARM, now, 0);
      store.saveStarter(current);
      return policy.time(WAKE, now, 0);
    case REPLACED:
      return policy.time(REPLACEMENT, now, current.data.startedAt ?? 0);
    default: return Infinity;
  }
}
