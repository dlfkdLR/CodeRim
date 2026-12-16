import { jsPairing, OPEN, INSPECT } from './pairing.mjs';
import { digest, secret } from './crypto.mjs';
import { defaultPreferences, HTTPError } from './model.mjs';

import { EXPLICIT, OFFER, SESSION, ORPHAN, KEEP, READ_OWNER, SAVE_FLOOR, PRESERVE_DEVICE, retirementAction } from './expiry.mjs';
import { SIGN_IN, WRONG_ROLE, CURRENT, CHECK_DESKTOP, jsSessionAccess } from './session-access.mjs';

// Both cases need the original row-by-row parsing and expiry checks after a restore.
// Keep the predicate identical in the partial index and its lookup.
const needsDeviceValidation = "CASE WHEN typeof(data)='text' AND json_valid(data) THEN json_type(data)='null' ELSE 1 END";
export function removalVersion(owner, id, session) {
  return digest(JSON.stringify(['CodeRim device removal', owner, id, session]));
}

function conflictsWithPairing(data, row) {
  return data != null && ((Object.hasOwn(data, 'id') && data.id !== row.id)
    || (Object.hasOwn(data, 'session') && data.session !== row.session));
}

function pairedData(row, writingSession) {
  const data = JSON.parse(row.data);
  if (row.session === writingSession && conflictsWithPairing(data, row)) throw new HTTPError(401, 'pairing_required');
  return data;
}

export class Store {
  /** @param sql `durableSQL(storage)` in the Worker, `nodeSQL()` in tests. */
  constructor(sql, sessionAccess = jsSessionAccess, expiryPolicy) {
    this.sql = sql;
    this.sessionAccess = sessionAccess;
    this.expiryPolicy = expiryPolicy;
    sql.exec(`CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS sessions (hash TEXT PRIMARY KEY, owner TEXT NOT NULL, role TEXT NOT NULL, expires REAL NOT NULL);
      CREATE TABLE IF NOT EXISTS pairs (id TEXT PRIMARY KEY, secret TEXT NOT NULL, owner TEXT, data TEXT NOT NULL, expires REAL NOT NULL);
      CREATE TABLE IF NOT EXISTS devices (id TEXT PRIMARY KEY, owner TEXT NOT NULL, session TEXT NOT NULL UNIQUE, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS device_removal_guards (id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE);
      CREATE TABLE IF NOT EXISTS device_retention_guards (
        id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE, session TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS views (session TEXT PRIMARY KEY, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS activities (id TEXT PRIMARY KEY, owner TEXT NOT NULL, session TEXT NOT NULL, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS starters (session TEXT PRIMARY KEY, owner TEXT NOT NULL, data TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS limits (key TEXT PRIMARY KEY, count INTEGER NOT NULL, until REAL NOT NULL);
      CREATE INDEX IF NOT EXISTS sessions_owner ON sessions(owner);
      CREATE INDEX IF NOT EXISTS devices_owner ON devices(owner);
      CREATE INDEX IF NOT EXISTS devices_unreadable ON devices(owner) WHERE ${needsDeviceValidation};
      CREATE INDEX IF NOT EXISTS activities_owner ON activities(owner);
      CREATE INDEX IF NOT EXISTS starters_owner ON starters(owner);`);
    // Each pass reads one account's rows through these indexes, so a pass over every account reads in
    // proportion to the accounts, not their square. Saves below update rows in place and never touch
    // the owner columns, so the indexes cost a row write only when a row is added or removed.
  }
  get writes() { return this.sql.writes; }
  get reads() { return this.sql.reads ?? 0; }
  one(query, ...params) { return this.sql.all(query, ...params)[0]; }
  run(query, ...params) { return this.sql.run(query, ...params); }
  transaction(body) { return this.sql.transaction(body); }

  user(id) {
    const row = this.one('SELECT data FROM users WHERE id=?', id);
    return row ? JSON.parse(row.data) : { preferences: defaultPreferences() };
  }
  saveUser(id, value) { this.run('INSERT OR REPLACE INTO users VALUES (?,?)', id, JSON.stringify(value)); }
  issue(owner, role, now) {
    const token = secret(), expiresAt = this.sessionAccess.expiresAt(now);
    this.run('INSERT INTO sessions VALUES (?,?,?,?)', digest(token), owner, role, expiresAt);
    return { token, expiresAt };
  }
  auth(token, role, now) {
    if (typeof token !== 'string' || token.length > 128) throw new HTTPError(401, 'sign_in_required');
    const session = this.one('SELECT * FROM sessions WHERE hash=?', digest(token));
    const access = this.sessionAccess.access(session, role, now);
    if (access === SIGN_IN) throw new HTTPError(401, 'sign_in_required');
    if (access === WRONG_ROLE) throw new HTTPError(403, 'wrong_device_role');
    if (access > CURRENT) {
      if (access === CHECK_DESKTOP) this.checkDevicePairing(session);
      session.expires = this.sessionAccess.expiresAt(now);
      this.run('UPDATE sessions SET expires=? WHERE hash=?', session.expires, session.hash);
    }
    return session;
  }
  // An activity may check an existing session without extending its lifetime.
  validSession(row, role, now) { return this.sessionAccess.access(row, role, now) >= CURRENT; }
  devices(owner, now, writingSession) {
    return this.sql.all("SELECT d.*, s.expires FROM devices d LEFT JOIN sessions s ON d.session=s.hash AND s.owner=d.owner AND s.role='desktop' WHERE d.owner=? ORDER BY d.rowid", owner)
      .map(row => { const data = pairedData(row, writingSession); return { ...data, id: row.id, session: row.session,
        receivedAt: row.expires > now ? data.receivedAt : 0 }; });
  }
  checkDevicePairing(session) {
    const row = this.one('SELECT id, session, data FROM devices WHERE owner=? AND session=?', session.owner, session.hash);
    if (!row) return;
    let data;
    try { data = JSON.parse(row.data); }
    catch { return; } // Preserve the existing request-specific handling of unreadable payloads.
    if (conflictsWithPairing(data, row)) throw new HTTPError(401, 'pairing_required');
  }
  reportingDevice(owner, session, now) {
    // The desktop was just authenticated. For a single computer the paired row
    // is the only payload to validate. With siblings the partial index detects damaged rows.
    const row = this.one(`SELECT id, session, data, EXISTS(
        SELECT 1 FROM devices sibling WHERE sibling.owner=d.owner AND sibling.session<>d.session
      ) AS hasSiblings FROM devices d WHERE owner=? AND session=?`, owner, session);
    const needsValidation = Boolean(row?.hasSiblings && this.one(
      `SELECT 1 FROM devices WHERE owner=? AND ${needsDeviceValidation} LIMIT 1`, owner));
    // A missing row or a damaged sibling used to load all rows in their stored
    // order. Preserve any parsing error before changing the reporting device.
    if (!row || needsValidation) this.devices(owner, now, session);
    if (!row) return undefined;
    const data = pairedData(row, session);
    return { device: { ...data, id: row.id, session, receivedAt: data.receivedAt },
      hasSiblings: Boolean(row.hasSiblings), needsValidation };
  }
  // An explicit phone removal selects the SQL identity, even if a restored JSON
  // payload contains an old ID. A malformed sibling can still fail the original
  // ordered read before this command makes any changes.
  removalSession(owner, id, now, confirmation, versionedSelection) {
    const row = this.one(`SELECT (SELECT session FROM devices WHERE owner=?1 AND id=?2) AS session,
      EXISTS(SELECT 1 FROM device_removal_guards WHERE id=?2) AS guarded,
      EXISTS(SELECT 1 FROM devices WHERE owner=?1 AND ${needsDeviceValidation}) AS validate`, owner, id);
    if (row.validate) this.devices(owner, now);
    if (row.session == null) return undefined;
    if (confirmation != null) {
      if (confirmation !== removalVersion(owner, id, row.session)) throw new HTTPError(409, 'device_selection_changed');
      return row.session;
    }
    if (versionedSelection || row.guarded) throw new HTTPError(409, 'device_selection_changed');
    // A pre-upgrade phone may have selected a different row under this same ID.
    // JSON.parse resolves escaped or duplicate keys exactly as the old listing did.
    const suspects = this.sql.all(`SELECT data FROM devices WHERE owner=?1 AND id<>?2 AND
      CASE WHEN typeof(data)='text' AND json_valid(data)
        THEN json_type(data,'$.id') IS NOT NULL OR instr(data,char(92)) ELSE 1 END`, owner, id);
    if (suspects.some(sibling => JSON.parse(sibling.data)?.id === id)) throw new HTTPError(409, 'device_selection_changed');
    return row.session;
  }
  renameVersions(owner, session) {
    // Remove only the large nested snapshot. Duplicate keys, escaped top-level
    // names and unusual sequence values are still interpreted by JSON.parse.
    const rows = this.sql.all(`SELECT CASE WHEN typeof(data)='text' AND json_valid(data)
      THEN json_remove(data, '$.snapshot') ELSE data END AS metadata
      FROM devices WHERE owner=? AND session<>?`, owner, session);
    return rows.map(row => JSON.parse(row.metadata)?.seq ?? 0);
  }
  otherDeviceVersions(owner, session) {
    // Ordinary rows have a single integer sequence. For unusual or duplicate keys,
    // use JSON.parse on that row so a restored database keeps its original JS semantics.
    let rows;
    try {
      rows = this.sql.all(`SELECT (
          SELECT CASE
            WHEN count(*)=0 THEN NULL
            WHEN count(*)=1 AND type='integer' AND typeof(value)='integer' THEN CAST(value AS TEXT)
            ELSE devices.data END
          FROM json_each(devices.data) WHERE key='seq'
        ) AS version
        FROM devices WHERE owner=? AND session<>?`, owner, session);
    } catch (error) {
      // SQLite JSON also rejects some deeply nested objects that JSON.parse can read.
      if (!String(error.message).includes('malformed JSON')) throw error;
      rows = this.sql.all('SELECT data AS version FROM devices WHERE owner=? AND session<>?', owner, session);
    }
    return rows.map(row => {
      const value = row.version == null ? 0 : JSON.parse(row.version);
      return { seq: typeof value === 'number' ? value : value.seq, receivedAt: 0 };
    });
  }
  addDevice(owner, { id, session, ...data }) {
    this.run('INSERT INTO devices VALUES (?,?,?,?)', id, owner, session, JSON.stringify(data));
  }
  saveDevice(owner, device) {
    const { id, session, ...data } = device;
    this.run('INSERT INTO devices VALUES (?,?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data', id, owner, session, JSON.stringify(data));
  }
  view(session) { const row = this.one('SELECT data FROM views WHERE session=?', session); return row ? JSON.parse(row.data) : {}; }
  saveView(session, value) { this.run('INSERT OR REPLACE INTO views VALUES (?,?)', session, JSON.stringify(value)); }
  activities(owner) {
    return (owner ? this.sql.all('SELECT * FROM activities WHERE owner=?', owner) : this.sql.all('SELECT * FROM activities'))
      .map(r => ({ ...r, data: JSON.parse(r.data) }));
  }
  activity(id) {
    const row = this.one('SELECT * FROM activities WHERE id=?', id);
    return row && { ...row, data: JSON.parse(row.data) };
  }
  saveActivity(a) {
    this.run('INSERT INTO activities VALUES (?,?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data', a.id, a.owner, a.session, JSON.stringify(a.data));
  }
  deleteActivity(id) { this.run('DELETE FROM activities WHERE id=?', id); }
  starters(owner) {
    return (owner ? this.sql.all('SELECT * FROM starters WHERE owner=?', owner) : this.sql.all('SELECT * FROM starters'))
      .map(r => ({ ...r, data: JSON.parse(r.data) }));
  }
  // Read each starter and its matching login in the same SQLite statement. The
  // caller rechecks the login after writes, including effects of restored triggers.
  starterSessions(owner) {
    const query = `SELECT a.*, s.owner AS loginOwner, s.role, s.expires
      FROM starters a LEFT JOIN sessions s ON s.hash=a.session`;
    // Keep the original left-table scan order, including an owner index restored
    // with a secondary sort key. Earlier row mutations can affect later logins.
    const rows = owner ? this.sql.all(query + ' WHERE a.owner=?', owner) : this.sql.all(query);
    return rows.map(row => ({ ...row, data: JSON.parse(row.data) }));
  }
  starter(session) {
    const row = this.one('SELECT * FROM starters WHERE session=?', session);
    return row && { ...row, data: JSON.parse(row.data) };
  }
  saveStarter(s) {
    this.run('INSERT INTO starters VALUES (?,?,?) ON CONFLICT(session) DO UPDATE SET data=excluded.data', s.session, s.owner, JSON.stringify(s.data));
  }
  meta(key) { const row = this.one('SELECT value FROM meta WHERE key=?', key); return row ? JSON.parse(row.value) : undefined; }
  saveMeta(key, value) { this.run('INSERT OR REPLACE INTO meta VALUES (?,?)', key, JSON.stringify(value)); }
  /** Retire a credential and its associated state in one transaction. */
  revoke(hash, reason = EXPLICIT, { selectedOwner, login, offer } = {}) {
    this.transaction(() => {
      // The authenticated logout already has the login in this synchronous turn.
      const device = login || reason === ORPHAN
        ? this.one('SELECT id, session, owner, data FROM devices WHERE session=?', hash)
        : this.one(`SELECT d.id, d.session, d.owner, d.data, s.owner AS sessionOwner, s.role AS sessionRole
          FROM devices d LEFT JOIN sessions s ON s.hash=d.session WHERE d.session=?`, hash);
      if (selectedOwner !== undefined && device?.owner !== selectedOwner) throw new HTTPError(404, 'not_found');
      const sessionOwner = login ? login.owner : device?.sessionOwner;
      const role = login ? login.role : device?.sessionRole;
      const linked = device && sessionOwner === device.owner && role === 'desktop';
      if (reason === OFFER && (!linked || offer.owner !== device.owner
          || (offer.deviceID !== undefined && offer.deviceID !== device.id))) return;
      if (device && selectedOwner === undefined && reason !== ORPHAN && !linked) {
        // Revoking an unrelated login must not turn someone else's restored
        // computer into an ordinary orphan on the next maintenance pass.
        this.run('INSERT OR REPLACE INTO device_retention_guards VALUES (?,?)', device.id, hash);
        this.removeSessionState(hash, true);
        return;
      }
      // Keep the account's content sequence from going backwards when its newest computer goes away.
      const data = device && JSON.parse(device.data);
      const conflict = Boolean(device && reason !== EXPLICIT && conflictsWithPairing(data, device));
      const reported = reason === OFFER && Boolean(device && data.receivedAt);
      const seq = device ? data.seq ?? 0 : 0;
      const decide = this.expiryPolicy?.retire ?? retirementAction;
      const action = decide(reason, conflict, Boolean(device), reported, seq, false, 0);
      if (action === KEEP) return;
      if (action === READ_OWNER) {
        const user = this.user(device.owner);
        if (decide(reason, conflict, true, reported, seq, true, user.dataFloor ?? 0) === SAVE_FLOOR)
          this.saveUser(device.owner, { ...user, dataFloor: seq });
      }
      // A second phone may still display this row under its sibling's ID even after
      // this row is deleted. Keep that sibling protected for the rest of its lifetime.
      if (reason === EXPLICIT && typeof data?.id === 'string' && data.id !== device.id) {
        this.run(`INSERT OR IGNORE INTO device_removal_guards(id)
          SELECT id FROM devices WHERE owner=? AND id=?`, device.owner, data.id);
      }
      // A restored device's session reference can point at an unrelated login.
      // Only the displayed device belongs to this deletion in that case.
      if (selectedOwner !== undefined && !linked) {
        this.run('DELETE FROM devices WHERE id=? AND owner=?', device.id, selectedOwner);
      } else this.removeSessionState(hash, action === PRESERVE_DEVICE);
    });
  }
  removeSessionState(hash, preserveDevice = false) {
    this.run('DELETE FROM sessions WHERE hash=?', hash);
    if (!preserveDevice) this.run('DELETE FROM devices WHERE session=?', hash);
    this.run('DELETE FROM views WHERE session=?', hash);
    this.run('DELETE FROM starters WHERE session=?', hash);
  }
  prune(now) {
    // Only rows that are actually stale, so an idle maintenance pass costs no writes.
    if (this.one('SELECT 1 AS x FROM pairs WHERE expires<=? LIMIT 1', now)) {
      // A computer the iPhone added but that never used its token (it was cancelled, or never got the answer)
      // goes with its expired code, rather than staying listed until the token expires a year later.
      for (const pair of this.sql.all('SELECT owner, data FROM pairs WHERE expires<=? AND owner IS NOT NULL', now)) {
        const { session, deviceID } = JSON.parse(pair.data);
        if (session) this.revoke(session, OFFER, { offer: { owner: pair.owner, deviceID } });
      }
      this.run('DELETE FROM pairs WHERE expires<=?', now);
    }
    if (this.one('SELECT 1 AS x FROM limits WHERE until<=? LIMIT 1', now)) this.run('DELETE FROM limits WHERE until<=?', now);
    for (const { hash } of this.sql.all('SELECT hash FROM sessions WHERE expires<=?', now)) this.revoke(hash, SESSION);
    // Ordinary orphaned desktops no longer hold a usable credential.
    for (const { session } of this.sql.all(`SELECT d.session FROM devices d
        LEFT JOIN sessions s ON d.session=s.hash WHERE s.hash IS NULL AND NOT EXISTS (
          SELECT 1 FROM device_retention_guards g WHERE g.id=d.id AND g.session=d.session)`)) {
      this.revoke(session, ORPHAN);
    }
  }
  nextExpiry() {
    if (this.expiryPolicy) {
      const { pair, session } = this.one('SELECT (SELECT MIN(expires) FROM pairs) AS pair, (SELECT MIN(expires) FROM sessions) AS session');
      const deadline = this.expiryPolicy.next(pair, session);
      if (deadline !== undefined) return deadline;
    }
    // SQLite determines storage-class and collation ordering for restored TEXT or BLOB deadlines.
    return this.one('SELECT MIN(expires) AS expires FROM (SELECT expires FROM pairs UNION ALL SELECT expires FROM sessions)').expires ?? Infinity;
  }
  /** Computers that can still connect: the pairing limit counts only these. */
  hasPairingSlot(owner, now, limit, pairing = jsPairing) {
    const active = "FROM devices d JOIN sessions s ON d.session=s.hash WHERE d.owner=? AND s.owner=d.owner AND s.role='desktop' AND s.expires>?";
    let usable = this.one('SELECT COUNT(*) AS n ' + active, owner, now).n;
    const initial = pairing.slots(usable, usable, limit);
    if (initial !== INSPECT) return initial === OPEN;
    // Only a restored top-level identity can free a slot. Retain original JSON
    // for escaped keys, duplicates and mixed types so JavaScript resolves them
    // exactly as the writer does. Unreadable rows still occupy their slots.
    const rows = this.sql.all(`SELECT d.id, d.session, d.data ` + active + `
      AND CASE WHEN typeof(d.data)='text' AND json_valid(d.data) THEN
        instr(d.data, char(92)) OR json_type(d.data, '$.id') IS NOT NULL OR json_type(d.data, '$.session') IS NOT NULL
      ELSE 1 END`, owner, now);
    let possible = rows.length;
    for (const row of rows) {
      const decision = pairing.slots(usable, possible, limit);
      if (decision !== INSPECT) return decision === OPEN;
      possible--;
      try { if (conflictsWithPairing(JSON.parse(row.data), row)) usable--; }
      catch { /* An unreadable payload still occupies its slot. */ }
    }
    return pairing.slots(usable, 0, limit) === OPEN;
  }
}
