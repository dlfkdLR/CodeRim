import { ACTIVITY_LIFETIME } from './activity-delivery.mjs';
import { HTTPError, requireValue } from './model.mjs';

export const START_COOLDOWN = 300, START_RETRY = 60;
const RESUME = 1, REGISTER = 2, STOP = 3, ROTATE_STARTER = 4, FORGET_STARTER = 5;
const ACTIVITY_ID = 1, TOKEN = 2, ACTIVITIES = 4, STARTER = 8, OWNER_STARTERS = 16, NO_INPUT = 32;
const SAVE_MANUAL = 1, EXTEND_LIVE = 2, END_OTHERS = 3, SAVE_ACTIVE = 4, SAVE_ENDING = 5,
  CLEAR_MANUAL = 6, SUPPRESS = 7, SAVE_STARTER_TOKEN = 8, DELETE_STARTER = 9, WAKE = 10;

// The portable Node host uses the same read and mutation vocabulary as the default Wasm Worker.
const portable = {
  inputs(command, push) {
    switch (command) {
      case RESUME: return push ? STARTER : 0;
      case REGISTER: return push ? ACTIVITY_ID | TOKEN | ACTIVITIES | STARTER : 0;
      case STOP: return OWNER_STARTERS;
      case ROTATE_STARTER: return push ? TOKEN | STARTER : 0;
      case FORGET_STARTER: return NO_INPUT;
    }
  },
  effects(command, push, hasCurrent, ending, count, suppressed, manual, sameToken) {
    switch (command) {
      case RESUME: return SAVE_MANUAL | EXTEND_LIVE << 4;
      case REGISTER: {
        if (ending) return -409;
        if (!hasCurrent && count >= 16) return -429;
        const save = suppressed ? SAVE_ENDING : SAVE_ACTIVE;
        const finish = manual ? CLEAR_MANUAL | WAKE << 4 : WAKE;
        return END_OTHERS | save << 4 | finish << 8;
      }
      case STOP: return push ? SUPPRESS | END_OTHERS << 4 | WAKE << 8 : END_OTHERS | WAKE << 4;
      case ROTATE_STARTER: return sameToken ? 0 : SAVE_STARTER_TOKEN | WAKE << 4;
      case FORGET_STARTER: return DELETE_STARTER;
    }
  },
  manualUntil: (now, created, lifetime) => Math.min(now + lifetime - 360, created + lifetime - 360),
  startRetry: (previous, now, cooldown, retry) => Math.min(previous, now - cooldown + retry),
  inheritManual: (until, now) => until > now,
};

export function wasmActivityRegistration(getExports) {
  // Historical rows can require JS's string addition or numeric conversion.
  // Choose that path at the time of the affected write to preserve failure order.
  let policy;
  return () => {
    if (!policy) {
      const api = getExports();
      policy = {
        inputs: api.registration_inputs,
        effects: api.registration_effects,
        manualUntil: (now, created, lifetime) => (Number.isFinite(now) && Number.isFinite(created)
          ? api.registration_manual_until : portable.manualUntil)(now, created, lifetime),
        startRetry: (previous, now, cooldown, retry) => (Number.isFinite(previous) && Number.isFinite(now)
          ? api.registration_start_retry : portable.startRetry)(previous, now, cooldown, retry),
        inheritManual: (until, now) => (typeof until === 'number' && typeof now === 'number'
          ? api.registration_inherit_manual : portable.inheritManual)(until, now),
      };
    }
    return policy;
  };
}

export function activityCommand(method, path) {
  switch (path) {
    case '/v1/activities/resume': return method === 'POST' ? RESUME : 0;
    case '/v1/activities': return method === 'POST' ? REGISTER : method === 'DELETE' ? STOP : 0;
    case '/v1/push-to-start': return method === 'POST' ? ROTATE_STARTER : method === 'DELETE' ? FORGET_STARTER : 0;
    default: return 0;
  }
}

/** Apply the decision in order. A failed write cannot enqueue a later push. */
export function registerActivity(relay, command, session, body, now) {
  const { store } = relay;
  const pushConfigured = Boolean(relay.pushConfigured);
  const policy = relay.activityRegistration?.() ?? portable;
  const inputs = policy.inputs(command, pushConfigured);
  if (!inputs) return { ok: true };
  if (inputs & ACTIVITY_ID) requireValue(typeof body.activityID === 'string' && /^[a-zA-Z0-9-]{1,128}$/.test(body.activityID));
  if (inputs & TOKEN) requireValue(typeof body.pushToken === 'string' && /^[a-f0-9]{64,512}$/.test(body.pushToken));

  const id = inputs & ACTIVITY_ID ? `${session.hash}:${body.activityID}` : undefined;
  const ownRows = () => store.activities(session.owner).filter(a => a.session === session.hash);
  const listed = inputs & ACTIVITIES ? ownRows() : undefined;
  const existing = listed?.find(a => a.id === id);
  let starter;
  if (inputs & STARTER) starter = store.starter(session.hash);
  if (inputs & OWNER_STARTERS) starter = store.starters(session.owner).find(s => s.session === session.hash);
  const newStarter = () => ({ session: session.hash, owner: session.owner, data: {} });
  const eligible = () => (listed ?? ownRows()).filter(a => (id === undefined || a.id !== id) && !a.data.ending);
  let effects = policy.effects(command, pushConfigured, Boolean(existing), Boolean(existing?.data.ending),
    listed?.length ?? 0, command === REGISTER && Boolean(starter?.data.suppressed),
    command === REGISTER && Boolean(starter?.data.manualUntil), command === ROTATE_STARTER && starter?.data.token === body.pushToken);
  if (effects < 0) throw new HTTPError(-effects, effects === -409 ? 'activity_ended' : 'activity_limit');

  // The low four bits always describe the next mutation. Keep the data objects
  // on the host, including unknown restored fields and the original opaque tokens.
  for (; effects; effects >>>= 4) {
    const effect = effects & 15;
    switch (effect) {
      case SAVE_MANUAL:
        starter ??= newStarter();
        delete starter.data.suppressed;
        starter.data.manualUntil = policy.manualUntil(now, now, ACTIVITY_LIFETIME);
        store.saveStarter(starter);
        break;
      case EXTEND_LIVE:
        for (const row of eligible()) {
          row.data.manualUntil = policy.manualUntil(now, row.data.createdAt, ACTIVITY_LIFETIME);
          delete row.data.idleSince;
          store.saveActivity(row);
        }
        break;
      case END_OTHERS:
        relay.endActivities(eligible());
        break;
      case SAVE_ACTIVE:
      case SAVE_ENDING:
        store.saveActivity({ id, owner: session.owner, session: session.hash,
          data: { ...existing?.data, token: body.pushToken, createdAt: existing?.data.createdAt ?? now,
            sentAt: existing?.data.sentAt ?? 0, sentKey: existing?.data.sentKey ?? '', ending: effect === SAVE_ENDING,
            needsPush: true, manualUntil: existing?.data.manualUntil
              ?? (policy.inheritManual(starter?.data.manualUntil, now) ? starter.data.manualUntil : undefined) } });
        break;
      case CLEAR_MANUAL:
        delete starter.data.manualUntil;
        store.saveStarter(starter);
        break;
      case SUPPRESS:
        starter ??= newStarter();
        delete starter.data.manualUntil;
        starter.data.suppressed = true;
        store.saveStarter(starter);
        break;
      case SAVE_STARTER_TOKEN: {
        const previous = starter?.data.startedAt;
        const startedAt = previous === undefined ? undefined : policy.startRetry(previous, now, START_COOLDOWN, START_RETRY);
        store.saveStarter({ session: session.hash, owner: session.owner,
          data: { ...starter?.data, token: body.pushToken, startedAt } });
        break;
      }
      case DELETE_STARTER:
        store.run('DELETE FROM starters WHERE session=?', session.hash);
        break;
      case WAKE:
        relay.later(() => relay.tick(session.owner));
        break;
    }
  }
  return { ok: true };
}
