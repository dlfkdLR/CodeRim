import { digest, secret, sealPairingGrant, openPairingGrant } from './crypto.mjs';
import { HTTPError, requireValue, preferences, sanitizeSnapshot, activityPayload, desktopState, navigate, selectProvider, selectDevice,
  deviceLabel, eligibleProviders, ONLINE_WINDOW, READING_AGE } from './model.mjs';

export { FREE_DAILY } from './budget.mjs';
import { FREE_DAILY, RelayBudget, relayClock } from './budget.mjs';
export const HEARTBEAT = { normal: 300, busy: 600, critical: 1800 };
const IDLE_END = 120, START_COOLDOWN = 300, START_RETRY = 60, ACTIVITY_LIFETIME = 8 * 3600;
const MAX_ACTIVITIES_PER_PHONE = 16;

function sameSnapshot(previous, next) {
  if (!previous) return false;
  // A change to a known reading proves inequality without serializing both full reports.
  if (Array.isArray(previous.providers) && Array.isArray(previous.sessions)) {
    if (previous.providers.length !== next.providers.length || previous.sessions.length !== next.sessions.length) return false;
    for (let i = 0; i < previous.providers.length; i++) {
      const before = previous.providers[i], after = next.providers[i];
      if ((typeof before?.state === 'string' && before.state !== after.state)
          || (Number.isFinite(before?.todayTokens) && before.todayTokens !== after.todayTokens)
          || (Number.isFinite(before?.updatedAt) && before.updatedAt !== after.updatedAt)) return false;
    }
  }
  return JSON.stringify({ ...previous, generatedAt: 0 }) === JSON.stringify({ ...next, generatedAt: 0 });
}
// Actions shared with the default Worker's Rust device_report export.
const REPORT_CONTENT = 1, REPORT_DEADLINE = 2, REPORT_TICK = 4;
function deviceReport(changed, received, seen, previousWindow, nextWindow, now) {
  if (changed) return REPORT_CONTENT | REPORT_TICK;
  return (previousWindow !== nextWindow ? REPORT_DEADLINE : 0)
    | (now >= Math.max(received, seen) + previousWindow ? REPORT_TICK : 0);
}
const rejectedToken = result => result.status === 410 || (result.status === 400 && ['BadDeviceToken', 'DeviceTokenNotForTopic'].includes(result.reason));
const day = now => Math.floor(now / 86400);

/**
 * Work is happening on a computer the relay still hears from. The last snapshot of a computer that went
 * quiet keeps whatever it showed then; that neither starts an Island nor keeps one from ending.
 */
const working = state => state.connection === 'connected' && state.workingCount + state.waitingCount > 0;
/** When the first reading shown as current turns stale by time alone. */
const freshUntil = (state, now) => Math.min(Infinity, ...state.providers
  .filter(p => p.state === 'ready' || p.state === 'partial')
  .flatMap(p => [p.updatedAt ? p.updatedAt + READING_AGE + 1 : Infinity, ...p.windows.map(w => w.resetsAt ?? Infinity)])
  .filter(at => at > now));

export class Relay {
  constructor({ store, push = async () => ({ status: 200 }), now = relayClock, budgets = FREE_DAILY,
    pollWait = 20000, schedule = () => {}, pushConfigured = true, quickPicker, snapshotRead, budgetPolicy }) {
    Object.assign(this, { store, push, now, budgets, pollWait, schedule, pushConfigured, quickPicker, snapshotRead });
    this.serialTasks = new Map();
    this.ticking = new Map();
    this.inflight = new Set();
    this.rateLimits = new Map();
    this.waiters = new Map();
    // Steady heartbeats update only this; interval changes also persist their new deadline.
    this.seen = new Map();
    this.budget = new RelayBudget({ store, now, budgets, policy: budgetPolicy });
    // A fresh object does not know whether the alarm its predecessor needed was ever set (a failed
    // setAlarm in work after a response leaves nothing behind), so its first request runs a full pass,
    // which sets it again. A pass that fails to set its alarm asks for the same.
    this.recovery = true;
  }

  get usage() { return this.budget.usage; }
  count(options) { this.budget.count(options); }
  level() { return this.budget.level(); }
  notice() { return this.budget.notice(); }
  acceptingRegistrations() { this.budget.acceptingRegistrations(); }

  /** The host's alarm handler: an alarm run is a Durable Object request of its own. */
  async alarm() {
    this.count();
    this.recovery = false; // this pass covers every account; it asks again if it cannot set its alarm
    try { await this.tick(); await this.settle(); } finally { this.count({ request: false }); }
  }
  /** The host set an alarm: a row write on SQLite-backed Durable Objects. */
  alarmSet() { this.count({ request: false, writes: 1 }); }
  /** Waits for work started after a response, then counts the rows it wrote. */
  async settle() {
    while (this.pending) await this.pending;
    this.count({ request: false });
  }
  /**
   * Limits that span longer than an idle object lives are kept in storage (by the address's digest), so
   * rebuilding the object does not start them over. A request turned away writes nothing.
   */
  durableLimit(key, maximum, period) {
    const now = this.now(), id = digest(key);
    const row = this.store.one('SELECT count, until FROM limits WHERE key=?', id);
    if (row && now < row.until) {
      if (row.count >= maximum) throw new HTTPError(429, 'try_again_later');
      this.store.run('UPDATE limits SET count=count+1 WHERE key=?', id);
    } else this.store.run('INSERT OR REPLACE INTO limits VALUES (?,?,?)', id, 1, now + period);
  }
  limit(key, maximum, period = 60) {
    const now = this.now();
    const bucket = this.rateLimits.get(key);
    if (!bucket || now >= bucket.until) this.rateLimits.set(key, { count: 1, until: now + period });
    else if (++bucket.count > maximum) throw new HTTPError(429, 'try_again_later');
    if (this.rateLimits.size > 10000) {
      for (const [k, v] of this.rateLimits) if (v.until <= now) this.rateLimits.delete(k);
      if (this.rateLimits.size > 10000) throw new HTTPError(503, 'busy');
    }
  }

  devices(owner, now) {
    return this.store.devices(owner, now).map(d => ({ ...d, receivedAt: Math.max(d.receivedAt, d.receivedAt ? this.seen.get(d.id) ?? 0 : 0) }));
  }

  /**
   * Every HTTP request comes through here exactly once, before its body is read: it is counted (a request
   * turned away as malformed still counts), and the per-address limit applies before any body is read.
   */
  enter(method, path, ip) {
    this.count();
    // Its own queue: a recovery pass waiting on a slow APNs answer must not hold back the alarm's pass.
    if (this.recovery) { this.recovery = false; this.later(() => this.tick(undefined, { queue: 'recovery' })); }
    if (method === 'GET' && path === '/health') this.limit(`health:${ip}`, 180);
    else this.limit(`ip:${ip}`, 180);
  }
  async route(method, path, body, bearer, ip) {
    this.enter(method, path, ip);
    return this.dispatch(method, path, body, bearer, ip);
  }
  async dispatch(method, path, body, bearer, ip) {
    const now = this.now(), store = this.store;
    if (method === 'GET' && path === '/health') return { status: 'ok', level: this.level(), push: this.pushConfigured };

    // A new iPhone gets an anonymous account: no Apple ID, no email, only a token.
    if (method === 'POST' && path === '/v1/accounts') {
      this.durableLimit(`account:${ip}`, 5, 3600);
      this.acceptingRegistrations();
      const owner = secret();
      const result = store.transaction(() => { store.saveUser(owner, store.user(owner)); return store.issue(owner, 'mobile', now); });
      await this.schedule(store.nextExpiry());
      return result;
    }
    // The computer shows a QR code holding this id and secret; the iPhone claims it.
    if (method === 'POST' && path === '/v1/pairing/start') {
      this.durableLimit(`pair:${ip}`, 5, 300);
      this.acceptingRegistrations();
      const id = secret(), code = secret(), expiresAt = now + 300;
      store.run('INSERT INTO pairs VALUES (?,?,?,?,?)', id, digest(code), null, JSON.stringify({ label: deviceLabel(body) }), expiresAt);
      await this.schedule(store.nextExpiry());
      return { id, secret: code, expiresAt };
    }
    if (method === 'POST' && path === '/v1/pairing/poll') {
      this.limit(`poll:${ip}`, 40, 300);
      const pair = this.pair(body, now);
      if (!pair.owner) {
        await new Promise(resolve => {
          const list = this.waiters.get(pair.id) ?? new Set();
          const wake = () => { clearTimeout(timer); resolve(); };
          // A poll that times out takes its callback with it, so unclaimed QR codes leave nothing behind.
          const timer = setTimeout(() => {
            list.delete(wake);
            if (list.size === 0 && this.waiters.get(pair.id) === list) this.waiters.delete(pair.id);
            resolve();
          }, this.pollWait);
          list.add(wake); this.waiters.set(pair.id, list);
        });
      }
      const current = this.pair(body, this.now());
      if (!current.owner) return { pending: true, expiresAt: current.expires };
      // Kept until the computer uses the token (its first snapshot) or the code expires: an answer lost on
      // the way, or a poll the computer gave up on, is answered again with the same token.
      const data = JSON.parse(current.data);
      let token;
      try {
        const context = { pairID: current.id, owner: current.owner, session: data.session };
        const sealed = Object.hasOwn(data, 'grant');
        token = sealed ? openPairingGrant(data.grant, body.secret, context) : data.token;
        if (typeof token !== 'string' || token.length > 128 || digest(token) !== data.session
            || (sealed && Object.hasOwn(data, 'token') && data.token !== token)) throw Error('Invalid pairing grant');
        // Pending offers written by the previous version are rewrapped only when
        // their authorized holder supplies the QR secret; no server key is added.
        if (!sealed || Object.hasOwn(data, 'token')) {
          const safe = { ...data, grant: sealed ? data.grant : sealPairingGrant(token, body.secret, context) };
          delete safe.token;
          store.run('UPDATE pairs SET data=? WHERE id=?', JSON.stringify(safe), current.id);
        }
      } catch { throw new HTTPError(401, 'pairing_expired'); }
      return { token, expiresAt: data.expiresAt, deviceID: data.deviceID };
    }

    const role = path === '/v1/snapshot' && method === 'POST' || path === '/v1/device' && method === 'PUT'
      ? null : path === '/v1/session' ? null : 'mobile';
    const session = store.auth(bearer, role, now);
    this.limit(`session:${session.hash}`, 120);
    if (((path === '/v1/snapshot' && method === 'POST') || (path === '/v1/device' && method === 'PUT'))
        && session.role !== 'desktop') throw new HTTPError(403, 'wrong_device_role');
    const user = store.user(session.owner);

    if (method === 'POST' && path === '/v1/pairing/claim') {
      this.limit(`claim:${session.hash}`, 10, 300);
      const pair = this.pair(body, now);
      if (pair.owner) throw new HTTPError(409, 'pairing_used');
      // Expired computers must pair again anyway, so they never hold a place under the limit.
      requireValue(store.hasPairingSlot(session.owner, now, 16), 'device_limit');
      const { label } = JSON.parse(pair.data);
      const result = store.transaction(() => {
        const token = store.issue(session.owner, 'desktop', now), deviceID = secret(), hash = digest(token.token);
        const grant = sealPairingGrant(token.token, body.secret, { pairID: pair.id, owner: session.owner, session: hash });
        store.saveDevice(session.owner, { id: deviceID, session: hash, ...label, snapshot: null, receivedAt: 0 });
        store.run('UPDATE pairs SET owner=?, data=? WHERE id=?', session.owner,
          JSON.stringify({ label, grant, expiresAt: token.expiresAt, deviceID, session: hash }), pair.id);
        return { deviceID, ...label };
      });
      for (const wake of this.waiters.get(pair.id) ?? []) wake();
      this.waiters.delete(pair.id);
      return result;
    }
    if (method === 'DELETE' && path === '/v1/session') {
      if (session.role === 'desktop') store.checkDevicePairing(session);
      // Mark endings durably before revoking access; tick retries APNs failures.
      this.endActivities(store.activities(session.owner).filter(a => a.session === session.hash));
      store.revoke(session.hash);
      this.settlePickers(session.owner, { context: session.role === 'desktop' });
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'DELETE' && path === '/v1/account') {
      this.endActivities(store.activities(session.owner));
      store.transaction(() => {
        for (const { hash } of store.sql.all('SELECT hash FROM sessions WHERE owner=?', session.owner)) store.revoke(hash);
        store.run('DELETE FROM users WHERE id=?', session.owner);
      });
      // The endings go out now, not whenever the next alarm happens to run.
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'GET' && path === '/v1/snapshot') return this.response(session, now);
    if (method === 'POST' && path === '/v1/view') {
      // View changes must not queue behind APNs: a slow push otherwise blocks the next Island tap.
      return this.serial(`view:${session.hash}`, () => {
        // Waiting for a push must not outlive revocation or reuse an old view.
        store.auth(bearer, 'mobile', this.now());
        const previous = store.view(session.hash);
        requireValue(body.expectedRevision === undefined || Number.isSafeInteger(body.expectedRevision));
        if (body.expectedRevision !== undefined && body.expectedRevision !== (previous.revision ?? 0)) return this.response(session, this.now());
        const freshUser = store.user(session.owner);
        const devices = this.devices(session.owner, this.now());
        if (body.providerID !== undefined) requireValue(body.axis === 'provider' && Number.isSafeInteger(body.expectedRevision));
        if (body.axis === 'device-select' || (body.deviceID !== undefined && body.providerID === undefined)) {
          requireValue(body.axis === 'device-select' && body.providerID === undefined && Number.isSafeInteger(body.expectedRevision));
        }
        requireValue(body.pickerVersion === undefined || body.pickerVersion === 2);
        if (body.groupID !== undefined) requireValue(body.axis === 'provider-group' && typeof body.groupID === 'string' && body.groupID.length <= 16);
        if (['provider-all', 'provider-back', 'provider-group', 'provider-pin'].includes(body.axis) || body.pickerVersion === 2) requireValue(Number.isSafeInteger(body.expectedRevision));
        const view = body.providerID !== undefined
          ? selectProvider(devices, freshUser.preferences, previous, body.providerID, body.deviceID, this.now(), this.quickPicker, this.catalogRange)
          : body.axis === 'device-select'
            ? selectDevice(devices, freshUser.preferences, previous, body.deviceID, this.now(), this.quickPicker, this.catalogRange)
            : navigate(devices, freshUser.preferences, previous, body.axis, body.direction, this.now(), { groupID: body.groupID, pickerVersion: body.pickerVersion, quickPicker: this.quickPicker, catalogRange: this.catalogRange });
        store.saveView(session.hash, view);
        // The relay's own bookkeeping for the new screen (its idle clock, its next wake) follows now.
        this.later(() => this.tick(session.owner));
        return this.response(session, this.now());
      });
    }
    if (method === 'DELETE' && path.startsWith('/v1/devices/')) {
      const id = path.slice('/v1/devices/'.length);
      const device = store.devices(session.owner, now).find(d => d.id === id);
      if (!device) throw new HTTPError(404, 'not_found');
      store.revoke(device.session);
      this.settlePickers(session.owner, { context: true });
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'PUT' && path === '/v1/preferences') {
      user.preferences = preferences(body); store.saveUser(session.owner, user);
      this.settlePickers(session.owner, { reset: true });
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'PUT' && path === '/v1/device') {
      // Only the paired computer can rename its own record; a phone cannot rename another computer.
      requireValue(typeof body?.name === 'string' && body.name.trim().length > 0);
      const devices = store.devices(session.owner, now, session.hash);
      const device = devices.find(d => d.session === session.hash);
      if (!device) throw new HTTPError(401, 'pairing_required');
      const label = deviceLabel({ platform: device.platform, name: body.name });
      requireValue(label.name.length > 0);
      if (device.name !== label.name) {
        device.name = label.name;
        device.seq = this.nextDeviceSequence(session.owner, devices, user, now);
        store.saveDevice(session.owner, device);
        this.settlePickers(session.owner, { context: device.id });
        this.later(() => this.tick(session.owner));
      }
      return { ok: true };
    }
    if (method === 'POST' && path === '/v1/snapshot') {
      const reporting = store.reportingDevice(session.owner, session.hash, now);
      if (!reporting) throw new HTTPError(401, 'pairing_required');
      const { device, hasSiblings, needsValidation } = reporting;
      const next = sanitizeSnapshot(body, now);
      // The computer has its token: the pairing that handed it over is finished.
      if (!device.receivedAt) {
        for (const p of store.sql.all('SELECT id, data FROM pairs WHERE owner=?', session.owner)) {
          if (JSON.parse(p.data).session === session.hash) store.run('DELETE FROM pairs WHERE id=?', p.id);
        }
      }
      const interval = HEARTBEAT[this.level()], onlineWindow = Math.max(ONLINE_WINDOW, interval + 60);
      const lastSeen = this.seen.get(device.id) ?? 0;
      const previousWindow = device.onlineWindow ?? ONLINE_WINDOW;
      this.seen.set(device.id, now);
      // Steady unchanged content is a heartbeat: remembered in memory, never written.
      const changed = !device.receivedAt || !sameSnapshot(device.snapshot, next);
      const plan = this.deviceReport?.(changed, device.receivedAt, lastSeen, previousWindow, onlineWindow, now)
        ?? deviceReport(changed, device.receivedAt, lastSeen, previousWindow, onlineWindow, now);
      if (plan & REPORT_CONTENT) {
        const previousProviders = device.snapshot?.providers ?? [];
        // Written with the content it numbers, so it costs no extra row write.
        if (needsValidation) {
          device.seq = this.contentSequence(session.owner) + 1;
        } else {
          const versions = this.snapshotRead && hasSiblings
            ? [device, ...store.otherDeviceVersions(session.owner, session.hash)] : [device];
          device.seq = this.nextDeviceSequence(session.owner, versions, user, now);
        }
        device.snapshot = next; device.receivedAt = now; device.onlineWindow = onlineWindow;
        store.saveDevice(session.owner, device);
        // The new report has already been sanitized: both catalog fields are strings.
        const catalogChanged = previousProviders.length !== next.providers.length
          || !previousProviders.every((p, index) => p.id === next.providers[index].id && p.name === next.providers[index].name);
        if (catalogChanged
            || eligibleProviders(device, user.preferences).length < 2) {
          this.settlePickers(session.owner, { deviceID: device.id, context: catalogChanged && previousProviders.length > 0 ? device.id : false });
        }
      } else if (plan & REPORT_DEADLINE) {
        // Persist the advertised deadline once per interval change, without changing the content sequence.
        device.onlineWindow = onlineWindow; device.receivedAt = now;
        store.saveDevice(session.owner, device);
      }
      if (plan & REPORT_TICK) this.later(() => this.tick(session.owner));
      return { ok: true, interval, notice: this.notice() };
    }
    if (method === 'POST' && path === '/v1/activities/resume') {
      if (this.pushConfigured) {
        // "Show now" is an explicit, bounded usage glance. Keep it visible through idle time;
        // automatic task activities still end shortly after work stops.
        const until = now + ACTIVITY_LIFETIME - 360;
        const starter = store.starter(session.hash) ?? { session: session.hash, owner: session.owner, data: {} };
        delete starter.data.suppressed;
        starter.data.manualUntil = until;
        store.saveStarter(starter);
        for (const activity of store.activities(session.owner).filter(a => a.session === session.hash && !a.data.ending)) {
          activity.data.manualUntil = Math.min(until, activity.data.createdAt + ACTIVITY_LIFETIME - 360);
          delete activity.data.idleSince;
          store.saveActivity(activity);
        }
      }
      return { ok: true };
    }
    if (method === 'POST' && path === '/v1/activities') {
      if (!this.pushConfigured) return { ok: true };
      requireValue(typeof body.activityID === 'string' && /^[a-zA-Z0-9-]{1,128}$/.test(body.activityID));
      requireValue(typeof body.pushToken === 'string' && /^[a-f0-9]{64,512}$/.test(body.pushToken));
      const id = `${session.hash}:${body.activityID}`;
      const activities = store.activities(session.owner).filter(a => a.session === session.hash);
      const existing = activities.find(a => a.id === id);
      const starter = store.starter(session.hash);
      const suppressed = Boolean(starter?.data.suppressed);
      if (existing?.data.ending) throw new HTTPError(409, 'activity_ended');
      // Keep every pending end delivery, but bound the retry work a phone can retain.
      if (!existing && activities.length >= MAX_ACTIVITIES_PER_PHONE) throw new HTTPError(429, 'activity_limit');
      // One Live Activity per iPhone. Token rotation keeps the original lifetime.
      this.endActivities(activities.filter(a => a.id !== id && !a.data.ending));
      store.saveActivity({ id, owner: session.owner, session: session.hash,
        data: { ...existing?.data, token: body.pushToken, createdAt: existing?.data.createdAt ?? now, sentAt: existing?.data.sentAt ?? 0,
          sentKey: existing?.data.sentKey ?? '', ending: suppressed, needsPush: true,
          manualUntil: existing?.data.manualUntil ?? (starter?.data.manualUntil > now ? starter.data.manualUntil : undefined) } });
      if (starter?.data.manualUntil) { delete starter.data.manualUntil; store.saveStarter(starter); }
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'DELETE' && path === '/v1/activities') {
      // Stop can arrive before ActivityKit has supplied its first push-to-start token.
      const starter = store.starters(session.owner).find(s => s.session === session.hash)
        ?? { session: session.hash, owner: session.owner, data: {} };
      if (this.pushConfigured) {
        delete starter.data.manualUntil;
        starter.data.suppressed = true;
        store.saveStarter(starter);
      }
      this.endActivities(store.activities(session.owner).filter(a => a.session === session.hash && !a.data.ending));
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    // iOS 17.2+: lets the relay start the Island itself when a task begins.
    if (method === 'POST' && path === '/v1/push-to-start') {
      // Accepted but not stored while there is no push key, so no row writes are spent on it.
      if (!this.pushConfigured) return { ok: true };
      requireValue(typeof body.pushToken === 'string' && /^[a-f0-9]{64,512}$/.test(body.pushToken));
      const existing = store.starter(session.hash);
      if (existing?.data.token !== body.pushToken) {
        // A new token has not been tried yet: it may start an Island within START_RETRY even if the old
        // token's attempt began the cooldown, and a pass runs now so it is tried (or scheduled) without
        // waiting for new content from a computer.
        const startedAt = existing?.data.startedAt === undefined ? undefined
          : Math.min(existing.data.startedAt, now - START_COOLDOWN + START_RETRY);
        store.saveStarter({ session: session.hash, owner: session.owner, data: { ...existing?.data, token: body.pushToken, startedAt } });
        this.later(() => this.tick(session.owner));
      }
      return { ok: true };
    }
    if (method === 'DELETE' && path === '/v1/push-to-start') {
      store.run('DELETE FROM starters WHERE session=?', session.hash);
      return { ok: true };
    }
    throw new HTTPError(404, 'not_found');
  }

  pair(body, now) {
    requireValue(typeof body.id === 'string' && body.id.length <= 64 && typeof body.secret === 'string' && body.secret.length <= 64);
    const pair = this.store.one('SELECT * FROM pairs WHERE id=?', body.id);
    if (!pair || pair.expires <= now || pair.secret !== digest(body.secret)) throw new HTTPError(401, 'pairing_expired');
    return pair;
  }

  endActivities(activities) {
    for (const activity of activities) {
      activity.data.ending = true;
      delete activity.data.sentKey;
      this.store.saveActivity(activity);
    }
  }

  response(session, now) {
    const user = this.store.user(session.owner), devices = this.devices(session.owner, now);
    const providers = new Map();
    for (const device of devices) for (const p of device.snapshot?.providers ?? []) providers.set(p.id, { id: p.id, name: p.name });
    const view = this.snapshotRead ? this.store.view(session.hash) : undefined;
    const projection = this.snapshotRead?.(devices, view, user.dataFloor ?? 0, now);
    const context = this.snapshotRead && { user, view, projection };
    const state = this.state(session.owner, session.hash, now, devices, context);
    const displayProviders = eligibleProviders(devices.find(d => d.id === state.focus.deviceID), user.preferences)
      .map(p => ({ id: p.id, name: p.name }));
    return { state, preferences: user.preferences, displayProviders, notice: this.notice(),
      pushConfigured: this.pushConfigured,
      availableProviders: [...providers.values()].sort((a,b) => a.name.localeCompare(b.name)),
      devices: devices.map((d, i) => ({ id: d.id, name: d.name, platform: d.platform,
        online: projection ? Boolean(projection.online & (1 << i)) : d.receivedAt > 0 && now < d.receivedAt + (d.onlineWindow ?? ONLINE_WINDOW),
        lastSeen: d.receivedAt })) };
  }
  state(owner, sessionHash, now, devices = this.devices(owner, now), context) {
    const user = context ? context.user : this.store.user(owner), view = context ? context.view : this.store.view(sessionHash);
    // Pushes and foreground reads use the same account-local device rows. Compute this at the start
    // of each synchronous state read, including when two queued activity updates run far apart.
    const projection = context ? context.projection : this.snapshotRead?.(devices, view, user.dataFloor ?? 0, now);
    const state = desktopState(devices, user.preferences, view, now, this.quickPicker, projection?.focused, this.activitySessions, this.catalogRange);
    // Orders answers that share a view revision: a stored sequence that grows with every content change
    // from any of the account's computers, survives restarts and never repeats for different content.
    state.dataVersion = projection ? projection.dataVersion : this.contentSequence(owner);
    // Some of an answer changes with time alone: a limit that reset turns stale, a computer that went quiet
    // turns offline. Among answers with the same content, the one evaluated later is the newer one.
    state.evaluatedAt = now;
    const notice = this.notice();
    if (notice) state.notice = notice;
    return state;
  }
  nextDeviceSequence(owner, devices, user, now) {
    // Both desktop write handlers stay synchronous from the owner reads through saveDevice.
    const projection = this.snapshotRead?.(devices, undefined, user.dataFloor ?? 0, now);
    return (projection?.dataVersion ?? this.contentSequence(owner)) + 1;
  }
  /** The newest content sequence of an account, including computers that have since been removed. */
  contentSequence(owner) {
    const stored = this.store.sql.all('SELECT data FROM devices WHERE owner=?', owner)
      .reduce((latest, row) => Math.max(latest, JSON.parse(row.data).seq ?? 0), 0);
    return Math.max(stored, this.store.user(owner).dataFloor ?? 0);
  }
  // Invalidate immediately when the catalog/context changes, before queued taps can run.
  // A context change (filter, computer list, provider catalog) moves every phone's view revision
  // even with the picker closed: the screen it selects has changed, and an answer computed before
  // the change must not be able to restore it on the phone.
  settlePickers(owner, { reset = false, deviceID = null, context = reset } = {}) {
    const sessions = context
      ? this.store.sql.all("SELECT hash AS session FROM sessions WHERE owner=? AND role='mobile'", owner)
      : this.store.sql.all('SELECT v.session FROM views v JOIN sessions s ON s.hash=v.session WHERE s.owner=?', owner);
    const devices = context ? this.devices(owner, this.now()) : [];
    const prefs = context ? this.store.user(owner).preferences : null;
    for (const { session } of sessions) {
      const view = this.store.view(session);
      // `context` names a computer when only phones showing that computer are affected.
      const affected = context === true || (context && desktopState(devices, prefs, view, this.now(), this.quickPicker, undefined, undefined, this.catalogRange).focus.deviceID === context);
      if (affected) {
        this.store.saveView(session, { ...view, pickerOpen: false, pickerPage: undefined, pickerPath: undefined, revision: (view.revision ?? 0) + 1 });
        continue;
      }
      if (!view.pickerOpen) continue;
      const state = desktopState(this.devices(owner, this.now()), this.store.user(owner).preferences, view, this.now(), this.quickPicker, undefined, undefined, this.catalogRange);
      if (reset || (deviceID !== null && view.deviceID === deviceID) || !state.providerPicker.isOpen) {
        this.store.saveView(session, { ...view, pickerOpen: false, pickerPage: undefined, pickerPath: undefined, revision: (view.revision ?? 0) + 1 });
      }
    }
  }
  async serial(key, action) {
    const previous = this.serialTasks.get(key) ?? Promise.resolve();
    const next = previous.catch(() => {}).then(action);
    this.serialTasks.set(key, next);
    try { return await next; } finally { if (this.serialTasks.get(key) === next) this.serialTasks.delete(key); }
  }
  /**
   * Run after the response; the host keeps the work alive (`waitUntil` in the Worker). Work items do not
   * wait for each other: one account's slow APNs answer must not delay another account's update.
   */
  later(work) {
    const run = Promise.resolve().then(work).catch(() => {});
    this.inflight.add(run);
    run.finally(() => this.inflight.delete(run));
  }
  /** Everything started with `later` that has not finished yet, or undefined when there is none. */
  get pending() { return this.inflight.size ? Promise.all([...this.inflight]) : undefined; }

  /**
   * Starts, updates and ends Live Activities. Triggered by changes for one owner,
   * and by the alarm for whatever is due. Returns nothing; schedules its next run.
   */
  tick(owner, { queue } = {}) {
    // One pass at a time per account (and one for the alarm's all-accounts pass); a pass requested
    // meanwhile runs after it, never instead of it. Accounts do not queue behind each other.
    const key = queue ?? owner ?? '*';
    const run = (this.ticking.get(key) ?? Promise.resolve()).then(() => this.pass(owner));
    const settled = run.catch(() => {});
    this.ticking.set(key, settled);
    settled.then(() => { if (this.ticking.get(key) === settled) this.ticking.delete(key); });
    return run;
  }
  async pass(owner) {
    let due = Infinity;
    try {
      const now = this.now();
      if (!owner) this.store.prune(now);
      // Starts and updates run side by side. Each phone's updates stay in order (serial per session),
      // but one phone's slow APNs answer, a start included, holds back no other phone's Island.
      const listedActivities = this.store.activities(owner);
      const updates = listedActivities.map(listed =>
        this.serial(`activity:${listed.session}`, () => this.updateActivity(listed)).catch(() => now + 60));
      const [startDue, dues] = await Promise.all([this.startActivities(owner, now, this.starterPlan ? listedActivities : undefined), Promise.all(updates)]);
      due = Math.min(due, startDue, ...dues);
    } finally {
      due = Math.min(due, this.store.nextExpiry());
      // Awaited: the host's alarm handler finishes only once the next alarm is set, and a failure to set
      // it fails the handler, which Cloudflare retries.
      if (due !== Infinity) {
        // Work after a response swallows this failure, and an unchanged heartbeat runs no pass: without
        // asking for recovery, nothing would set the alarm again.
        try { await this.schedule(due); } catch (error) { this.recovery = true; throw error; }
      }
    }
  }
  async startActivities(owner, now, listedActivities) {
    let due = Infinity;
    const starts = [];
    const live = new Set((listedActivities ?? this.store.activities(owner)).filter(a => !a.data.ending).map(a => a.session));
    for (const starter of this.store.starters(owner)) {
      const authorization = this.store.one('SELECT * FROM sessions WHERE hash=?', starter.session);
      if (!authorization || authorization.owner !== starter.owner || authorization.role !== 'mobile' || authorization.expires <= now) {
        this.store.run('DELETE FROM starters WHERE session=?', starter.session);
        continue;
      }
      let state;
      const plan = this.starterPlan?.(Boolean(starter.data.suppressed), Boolean(starter.data.token),
        live.has(starter.session), starter.data.startedAt ?? 0, now, START_COOLDOWN,
        () => this.state(starter.owner, starter.session, now));
      if (plan) {
        if (plan.clear) { delete starter.data.suppressed; this.store.saveStarter(starter); }
        if (!plan.state) { due = Math.min(due, plan.due); continue; }
        state = plan.state;
      } else {
        state = this.state(starter.owner, starter.session, now);
        if (state.connection !== 'connected') continue;
        if (starter.data.suppressed) {
          if (state.workingCount + state.waitingCount === 0) {
            delete starter.data.suppressed; this.store.saveStarter(starter);
          }
          continue;
        }
        if (!starter.data.token || live.has(starter.session)) continue;
        if (state.workingCount + state.waitingCount === 0) continue;
        const next = (starter.data.startedAt ?? 0) + START_COOLDOWN;
        if (now < next) { due = Math.min(due, next); continue; }
      }
      starter.data.startedAt = now; this.store.saveStarter(starter);
      due = Math.min(due, now + START_COOLDOWN);
      // A token registered while this start was in flight is left as it is, but still gets its turn:
      // the pass returns when that token may be tried, so an alarm wakes the relay then.
      const replaced = current => current ? Math.max(now + 1, (current.data.startedAt ?? 0) + START_COOLDOWN) : Infinity;
      const retry = () => {
        // Not refused, just not delivered: try again in a minute rather than after the full cooldown,
        // and make sure something wakes the relay then.
        const current = this.store.starter(starter.session);
        if (current?.data.token !== starter.data.token) return replaced(current);
        if (current.data.startedAt !== now) return Infinity;
        current.data.startedAt = now - START_COOLDOWN + START_RETRY; this.store.saveStarter(current);
        return now + START_RETRY;
      };
      const session = state.sessions[0];
      const name = state.providers.find(p => p.id === session?.providerID)?.name ?? 'CodeRim';
      const payload = activityPayload(state, now, 'start', {
        attributes: { connectionID: starter.session, displayName: 'CodeRim' },
        alert: { title: name, body: state.waitingCount > 0 ? 'Needs your input' : 'Working on your computer' } });
      starts.push((async () => {
        try {
          const result = await this.push(starter.data.token, payload, { priority: 10 });
          if (rejectedToken(result)) {
            // Only the token APNs refused. The phone may have registered a new one while this was in flight.
            const current = this.store.starter(starter.session);
            if (current?.data.token !== starter.data.token) return replaced(current);
            this.store.run('DELETE FROM starters WHERE session=? AND data=?', starter.session, JSON.stringify(starter.data));
            return Infinity;
          }
          return result.status === 200 ? Infinity : retry();
        } catch { return retry(); }
      })());
    }
    return Math.min(due, ...await Promise.all(starts));
  }
  async updateActivity(listed) {
    const activity = this.store.activity(listed.id);
    if (!activity) return Infinity;
    const now = this.now(), a = activity.data;
    if (now - a.createdAt >= ACTIVITY_LIFETIME) { this.store.deleteActivity(activity.id); return Infinity; }
    const session = this.store.one('SELECT expires FROM sessions WHERE hash=?', activity.session);
    if (!session || session.expires <= now || now - a.createdAt >= ACTIVITY_LIFETIME - 360) a.ending = true;
    const state = this.state(activity.owner, activity.session, now);
    // Automatic task activities end shortly after work stops. A person who tapped "Show now"
    // keeps a usage glance through idle time, bounded by ActivityKit's lifetime.
    if (!a.ending) {
      if (working(state) || a.manualUntil > now) {
        if (a.idleSince) { delete a.idleSince; this.store.saveActivity(activity); }
      }
      else if (!a.idleSince) { a.idleSince = now; this.store.saveActivity(activity); }
      else if (now - a.idleSince >= IDLE_END) a.ending = true;
    }
    const clearedContent = a.ending && Object.hasOwn(a, 'sentKey');
    if (clearedContent) delete a.sentKey;
    const key = JSON.stringify({ ...state, updatedAt: 0, staleAt: 0, dataVersion: 0, evaluatedAt: 0 });
    const navigated = a.sentRevision !== undefined && a.sentRevision !== state.viewRevision;
    const changed = a.ending || a.needsPush || navigated || key !== a.sentKey;
    // A computer that goes quiet sends nothing more, so nothing else wakes the relay when its connection
    // lapses. Wake then, so the idle clock starts and the Island ends IDLE_END later.
    // A reading also turns stale with time alone, when its limit resets or it grows old; a computer asleep
    // sends nothing then either, so the relay wakes to show it.
    const idleDue = a.ending ? Infinity
      : Math.min(a.manualUntil > now ? a.manualUntil : a.idleSince ? a.idleSince + IDLE_END : working(state) ? state.staleAt : Infinity,
        freshUntil(state, now));
    if (!changed) return Math.min(idleDue, a.createdAt + ACTIVITY_LIFETIME - 360);
    // APNs budgets Live Activity updates; space routine ones 15 seconds apart.
    if (!a.ending && !a.needsPush && !navigated && now - a.sentAt < 15) return a.sentAt + 15;
    // APNs timestamps order deliveries. Never enqueue competing content in the same second.
    if (Math.floor(a.lastEnqueuedAt ?? a.sentAt) >= Math.floor(now)) {
      if (clearedContent) this.store.saveActivity(activity);
      return now + 1;
    }
    if (a.retryAfter && now < a.retryAfter) {
      if (clearedContent) this.store.saveActivity(activity);
      return a.retryAfter;
    }
    const alert = state.notice && a.noticeDay !== day(now) ? { title: 'CodeRim', body: state.notice } : undefined;
    try {
      a.lastEnqueuedAt = now; this.store.saveActivity(activity);
      const result = await this.push(a.token, activityPayload(state, now, a.ending ? 'end' : 'update', { alert }),
        { priority: alert || state.waitingCount > 0 ? 10 : 5 });
      const current = this.store.activity(activity.id);
      if (!current || current.data.token !== a.token) return Infinity;
      if (rejectedToken(result)
          || (result.status === 200 && a.ending)) { this.store.deleteActivity(activity.id); return Infinity; }
      if (result.status === 200) {
        Object.assign(current.data, { sentAt: now, sentRevision: state.viewRevision, retryAfter: 0, needsPush: false,
          ...(alert ? { noticeDay: day(now) } : {}) });
        // A late answer for an earlier update cannot restore content cleared by logout/deletion.
        if (current.data.ending) delete current.data.sentKey;
        else current.data.sentKey = key;
        this.store.saveActivity(current);
        return Math.min(idleDue, a.createdAt + ACTIVITY_LIFETIME - 360);
      }
      current.data.retryAfter = now + 60; this.store.saveActivity(current); return now + 60;
    } catch {
      const current = this.store.activity(activity.id);
      if (current && current.data.token === a.token) { current.data.retryAfter = now + 60; this.store.saveActivity(current); }
      return now + 60;
    }
  }
}
