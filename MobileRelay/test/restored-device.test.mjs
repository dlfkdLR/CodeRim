import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { Store } from '../src/store.mjs';
import { Relay } from '../src/relay.mjs';
import { nodeSQL } from '../src/node-sql.mjs';
import { digest as hash } from '../src/crypto.mjs';

const epoch = 1790000000;
const snapshot = () => ({ schemaVersion: 1, generatedAt: epoch,
  providers: [{ id: 'qa', name: 'QA', state: 'ready', windows: [] }],
  sessions: [{ providerID: 'qa', phase: 'working', title: '', since: epoch - 20 }] });

function setup(t, options) {
  const sql = nodeSQL();
  t.after(() => sql.close());
  const store = new Store(sql);
  const relay = new Relay({ store, now: () => epoch, pollWait: 0, ...options });
  const mac = store.issue('alice', 'desktop', epoch).token;
  const mobile = store.issue('alice', 'mobile', epoch).token;
  store.saveDevice('alice', { id: 'fixture-mac', session: hash(mac), platform: 'macOS',
    name: 'Mac', receivedAt: 0, snapshot: null });
  return { relay, store, mac, mobile, route: (method, path, body, token = mobile) =>
    relay.route(method, path, body, token, 'restore-fixture') };
}

async function pairDevice(c, platform, name) {
  const offer = await c.route('POST', '/v1/pairing/start', { platform, name }, null);
  const proof = { id: offer.id, secret: offer.secret };
  await c.route('POST', '/v1/pairing/claim', proof);
  return c.route('POST', '/v1/pairing/poll', proof, null);
}

test('restored invalid device JSON fails the report before any device is updated', async t => {
  const c = setup(t, { pushConfigured: false });
  const sample = snapshot();
  await c.route('POST', '/v1/snapshot', sample, c.mac);
  await c.relay.settle();
  const sibling = c.store.issue('alice', 'desktop', epoch);
  c.store.saveDevice('alice', { id: 'restored', session: hash(sibling.token), receivedAt: epoch });
  const saved = c.store.one("SELECT data FROM devices WHERE id='restored'").data;
  const own = () => c.store.one("SELECT data FROM devices WHERE id='fixture-mac'").data;
  const before = own();
  for (const [value, type] of [['{', SyntaxError], ['null', TypeError]]) {
    c.store.run("UPDATE devices SET data=? WHERE id='restored'", value);
    for (const next of [sample, { ...sample, sessions: [] }]) {
      await assert.rejects(c.route('POST', '/v1/snapshot', next, c.mac), type);
      assert.equal(own(), before);
    }
  }
  c.store.run("UPDATE devices SET data=? WHERE id='restored'", saved);
  assert.equal((await c.route('POST', '/v1/snapshot', sample, c.mac)).ok, true);
});

test('a restored pairing conflict requires a new pairing and preserves both device rows', async t => {
  const c = setup(t, { pushConfigured: false });
  const original = snapshot();
  await c.route('POST', '/v1/snapshot', original, c.mac);
  await c.relay.settle();
  const read = id => c.store.one('SELECT data FROM devices WHERE id=?', id).data;
  const old = JSON.parse(read('fixture-mac'));
  const other = c.store.issue('alice', 'desktop', epoch);
  c.store.saveDevice('alice', { id: 'sibling', session: hash(other.token), receivedAt: epoch, snapshot: original });
  const otherBytes = read('sibling');
  for (const override of [{ id: 'sibling' }, { session: hash(other.token) }]) {
    const restored = JSON.stringify({ ...old, ...override });
    c.store.run("UPDATE devices SET data=? WHERE id='fixture-mac'", restored);
    c.store.run('UPDATE sessions SET expires=? WHERE hash=?', epoch + 120, hash(c.mac));
    for (const [method, path, body] of [
      ['POST', '/v1/snapshot', original], ['PUT', '/v1/device', { name: 'New name' }], ['DELETE', '/v1/session', {}],
    ]) {
      await assert.rejects(c.route(method, path, body, c.mac), { status: 401, message: 'pairing_required' });
      assert.equal(read('fixture-mac'), restored);
      assert.equal(read('sibling'), otherBytes);
      assert.equal(c.store.one('SELECT expires FROM sessions WHERE hash=?', hash(c.mac)).expires, epoch + 120);
    }
  }
  // At capacity the unusable old row must leave a slot for the replacement.
  for (let i = 0; i < 14; i++) {
    const token = c.store.issue('alice', 'desktop', epoch).token;
    c.store.saveDevice('alice', { id: 'healthy-' + i, session: hash(token), receivedAt: epoch, snapshot: null });
  }
  const beforePair = read('fixture-mac');
  const issued = await pairDevice(c, 'macOS', 'Paired again');
  assert.equal((await c.route('POST', '/v1/snapshot', original, issued.token)).ok, true);
  assert.equal(read('fixture-mac'), beforePair);
  assert.equal(read('sibling'), otherBytes);
  await assert.rejects(pairDevice(c, 'macOS', 'At capacity'), { status: 400, message: 'device_limit' });
});

test('restored BLOBs and expired null siblings retain their release errors and write order', async t => {
  const { instance } = await WebAssembly.instantiate(await readFile(new URL('../migration/quick_picker.wasm', import.meta.url)));
  const { wasmSnapshotRead } = await import('../migration/snapshot-read.mjs');
  const c = setup(t, { pushConfigured: false, snapshotRead: wasmSnapshotRead(() => instance.exports) });
  c.relay.deviceReport = instance.exports.device_report;
  const initial = snapshot();
  await c.route('POST', '/v1/snapshot', initial, c.mac);
  await c.relay.settle();
  const own = () => c.store.one("SELECT data FROM devices WHERE id='fixture-mac'").data;
  const before = own();
  const other = c.store.issue('alice', 'desktop', epoch);
  c.store.saveDevice('alice', { id: 'restored', session: hash(other.token), receivedAt: epoch });
  c.store.run("UPDATE devices SET data=CAST(data AS BLOB) WHERE id='restored'");
  for (const next of [initial, { ...initial, sessions: [] }]) {
    await assert.rejects(c.route('POST', '/v1/snapshot', next, c.mac), SyntaxError);
    assert.equal(own(), before);
  }
  c.store.run("UPDATE devices SET data='null' WHERE id='restored'");
  c.store.run('UPDATE sessions SET expires=? WHERE hash=?', epoch - 1, hash(other.token));
  assert.equal((await c.route('POST', '/v1/snapshot', initial, c.mac)).ok, true);
  await assert.rejects(c.route('POST', '/v1/snapshot', { ...initial, sessions: [] }, c.mac), TypeError);
  assert.equal(own(), before);
});

test('a rename advances past the last restored sequence and leaves sibling usage bytes intact', async t => {
  const c = setup(t, { pushConfigured: false });
  const sibling = c.store.issue('alice', 'desktop', epoch);
  const payload = String.raw`{"seq":9,"snapshot":{"seq":99},"s\u0065q":42.5,"name":"old"}`;
  c.store.run('INSERT INTO devices VALUES(?,?,?,?)', 'sibling', 'alice', hash(sibling.token), payload);
  const { instance } = await WebAssembly.instantiate(await readFile(new URL('../migration/quick_picker.wasm', import.meta.url)));
  const api = instance.exports;
  let calls = 0;
  c.relay.renameRevision = (floor, own, siblings) => {
    assert.deepEqual(siblings, [42.5]);
    new Float64Array(api.memory.buffer, api.device_revision_buffer(), 32).set(siblings);
    calls++;
    return api.device_rename_revision(floor, own, siblings.length);
  };
  await c.route('PUT', '/v1/device', { name: 'Second name' }, c.mac);
  await c.relay.settle();
  const data = id => c.store.one('SELECT data FROM devices WHERE id=?', id).data;
  assert.equal(JSON.parse(data('fixture-mac')).seq, 43.5);
  assert.equal(data('sibling'), payload);
  await c.route('PUT', '/v1/device', { name: 'Second name' }, c.mac);
  assert.equal(calls, 1);
});

test('an unreadable restored sibling fails phone removal before the requested row is deleted', async t => {
  const c = setup(t, { pushConfigured: false });
  const sibling = c.store.issue('alice', 'desktop', epoch);
  c.store.run('INSERT INTO devices VALUES(?,?,?,?)', 'sibling', 'alice', hash(sibling.token), '{');
  const rows = () => c.store.sql.all('SELECT * FROM devices ORDER BY rowid');
  const before = rows();
  for (const id of ['fixture-mac', 'missing']) {
    await assert.rejects(c.route('DELETE', '/v1/devices/' + id, {}), SyntaxError);
    assert.deepEqual(rows(), before);
    assert.ok(c.store.one('SELECT hash FROM sessions WHERE hash=?', hash(c.mac)));
  }
});

for (const removeFirst of ['fixture-mac', 'pc']) {
  test('a fresh phone selection removes only ' + removeFirst + ' when restored IDs overlap', async t => {
    const c = setup(t, { pushConfigured: false });
    const pc = c.store.issue('alice', 'desktop', epoch);
    c.store.saveDevice('alice', { id: 'pc', session: hash(pc.token), name: 'Work PC',
      platform: 'windows', receivedAt: epoch, snapshot: snapshot() });
    const payload = String.raw`{"id":"old","\u0069d":"pc","name":"Mac","platform":"macOS","receivedAt":0}`;
    c.store.run("UPDATE devices SET data=? WHERE id='fixture-mac'", payload);
    const rows = () => c.store.sql.all('SELECT * FROM devices ORDER BY id');
    const list = async () => (await c.relay.route('GET', '/v1/snapshot', {}, c.mobile, 'restore-fixture', true)).devices;
    const remove = (id, body = {}) => c.route('DELETE', '/v1/devices/' + id, body);
    const before = rows();
    const [mac, windows] = await list();
    assert.equal(mac.id, 'fixture-mac');
    assert.equal(typeof mac.removalVersion, 'string');
    assert.notEqual(mac.removalVersion, windows.removalVersion);
    assert.equal(windows.id, 'pc');
    assert.equal(typeof windows.removalVersion, 'string');
    for (const body of [{}, { removalVersion: 'stale' }]) {
      await assert.rejects(remove('pc', body), { status: 409, message: 'device_selection_changed' });
      assert.deepEqual(rows(), before);
    }
    await assert.rejects(remove('fixture-mac', { removalVersion: windows.removalVersion }), { status: 409 });
    const body = { removalVersion: (removeFirst === 'pc' ? windows : mac).removalVersion };
    assert.equal((await remove(removeFirst, body)).ok, true);
    assert.deepEqual(rows(), before.filter(row => row.id !== removeFirst));
    await assert.rejects(remove(removeFirst, body), { status: 404 });
    const [remaining] = await list();
    if (remaining.id === 'pc') {
      // Another phone may still have the former Mac selected under this ID.
      await assert.rejects(remove('pc'), { status: 409 });
      assert.equal(remaining.removalVersion, windows.removalVersion);
      assert.equal((await remove('pc', { removalVersion: remaining.removalVersion })).ok, true);
    } else {
      assert.equal((await remove(remaining.id)).ok, true);
    }
    assert.deepEqual(c.store.sql.all('SELECT id FROM device_removal_guards'), []);
    assert.deepEqual(rows(), []);
  });
}

test('a restored JSON session cannot redirect a confirmed disconnect to another listed computer', async t => {
  const c = setup(t, { pushConfigured: false });
  const peer = hash(c.store.issue('alice', 'desktop', epoch).token);
  c.store.saveDevice('alice', { id: 'pc', session: peer, name: 'Work PC',
    platform: 'windows', seq: 42, receivedAt: epoch, snapshot: snapshot() });
  const list = async () => (await c.relay.route('GET', '/v1/snapshot', {}, c.mobile, 'fixture', true)).devices;
  const original = await list();
  const [mac, pc] = original;
  const labels = devices => devices.map(({ id, name, platform }) => [id, name, platform]);
  const expected = [['fixture-mac', 'Mac', 'macOS'], ['pc', 'Work PC', 'windows']];
  assert.deepEqual(labels(original), expected);
  for (const device of [mac, pc]) {
    assert.equal(typeof device.removalVersion, 'string');
    assert.ok(device.removalVersion.length > 0);
  }
  assert.notEqual(mac.removalVersion, pc.removalVersion);
  // Both labels and IDs still look right when the restored payload names the other login.
  const restored = { session: peer, name: 'Mac', platform: 'macOS', seq: 91, receivedAt: epoch, snapshot: snapshot() };
  c.store.run('UPDATE devices SET data=? WHERE id=?', JSON.stringify(restored), mac.id);
  const rows = () => c.store.sql.all('SELECT * FROM devices ORDER BY id');
  const login = session => c.store.one('SELECT * FROM sessions WHERE hash=?', session);
  const own = hash(c.mac);
  const before = rows(), ownLogin = login(own), peerLogin = login(peer);
  assert.deepEqual(before.map(row => [row.id, row.session]), [[mac.id, own], [pc.id, peer]]);
  assert.equal(ownLogin.role, 'desktop');
  assert.equal(peerLogin.role, 'desktop');
  const refreshed = await list();
  assert.deepEqual(labels(refreshed), expected);
  const [selected, other] = refreshed;
  assert.equal(selected.removalVersion, mac.removalVersion);
  assert.equal(other.removalVersion, pc.removalVersion);
  const remove = removalVersion => c.route('POST', '/v1/device-removals', { deviceID: selected.id, removalVersion });
  await assert.rejects(remove(other.removalVersion), { status: 409 });
  assert.deepEqual(rows(), before);
  assert.deepEqual(login(own), ownLogin);
  assert.deepEqual(login(peer), peerLogin);
  assert.equal((await remove(selected.removalVersion)).ok, true);
  await c.relay.settle();
  assert.deepEqual(rows(), before.filter(row => row.id === pc.id));
  assert.deepEqual(login(peer), peerLogin);
  assert.equal(login(own), undefined);
  assert.equal(c.store.user('alice').dataFloor, 91);
});

test('a versioned phone reselects when the pairing changes while a confirmation is open', async t => {
  const c = setup(t);
  const capability = (method, path, body) => c.relay.route(method, path, body, c.mobile, 'fixture', true);
  const list = async () => (await capability('GET', '/v1/snapshot', {})).devices;
  const [original] = await list();
  const [legacy] = (await c.route('GET', '/v1/snapshot')).devices;
  assert.equal(legacy.removalVersion, undefined);
  const replacement = c.store.issue('alice', 'desktop', epoch);
  c.store.run('UPDATE devices SET session=? WHERE id=?', hash(replacement.token), original.id);
  const remove = body => capability('DELETE', '/v1/devices/' + original.id, body);
  for (const body of [{}, { removalVersion: original.removalVersion }]) {
    await assert.rejects(remove(body), { status: 409 });
    assert.ok(c.store.one('SELECT id FROM devices WHERE id=?', original.id));
  }
  const [current] = await list();
  assert.notEqual(current.removalVersion, original.removalVersion);
  assert.equal((await remove({ removalVersion: current.removalVersion })).ok, true);
  assert.ok(c.store.one('SELECT hash FROM sessions WHERE hash=?', hash(c.mac)));
});

for (const [owner, role] of [['bob', 'desktop'], ['alice', 'mobile'], ['bob', 'mobile']]) {
  test('disconnecting a restored row preserves the referenced ' + owner + ' ' + role + ' login', async t => {
    const c = setup(t);
    const foreign = c.store.issue(owner, role, epoch);
    const target = hash(foreign.token);
    c.store.run("UPDATE devices SET session=? WHERE id='fixture-mac'", target);
    c.store.saveView(target, { revision: 22, preferredDevice: 'retained' });
    const row = () => c.store.one('SELECT * FROM sessions WHERE hash=?', target);
    const before = row();
    const [device] = (await c.relay.route('GET', '/v1/snapshot', {}, c.mobile, 'fixture', true)).devices;
    await c.relay.route('DELETE', '/v1/devices/' + device.id, { removalVersion: device.removalVersion },
      c.mobile, 'fixture', true);
    assert.deepEqual(row(), before);
    const expected = { revision: 22, preferredDevice: 'retained' };
    // A mobile view owned by this account receives the normal picker-close update.
    if (owner === 'alice' && role === 'mobile') Object.assign(expected, { revision: 23, pickerOpen: false });
    assert.deepEqual(c.store.view(target), expected);
    assert.equal(c.store.one('SELECT id FROM devices WHERE id=?', device.id), undefined);
  });
}

test('the confirmed command is owner-scoped and consumes only the selected pairing', async t => {
  const c = setup(t);
  const peer = c.store.issue('alice', 'desktop', epoch);
  c.store.saveDevice('alice', { id: 'another', session: hash(peer.token), name: 'PC', receivedAt: epoch, snapshot: snapshot() });
  const [mac, pc] = (await c.relay.route('GET', '/v1/snapshot', {}, c.mobile, 'fixture', true)).devices;
  const command = (body, token = c.mobile) => c.route('POST', '/v1/device-removals', body, token);
  const before = c.store.one('SELECT data FROM devices WHERE id=?', pc.id);
  const selected = { deviceID: mac.id, removalVersion: mac.removalVersion };
  await assert.rejects(command({}), { status: 400 });
  await assert.rejects(command({ deviceID: mac.id }), { status: 409 });
  await assert.rejects(command({ ...selected, deviceID: pc.id }), { status: 409 });
  await assert.rejects(command(selected, c.mac), { status: 403 });
  await assert.rejects(command(selected, c.store.issue('bob', 'mobile', epoch).token), { status: 404 });
  assert.ok(c.store.one('SELECT id FROM devices WHERE id=?', mac.id));
  assert.equal((await command(selected)).ok, true);
  assert.deepEqual(c.store.one('SELECT data FROM devices WHERE id=?', pc.id), before);
  await assert.rejects(command(selected), { status: 404 });
});

for (const [owner, role] of [['bob', 'desktop'], ['alice', 'mobile'], ['bob', 'mobile']]) {
  for (const action of ['logout', 'expiry']) {
    test(`${action} keeps a restored computer linked to the wrong ${owner} ${role} across cleanup`, async t => {
      const c = setup(t, { pushConfigured: false });
      const login = c.store.issue(owner, role, epoch);
      const target = hash(login.token);
      c.store.run("UPDATE devices SET session=?,data=? WHERE id='fixture-mac'", target,
        JSON.stringify({ seq: 98, receivedAt: epoch, snapshot: snapshot() }));
      const row = () => c.store.one("SELECT * FROM devices WHERE id='fixture-mac'");
      const before = row();
      if (action === 'logout') {
        await c.route('DELETE', '/v1/session', {}, login.token);
        await c.relay.settle();
      } else {
        c.store.run('UPDATE sessions SET expires=? WHERE hash=?', epoch, target);
        c.store.prune(epoch);
      }
      assert.equal(c.store.one('SELECT hash FROM sessions WHERE hash=?', target), undefined);
      assert.deepEqual(row(), before);
      const reopened = new Store(c.store.sql);
      reopened.prune(epoch + 1);
      assert.deepEqual(row(), before);
      assert.equal(reopened.user('alice').dataFloor, undefined);
      await c.route('DELETE', '/v1/devices/fixture-mac', {});
      assert.equal(row(), undefined);
      assert.equal(reopened.user('alice').dataFloor, 98);
      assert.deepEqual(reopened.sql.all('SELECT * FROM device_retention_guards'), []);
    });
  }
}

test('account removal follows the computer owner in both directions after a restore', async t => {
  const c = setup(t);
  const foreign = c.store.issue('bob', 'desktop', epoch);
  const target = hash(foreign.token);
  c.store.run("UPDATE devices SET session=? WHERE id='fixture-mac'", target);
  c.store.saveDevice('bob', { id: 'sibling', session: hash(c.mac), seq: 123, receivedAt: epoch, snapshot: snapshot() });
  const rows = () => c.store.sql.all("SELECT * FROM devices WHERE owner='bob'");
  const before = rows();
  const login = () => c.store.one('SELECT * FROM sessions WHERE hash=?', target);
  const kept = login();
  await c.route('DELETE', '/v1/account', {});
  await c.relay.settle();
  new Store(c.store.sql).prune(epoch);
  assert.deepEqual(rows(), before);
  assert.deepEqual(login(), kept);
  assert.equal(c.store.user('bob').dataFloor, undefined);
  for (const table of ['devices', 'sessions'])
    assert.equal(c.store.one(`SELECT 1 FROM ${table} WHERE owner='alice'`), undefined);
});

test('a damaged phone picker rolls back the entire confirmed removal', async t => {
  const c = setup(t);
  const [device] = (await c.relay.route('GET', '/v1/snapshot', {}, c.mobile, 'fixture', true)).devices;
  c.store.saveView(hash(c.mobile), { revision: 31, pickerOpen: true });
  const other = hash(c.store.issue('alice', 'mobile', epoch).token);
  c.store.run('INSERT INTO views VALUES (?,?)', other, '{');
  const state = () => ['devices', 'sessions', 'views', 'users'].map(table => c.store.sql.all('SELECT * FROM ' + table));
  const before = state();
  const remove = () => c.route('POST', '/v1/device-removals',
    { deviceID: device.id, removalVersion: device.removalVersion });
  await assert.rejects(remove(), SyntaxError);
  assert.deepEqual(state(), before);
  c.store.saveView(other, { revision: 21 });
  assert.equal((await remove()).ok, true);
  assert.equal(c.store.view(hash(c.mobile)).revision, 32);
  assert.equal(c.store.view(other).revision, 22);
});

test('a restored pairing label cannot replace an existing computer or select its session', async t => {
  const c = setup(t);
  const offer = await c.route('POST', '/v1/pairing/start', { name: 'Mac' }, null);
  const proof = { id: offer.id, secret: offer.secret };
  const state = () => ['devices', 'sessions'].map(table => c.store.sql.all('SELECT * FROM ' + table));
  const before = state();
  for (const field of [{ id: 'fixture-mac' }, { session: hash(c.mac) }]) {
    c.store.run('UPDATE pairs SET data=? WHERE id=?', JSON.stringify({ label: { name: 'Mac', ...field } }), offer.id);
    await assert.rejects(c.route('POST', '/v1/pairing/claim', proof), { status: 401, message: 'pairing_expired' });
    assert.deepEqual(state(), before);
    assert.equal(c.store.one('SELECT owner FROM pairs WHERE id=?', offer.id).owner, null);
  }
});

test('unused offers retire only the computer they were issued for', t => {
  const c = setup(t);
  const session = hash(c.mac);
  for (const [owner, deviceID] of [['bob', 'fixture-mac'], ['alice', 'different']]) {
    c.store.run('INSERT INTO pairs VALUES (?,?,?,?,?)', 'offer', 'unused', owner, JSON.stringify({ session, deviceID }), epoch);
    c.store.prune(epoch);
    assert.ok(c.store.one('SELECT 1 FROM devices WHERE session=?', session));
    assert.ok(c.store.one('SELECT 1 FROM sessions WHERE hash=?', session));
    assert.equal(c.store.one('SELECT 1 FROM pairs'), undefined);
  }
});

test('claim preserves the exact name already normalized at pairing start', async t => {
  const c = setup(t);
  const expected = 'a'.repeat(23) + ' ';
  const offer = await c.route('POST', '/v1/pairing/start', { name: expected + 'X', platform: 'windows' }, null);
  const claimed = await c.route('POST', '/v1/pairing/claim', { id: offer.id, secret: offer.secret });
  assert.equal(claimed.name, expected);
  const stored = c.store.one('SELECT data FROM devices WHERE id=?', claimed.deviceID);
  assert.equal(JSON.parse(stored.data).name, expected);
});

for (const action of ['first snapshot', 'changed snapshot', 'rename']) {
  test(`a corrupt phone view rolls back a ${action} until the view is repaired`, async t => {
    const c = setup(t, { pushConfigured: false });
    const first = action === 'first snapshot';
    const { deviceID, token } = first ? await pairDevice(c, 'macOS', 'New Mac')
      : { deviceID: 'fixture-mac', token: c.mac };
    const original = snapshot();
    original.providers[0].todayTokens = 40213;
    if (!first) await c.route('POST', '/v1/snapshot', original, token);
    await c.relay.settle();

    const other = hash(c.store.issue('alice', 'mobile', epoch).token);
    c.store.saveView(hash(c.mobile), { deviceID, providerID: 'qa', revision: 31, pickerOpen: true });
    c.store.run('INSERT INTO views VALUES (?,?)', other, '{');
    const rows = () => ['devices', 'views'].map(table =>
      hash(JSON.stringify(c.store.sql.all('SELECT * FROM ' + table + ' ORDER BY rowid'))));
    const pairs = () => c.store.one('SELECT COUNT(*) AS count FROM pairs').count;
    const before = rows();
    assert.equal(pairs(), first ? 1 : 0);
    const next = snapshot();
    next.providers[0].todayTokens = 91111;
    const relay = new Relay({ store: c.store, now: () => epoch + 1, pushConfigured: false });
    const submit = () => action === 'rename'
      ? relay.route('PUT', '/v1/device', { name: 'Updated' }, token, 'restore-fixture')
      : relay.route('POST', '/v1/snapshot', next, token, 'restore-fixture');
    await assert.rejects(submit(), SyntaxError);
    // The computer proved it has the token. A failed write must not reopen QR delivery.
    assert.equal(pairs(), 0);
    assert.deepEqual(rows(), before);
    assert.equal(relay.seen.has(deviceID), false);

    c.store.saveView(other, {});
    assert.equal((await submit()).ok, true);
    await relay.settle();
    const saved = JSON.parse(c.store.one('SELECT data FROM devices WHERE id=?', deviceID).data);
    if (action === 'rename') assert.equal(saved.name, 'Updated');
    else assert.equal(relay.seen.get(deviceID), epoch + 1);
    assert.equal(saved.snapshot.providers[0].todayTokens, action === 'rename' ? 40213 : 91111);
    assert.equal(pairs(), 0);
    assert.equal(c.store.view(hash(c.mobile)).revision, 32);
    assert.equal(c.store.view(hash(c.mobile)).pickerOpen, false);
  });
}
