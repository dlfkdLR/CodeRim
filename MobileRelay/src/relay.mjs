import { EXPLICIT } from './expiry.mjs';
import { removalVersion } from './store.mjs';
import { activityCommand, registerActivity, START_COOLDOWN } from './activity-registration.mjs';
import { POLL, AFTER_WAIT, CLAIM, EXPIRED, WAIT, PENDING, USED, INVALID, KEEP, WRAP, jsPairing } from './pairing.mjs';
import { settleStarter } from './starter-settlement.mjs';
import { JSRateWindows, DENIED, INCREMENT } from './admission.mjs';
import { digest, secret, sealPairingGrant, openPairingGrant } from './crypto.mjs';
import { HTTPError, requireValue, preferences, sanitizeSnapshot, activityPayload, desktopState, navigate, selectProvider, selectDevice,
  deviceLabel, eligibleProviders, ONLINE_WINDOW, READING_AGE } from './model.mjs';

export { FREE_DAILY } from './budget.mjs';
import { FREE_DAILY, RelayBudget, relayClock } from './budget.mjs';
import { BEGIN_IDLE, CLEAR_IDLE, CLEAR_CONTENT, END, REMOVE, RETRY,
  jsActivityDelivery, refusedUpdateToken } from './activity-delivery.mjs';
export const HEARTBEAT = { normal: 300, busy: 600, critical: 1800 };


function sameSnapshot(previous, next, snapshotEquality) {
  if (!previous) return false;
  // A change to a known reading proves inequality without serializing both full reports.
  if (Array.isArray(previous.providers) && Array.isArray(previous.sessions)) {
    if (previous.providers.length !== next.providers.length || previous.sessions.length !== next.sessions.length) return false;
    // For small reports native JSON serialization costs less than inspecting every field.
    if (snapshotEquality && previous.providers.length + previous.sessions.length >= 16) {
      const equal = snapshotEquality(previous, next);
      if (equal !== undefined) return equal;
    }
    for (let i = 0; i < previous.providers.length; i++) {
      const before = previous.providers[i], after = next.providers[i];
      if ((typeof before?.state === 'string' && before.state !== after.state)
          || (Number.isFinite(before?.todayTokens) && before.todayTokens !== after.todayTokens)
          || (Number.isFinite(before?.updatedAt) && before.updatedAt !== after.updatedAt)) return false;
    }
  }
  return JSON.stringify({ ...previous, generatedAt: 0 }) === JSON.stringify({ ...next, generatedAt: 0 });
}
function providerCatalogChanged(before, after) {
  if (Array.isArray(before)) {
    let changed = before.length !== after.length;
    let index = 0;
    for (const provider of before) {
      if (typeof provider?.id !== 'string' || typeof provider.name !== 'string') break;
      if (!changed && (provider.id !== after[index].id || provider.name !== after[index].name)) changed = true;
      index++;
    }
    if (index === before.length) return changed;
  }
  // Restored rows can lack the array or contain unusual members. Keep the
  // release's projection and its errors before replacing any stored snapshot.
  const catalog = providers => JSON.stringify(providers.map(p => [p.id, p.name]));
  return catalog(before) !== catalog(after);
}
// Actions shared with the default Worker's Rust device_report export.
const REPORT_CONTENT = 1, REPORT_DEADLINE = 2, REPORT_TICK = 4;
function deviceReport(changed, received, seen, previousWindow, nextWindow, now) {
  if (changed) return REPORT_CONTENT | REPORT_TICK;
  return (previousWindow !== nextWindow ? REPORT_DEADLINE : 0)
    | (now >= Math.max(received, seen) + previousWindow ? REPORT_TICK : 0);
}
const day = now => Math.floor(now / 86400);

/**
 * Work is happening on a computer the relay still hears from. The last snapshot of a computer that went
 * quiet keeps whatever it showed then; that neither starts an Island nor keeps one from ending.
 */
const working = state => state.connection === 'connected' && state.workingCount + state.waitingCount > 0;
/** When the first reading shown as current turns stale by time alone. */
function freshUntil(state, now) {
  let earliest = Infinity;
  for (const provider of state.providers) {
    if (provider.state !== 'ready' && provider.state !== 'partial') continue;
    const stale = provider.updatedAt ? provider.updatedAt + READING_AGE + 1 : Infinity;
    if (stale > now) earliest = Math.min(earliest, stale);
    for (const window of provider.windows) {
      const reset = window.resetsAt ?? Infinity;
      if (reset > now) earliest = Math.min(earliest, reset);
    }
  }
  return earliest;
}

export class Relay {
  constructor({ store, push = async () => ({ status: 200 }), now = relayClock, budgets = FREE_DAILY,
    pollWait = 20000, schedule = () => {}, pushConfigured = true, quickPicker, snapshotRead, budgetPolicy, admission }) {
    Object.assign(this, { store, push, now, budgets, pollWait, schedule, pushConfigured, quickPicker, snapshotRead });
    this.serialTasks = new Map();
    this.ticking = new Map();
    this.inflight = new Set();
    this.rateLimits = admission ?? new JSRateWindows();
    this.waiters = new Map();
    this.pairing = jsPairing;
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
    const action = this.rateLimits.durable(row, now, maximum);
    if (action === DENIED) throw new HTTPError(429, 'try_again_later');
    if (action === INCREMENT) {
      this.store.run('UPDATE limits SET count=count+1 WHERE key=?', id);
    } else this.store.run('INSERT OR REPLACE INTO limits VALUES (?,?,?)', id, 1, now + period);
  }
  limit(key, maximum, period = 60) {
    this.rateLimits.limit(key, maximum, period, this.now());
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
  async route(method, path, body, bearer, ip, versionedSelection = false) {
    this.enter(method, path, ip);
    return this.dispatch(method, path, body, bearer, ip, versionedSelection);
  }
  async dispatch(method, path, body, bearer, ip, versionedSelection = false) {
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
      const proof = this.pairProof(body);
      let pair = this.pairRow(body.id);
      const action = this.pairAction(POLL, pair, proof, now);
      if (action === WAIT) {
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
        pair = this.pairRow(body.id);
      }
      // Only the waiter yielded. An immediate redelivery can reuse the same row,
      // but still checks the current clock against its deadline.
      const settledAt = this.now();
      if ((action === WAIT || settledAt !== now) && this.pairAction(AFTER_WAIT, pair, proof, settledAt) === PENDING) {
        return { pending: true, expiresAt: pair.expires };
      }
      // Kept until the computer uses the token (its first snapshot) or the code expires: an answer lost on
      // the way, or a poll the computer gave up on, is answered again with the same token.
      const data = JSON.parse(pair.data);
      let token;
      try {
        const context = { pairID: pair.id, owner: pair.owner, session: data.session };
        const sealed = Object.hasOwn(data, 'grant');
        token = sealed ? openPairingGrant(data.grant, body.secret, context) : data.token;
        const verified = typeof token === 'string' && token.length <= 128 && digest(token) === data.session;
        const disposition = this.pairing.grant(verified, sealed, Object.hasOwn(data, 'token'), data.token === token);
        if (disposition === INVALID) throw Error('Invalid pairing grant');
        // Pending offers written by the previous version are rewrapped only when
        // their authorized holder supplies the QR secret; no server key is added.
        if (disposition !== KEEP) {
          const safe = { ...data, grant: disposition === WRAP ? sealPairingGrant(token, body.secret, context) : data.grant };
          delete safe.token;
          store.run('UPDATE pairs SET data=? WHERE id=?', JSON.stringify(safe), pair.id);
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
      const proof = this.pairProof(body);
      const pair = this.pairRow(body.id);
      if (this.pairAction(CLAIM, pair, proof, now) === USED) throw new HTTPError(409, 'pairing_used');
      // Expired computers must pair again anyway, so they never hold a place under the limit.
      requireValue(store.hasPairingSlot(session.owner, now, 16, this.pairing), 'device_limit');
      const { label: stored } = JSON.parse(pair.data);
      if (!stored || typeof stored !== 'object' || Array.isArray(stored)
          || Object.keys(stored).some(key => key !== 'platform' && key !== 'name'))
        throw new HTTPError(401, 'pairing_expired');
      // Pairing start already trimmed and truncated the label. Trimming again
      // would remove a space that landed at the truncation boundary.
      if (typeof stored.name !== 'string' || !['macOS', 'windows'].includes(stored.platform))
        throw new HTTPError(401, 'pairing_expired');
      const label = { platform: stored.platform, name: stored.name };
      const result = store.transaction(() => {
        const token = store.issue(session.owner, 'desktop', now), deviceID = secret(), hash = digest(token.token);
        const grant = sealPairingGrant(token.token, body.secret, { pairID: pair.id, owner: session.owner, session: hash });
        store.addDevice(session.owner, { ...label, id: deviceID, session: hash, snapshot: null, receivedAt: 0 });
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
      store.transaction(() => {
        this.endActivities(store.activities(session.owner).filter(a => a.session === session.hash));
        store.revoke(session.hash, EXPLICIT, { login: session });
        this.settlePickers(session.owner, { context: session.role === 'desktop' });
      });
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'DELETE' && path === '/v1/account') {
      store.transaction(() => {
        this.endActivities(store.activities(session.owner));
        for (const { hash } of store.sql.all('SELECT hash FROM sessions WHERE owner=?', session.owner)) store.revoke(hash);
        // Expiry can preserve a restored computer after its credential has expired.
        for (const { session: orphan } of store.sql.all(`SELECT d.session FROM devices d
          WHERE d.owner=? AND NOT EXISTS (SELECT 1 FROM sessions s WHERE s.hash=d.session)`, session.owner)) store.removeSessionState(orphan);
        // A restored computer can reference another account's still-live login.
        store.run('DELETE FROM devices WHERE owner=?', session.owner);
        store.run('DELETE FROM users WHERE id=?', session.owner);
      });
      // The endings go out now, not whenever the next alarm happens to run.
      this.later(() => this.tick(session.owner));
      return { ok: true };
    }
    if (method === 'GET' && path === '/v1/snapshot') return this.response(session, now, user, versionedSelection);
    if (method === 'POST' && path === '/v1/view') {
      // View changes must not queue behind APNs: a slow push otherwise blocks the next Island tap.
      return this.serial(`view:${session.hash}`, () => {
        // Waiting for a push must not outlive revocation or reuse an old view.
        store.auth(bearer, 'mobile', this.now());
        const previous = store.view(session.hash);
        requireValue(body.expectedRevision === undefined || Number.isSafeInteger(body.expectedRevision));
        if (body.expectedRevision !== undefined && body.expectedRevision !== (previous.revision ?? 0)) return this.response(session, this.now(), undefined, versionedSelection);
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
            : navigate(devices, freshUser.preferences, previous, body.axis, body.direction, this.now(), { groupID: body.groupID, pickerVersion: body.pickerVersion, quickPicker: this.quickPicker, catalogRange: this.catalogRange, pickerAction: this.pickerAction });
        store.saveView(session.hash, view);
        // The relay's own bookkeeping for the new screen (its idle clock, its next wake) follows now.
        this.later(() => this.tick(session.owner));
        return this.response(session, this.now(), undefined, versionedSelection);
      });
    }
    // The public Worker never executes this POST. A phone holding a confirmed
    // selection can therefore safely contact a relay that rolled back since its GET.
    const confirmedRemoval = method === 'POST' && path === '/v1/device-removals';
    if (confirmedRemoval || (method === 'DELETE' && path.startsWith('/v1/devices/'))) {
      const id = confirmedRemoval ? body?.deviceID : path.slice('/v1/devices/'.length);
      if (confirmedRemoval) requireValue(typeof id === 'string' && id.length > 0 && id.length <= 256);
      store.transaction(() => {
        const desktopSession = store.removalSession(session.owner, id, now, body?.removalVersion, confirmedRemoval || versionedSelection);
        if (desktopSession == null) throw new HTTPError(404, 'not_found');
        store.revoke(desktopSession, EXPLICIT, { selectedOwner: session.owner });
        this.settlePickers(session.owner, { context: true });
      });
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
      // Unconventional restored deadlines can authorize a request while the
      // original read considers the device offline. Keep that projection intact.
      const all = session.expires > now ? undefined : store.devices(session.owner, now, session.hash);
      const reporting = all ? undefined : store.reportingDevice(session.owner, session.hash, now);
      const device = all ? all.find(d => d.session === session.hash) : reporting?.device;
      if (!device) throw new HTTPError(401, 'pairing_required');
      const label = deviceLabel({ platform: device.platform, name: body.name });
      requireValue(label.name.length > 0);
      if (device.name !== label.name) {
        device.name = label.name;
        if (this.renameRevision && reporting && !reporting.needsValidation) {
          const siblings = reporting.hasSiblings ? store.renameVersions(session.owner, session.hash) : [];
          const seq = this.renameRevision(user.dataFloor ?? 0, device.seq ?? 0, siblings);
          device.seq = seq ?? (this.contentSequence(session.owner) + 1);
        } else {
          const devices = all ?? store.devices(session.owner, now, session.hash);
          device.seq = this.nextDeviceSequence(session.owner, devices, user, now);
        }
        store.transaction(() => {
          store.saveDevice(session.owner, device);
          this.settlePickers(session.owner, { context: device.id });
        });
        this.later(() => this.tick(session.owner));
      }
      return { ok: true };
    }
    if (method === 'POST' && path === '/v1/snapshot') {
      const reporting = store.reportingDevice(session.owner, session.hash, now);
      if (!reporting) throw new HTTPError(401, 'pairing_required');
      const { device, hasSiblings, needsValidation } = reporting;
      const next = sanitizeSnapshot(body, now, this.snapshotSanitizer);
      // The computer has its token: the pairing that handed it over is finished.
      if (!device.receivedAt) {
        for (const p of store.sql.all('SELECT id, data FROM pairs WHERE owner=?', session.owner)) {
          if (JSON.parse(p.data).session === session.hash) store.run('DELETE FROM pairs WHERE id=?', p.id);
        }
      }
      const interval = HEARTBEAT[this.level()], onlineWindow = Math.max(ONLINE_WINDOW, interval + 60);
      const lastSeen = this.seen.get(device.id) ?? 0;
      const previousWindow = device.onlineWindow ?? ONLINE_WINDOW;
      // Steady unchanged content is a heartbeat: remembered in memory, never written.
      const changed = !device.receivedAt || !sameSnapshot(device.snapshot, next, this.snapshotEquality);
      const plan = this.deviceReport?.(changed, device.receivedAt, lastSeen, previousWindow, onlineWindow, now)
        ?? deviceReport(changed, device.receivedAt, lastSeen, previousWindow, onlineWindow, now);
      if (plan & REPORT_CONTENT) {
        const previousProviders = device.snapshot == null ? [] : device.snapshot.providers;
        const catalogChanged = providerCatalogChanged(previousProviders, next.providers);
        // Written with the content it numbers, so it costs no extra row write.
        if (needsValidation) {
          device.seq = this.contentSequence(session.owner) + 1;
        } else {
          const versions = this.snapshotRead && hasSiblings
            ? [device, ...store.otherDeviceVersions(session.owner, session.hash)] : [device];
          device.seq = this.nextDeviceSequence(session.owner, versions, user, now);
        }
        device.snapshot = next; device.receivedAt = now; device.onlineWindow = onlineWindow;
        store.transaction(() => {
          store.saveDevice(session.owner, device);
          if (catalogChanged || eligibleProviders(device, user.preferences).length < 2) {
            this.settlePickers(session.owner, { deviceID: device.id, context: catalogChanged && previousProviders.length > 0 ? device.id : false });
          }
        });
      } else if (plan & REPORT_DEADLINE) {
        // Persist the advertised deadline once per interval change, without changing the content sequence.
        device.onlineWindow = onlineWindow; device.receivedAt = now;
        store.saveDevice(session.owner, device);
      }
      this.seen.set(device.id, now);
      if (plan & REPORT_TICK) this.later(() => this.tick(session.owner));
      return { ok: true, interval, notice: this.notice() };
    }
    const command = activityCommand(method, path);
    if (command) return registerActivity(this, command, session, body, now);
    throw new HTTPError(404, 'not_found');
  }

  pairProof(body) {
    requireValue(typeof body.id === 'string' && body.id.length <= 64 && typeof body.secret === 'string' && body.secret.length <= 64);
    return digest(body.secret);
  }
  pairRow(id) { return this.store.one('SELECT * FROM pairs WHERE id=?', id); }
  pairAction(command, pair, proof, now) {
    const action = this.pairing.offer(command, pair?.secret === proof, Number(pair?.expires), now, Boolean(pair?.owner));
    if (action === EXPIRED) throw new HTTPError(401, 'pairing_expired');
    return action;
  }

  endActivities(activities) {
    for (const activity of activities) {
      activity.data.ending = true;
      delete activity.data.sentKey;
      this.store.saveActivity(activity);
    }
  }

  response(session, now, user = this.store.user(session.owner), versionedSelection = false) {
    const devices = this.devices(session.owner, now);
    const sortedCatalog = this.providerUnion?.(session.owner, devices);
    let providers;
    if (!sortedCatalog) {
      providers = new Map();
      for (const device of devices) for (const p of device.snapshot?.providers ?? []) providers.set(p.id, { id: p.id, name: p.name });
    }
    const view = this.snapshotRead ? this.store.view(session.hash) : undefined;
    const projection = this.snapshotRead?.(devices, view, user.dataFloor ?? 0, now);
    const context = this.snapshotRead && { user, view, projection };
    const details = {};
    const state = this.state(session.owner, session.hash, now, devices, context, details);
    const displayProviders = details.eligible.map(p => ({ id: p.id, name: p.name }));
    return { state, preferences: user.preferences, displayProviders, notice: this.notice(),
      pushConfigured: this.pushConfigured,
      availableProviders: sortedCatalog ?? [...providers.values()].sort((a,b) => a.name.localeCompare(b.name)),
      devices: devices.map((d, i) => ({ id: d.id, name: d.name, platform: d.platform,
        ...(versionedSelection && { removalVersion: removalVersion(session.owner, d.id, d.session) }),
        online: projection ? Boolean(projection.online & (1 << i)) : d.receivedAt > 0 && now < d.receivedAt + (d.onlineWindow ?? ONLINE_WINDOW),
        lastSeen: d.receivedAt })) };
  }
  state(owner, sessionHash, now, devices = this.devices(owner, now), context, details) {
    const user = context ? context.user : this.store.user(owner), view = context ? context.view : this.store.view(sessionHash);
    // Pushes and foreground reads use the same account-local device rows. Compute this at the start
    // of each synchronous state read, including when two queued activity updates run far apart.
    const projection = context ? context.projection : this.snapshotRead?.(devices, view, user.dataFloor ?? 0, now);
    const state = desktopState(devices, user.preferences, view, now, this.quickPicker, projection?.focused, this.activitySessions, this.catalogRange, this.readingPolicy, details);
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
    // Preparing the join costs more for an empty or single-phone pass. Remember
    // only which scope had several rows. Every pass still reads the actual rows.
    const scope = owner || null;
    const hint = this.largeStarterScope;
    const writes = this.store.writes;
    const joined = this.starterSettlement && hint?.scope === scope && hint.writes === writes
      && now >= hint.observed && now < hint.until;
    const starters = joined ? this.store.starterSessions(owner) : this.store.starters(owner);
    // A write can change later logins through SQLite triggers. Avoid prefetching
    // repeatedly for a scope that sends or retires registrations on every pass.
    if (hint?.scope === scope) this.largeStarterScope = undefined;
    const remember = this.starterSettlement && starters.length >= 4;
    let expires = Infinity;
    for (const starter of starters) {
      const useJoined = joined && this.store.writes === writes;
      const login = useJoined ? starter : this.store.one('SELECT * FROM sessions WHERE hash=?', starter.session);
      if (!login || (useJoined ? login.loginOwner : login.owner) !== starter.owner
          || !this.store.validSession(login, 'mobile', now)) {
        this.store.run('DELETE FROM starters WHERE session=?', starter.session);
        continue;
      }
      if (remember) expires = typeof login.expires === 'number' ? Math.min(expires, login.expires) : -Infinity;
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
      const session = state.sessions[0];
      const name = state.providers.find(p => p.id === session?.providerID)?.name ?? 'CodeRim';
      const payload = activityPayload(state, now, 'start', {
        attributes: { connectionID: starter.session, displayName: 'CodeRim' },
        alert: { title: name, body: state.waitingCount > 0 ? 'Needs your input' : 'Working on your computer' } });
      starts.push((async () => {
        try {
          const result = await this.push(starter.data.token, payload, { priority: 10 });
          return settleStarter(this.store, starter, now, result, this.starterSettlement);
        } catch { return settleStarter(this.store, starter, now, { status: 0 }, this.starterSettlement); }
      })());
    }
    // Re-read individually after an intervening write, a clock reversal, login
    // expiry, or a starter reaching its next attempt.
    if (remember && this.store.writes === writes) {
      this.largeStarterScope = {scope, writes, observed:now, until:Math.min(expires, due)};
    }
    return Math.min(due, ...await Promise.all(starts));
  }
  async updateActivity(listed) {
    const activity = this.store.activity(listed.id);
    if (!activity) return Infinity;
    const now = this.now(), a = activity.data;
    const policy = this.activityDelivery?.(a, now) ?? jsActivityDelivery;
    const age = policy.age(now, a.createdAt);
    if (age === 2) { this.store.deleteActivity(activity.id); return Infinity; }
    const session = this.store.one('SELECT expires FROM sessions WHERE hash=?', activity.session);
    const timing = {};
    const state = this.state(activity.owner, activity.session, now, undefined, undefined, timing);
    const busy = working(state);
    const phase = policy.phase(!this.store.validSession(session, null, now) || age === 1,
      a.ending, busy, now, a.manualUntil, a.idleSince);
    if (phase === END) a.ending = true;
    if (phase === BEGIN_IDLE || phase === CLEAR_IDLE) {
      if (phase === CLEAR_IDLE) delete a.idleSince;
      else a.idleSince = now;
      this.store.saveActivity(activity);
    }
    const clearedContent = a.ending && Object.hasOwn(a, 'sentKey');
    if (clearedContent) delete a.sentKey;
    const navigated = a.sentRevision !== undefined && a.sentRevision !== state.viewRevision;
    const urgent = Boolean(a.ending || a.needsPush || navigated);
    const contentKey = () => JSON.stringify({ ...state, updatedAt: 0, staleAt: 0, dataVersion: 0, evaluatedAt: 0 });
    let key = urgent ? undefined : contentKey();
    // Wake even without a new report when the computer, a reading, or the manual glance expires.
    const wake = policy.wake(a.ending, busy, now, a.manualUntil, a.idleSince, state.staleAt,
      a.ending ? Infinity : (timing.nextChange ?? freshUntil(state, now)), a.createdAt);
    const due = policy.hold(now, a.sentAt, a.lastEnqueuedAt ?? a.sentAt,
      a.retryAfter, urgent, key !== a.sentKey, wake);
    if (due !== undefined) {
      if (clearedContent) this.store.saveActivity(activity);
      return due;
    }
    const envelope = policy.envelope(Boolean(state.notice), a.noticeDay === day(now), state.waitingCount > 0);
    const alert = envelope === 2 ? { title: 'CodeRim', body: state.notice } : undefined;
    if (!a.ending && key === undefined) key = contentKey();
    try {
      a.lastEnqueuedAt = now; this.store.saveActivity(activity);
      const result = await this.push(a.token, activityPayload(state, now, a.ending ? 'end' : 'update', { alert }),
        { priority: envelope ? 10 : 5 });
      const current = this.store.activity(activity.id);
      if (!current || current.data.token !== a.token) return Infinity;
      const status = result.status;
      const action = policy.reply(status, status === 400 && refusedUpdateToken(result.reason), a.ending, current.data.ending);
      if (action === REMOVE) { this.store.deleteActivity(activity.id); return Infinity; }
      if (action !== RETRY) {
        Object.assign(current.data, { sentAt: now, sentRevision: state.viewRevision, retryAfter: 0, needsPush: false,
          ...(alert ? { noticeDay: day(now) } : {}) });
        // A late update cannot restore content cleared by logout or deletion.
        if (action === CLEAR_CONTENT) delete current.data.sentKey;
        else current.data.sentKey = key;
        this.store.saveActivity(current);
        return wake;
      }
      current.data.retryAfter = policy.retry(now); this.store.saveActivity(current); return current.data.retryAfter;
    } catch {
      const current = this.store.activity(activity.id);
      const retry = policy.retry(now);
      if (current && current.data.token === a.token) { current.data.retryAfter = retry; this.store.saveActivity(current); }
      return retry;
    }
  }
}
