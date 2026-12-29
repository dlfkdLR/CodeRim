import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fixture, host, now, paired } from './fixtures.mjs';

function path(t) {
  const root = mkdtempSync(join(tmpdir(), 'coderim-relay-v1-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return join(root, 'synthetic.sqlite');
}
const tables = ['users', 'sessions', 'pairs', 'devices', 'views', 'starters', 'activities', 'limits', 'meta'];
function contents(c) {
  return Object.fromEntries(tables.map(t => [t, c.sql.all('SELECT * FROM ' + t + ' ORDER BY rowid')]));
}
const schema = c => c.sql.all('SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name');
const check = c => assert.equal(c.sql.all('PRAGMA integrity_check')[0].integrity_check, 'ok');

for (const [old, next] of [['legacy', 'rust'], ['rust', 'legacy']]) {
  test(old + ' → ' + next + ' → ' + old + ' preserves a retryable grant, content and the phone revision', async t => {
    const db = path(t);
    const a = host(old, {}, db);
    const { pair, desktop, phone } = await paired(a);
    await a.relay.settle();
    const shape = schema(a), original = contents(a);
    assert.equal(original.pairs.length, 1);
    const stored = JSON.stringify(original);
    for (const secret of [desktop.token, phone, pair.secret]) assert.ok(!stored.includes(secret));
    check(a);
    await a.close();

    const b = host(next, {}, db);
    assert.deepEqual(schema(b), shape);
    assert.deepEqual(contents(b), original, 'opening storage is nondestructive');
    assert.deepEqual(await b.route('POST', '/v1/pairing/poll', pair), desktop);
    await b.route('POST', '/v1/snapshot', fixture('macos'), desktop.token);
    const state = (await b.route('GET', '/v1/snapshot', {}, phone)).state;
    assert.equal(state.dataVersion, 1);
    const action = { axis: 'provider-picker', direction: 1, expectedRevision: state.viewRevision, pickerVersion: 2 };
    const picked = await b.route('POST', '/v1/view', action, phone);
    assert.equal(picked.state.providerPicker.isOpen, true);
    assert.equal(picked.state.providerPicker.mode, 'quick');
    await b.relay.settle();
    check(b);
    await b.close();

    const restored = host(old, {}, db);
    assert.deepEqual(schema(restored), shape);
    assert.deepEqual(await restored.route('GET', '/v1/snapshot', {}, phone), picked);
    assert.deepEqual(await restored.route('POST', '/v1/view', action, phone), picked);
    await restored.route('POST', '/v1/pairing/poll', pair, null, 401);
    await restored.route('DELETE', '/v1/account', {}, phone);
    await restored.relay.settle();
    check(restored);
    await restored.close();

    const after = host(next, {}, db);
    const retained = contents(after);
    for (const table of tables.slice(0, 7)) assert.equal(retained[table].length, 0, table);
    await after.route('GET', '/v1/snapshot', {}, phone, 401);
    await after.route('POST', '/v1/snapshot', fixture('macos'), desktop.token, 401);
    check(after);
    await after.close();
  });
}

test('authorized poll upgrades an older unsealed pending row, and rollback keeps the same grant', async t => {
  const db = path(t);
  const a = host('legacy', {}, db);
  const { pair, desktop } = await paired(a);
  const row = a.store.one('SELECT data FROM pairs WHERE id=?', pair.id);
  const staged = { ...JSON.parse(row.data), token: desktop.token };
  delete staged.grant;
  const before = JSON.stringify(staged);
  a.store.run('UPDATE pairs SET data=? WHERE id=?', before, pair.id);
  await a.close();
  const b = host('rust', {}, db);
  const current = () => b.store.one('SELECT data FROM pairs WHERE id=?', pair.id).data;
  assert.equal(current(), before);
  assert.deepEqual(await b.route('POST', '/v1/pairing/poll', { ...pair, secret: 'invalid' }, null, 401),
    { error: 'pairing_expired' });
  assert.equal(current(), before);
  assert.deepEqual(await b.route('POST', '/v1/pairing/poll', pair), desktop);
  const upgraded = current();
  assert.equal(JSON.parse(upgraded).grant.version, 1);
  assert.ok(!upgraded.includes(desktop.token));
  assert.ok(!upgraded.includes(pair.secret));
  check(b);
  await b.close();
  const restored = host('legacy', {}, db);
  assert.deepEqual(await restored.route('POST', '/v1/pairing/poll', pair), desktop);
  restored.advance(301);
  await restored.relay.alarm();
  assert.equal(restored.sql.all('SELECT * FROM pairs').length, 0);
  assert.equal(restored.sql.all('SELECT * FROM devices').length, 0);
  assert.equal(restored.sql.all("SELECT * FROM sessions WHERE role='desktop'").length, 0);
  await restored.close();
});

test('failed claim, first publish and account deletion roll back all partial writes', async t => {
  const db = path(t);
  const c = host('rust', {}, db);
  const phone = (await c.route('POST', '/v1/accounts', {})).token;
  const pair = await c.route('POST', '/v1/pairing/start', { name: 'Fixture' });
  async function failed(pattern, action) {
    await c.relay.settle();
    const before = contents(c);
    const run = c.sql.run;
    let hit = false;
    c.sql.run = (query, ...args) => {
      if (pattern.test(query)) { hit = true; throw Error('Synthetic storage interruption'); }
      return run(query, ...args);
    };
    try { assert.deepEqual(await action(), { error: 'internal_error' }); }
    finally { c.sql.run = run; }
    assert.ok(hit);
    const after = contents(c);
    for (const table of tables.slice(0, 7)) assert.deepEqual(after[table], before[table], table);
    check(c);
  }
  await failed(/UPDATE pairs SET owner/, () => c.route('POST', '/v1/pairing/claim', pair, phone, 500));
  await c.route('POST', '/v1/pairing/claim', pair, phone);
  const desktop = await c.route('POST', '/v1/pairing/poll', pair);
  await failed(/INSERT INTO devices/, () => c.route('POST', '/v1/snapshot', fixture('macos'), desktop.token, 500));
  assert.deepEqual(await c.route('POST', '/v1/pairing/poll', pair), desktop);
  await c.route('POST', '/v1/snapshot', fixture('macos'), desktop.token);
  await failed(/DELETE FROM users/, () => c.route('DELETE', '/v1/account', {}, phone, 500));
  await c.close();

  const restored = host('legacy', {}, db);
  assert.equal((await restored.route('GET', '/v1/snapshot', {}, phone)).state.dataVersion, 1);
  await restored.close();
});

test('manual Stop survives both migration and rollback, pending end retries without restoring titles', async t => {
  const db = path(t);
  const previous = host('legacy', { push: async () => ({ status: 503 }) }, db);
  const { desktop, phone } = await paired(previous);
  await previous.route('POST', '/v1/snapshot', fixture('macos', 'shared'), desktop.token);
  await previous.route('POST', '/v1/activities', { activityID: 'fixture', pushToken: 'a'.repeat(64) }, phone);
  await previous.route('POST', '/v1/push-to-start', { pushToken: 'b'.repeat(64) }, phone);
  await previous.relay.settle();
  await previous.route('DELETE', '/v1/activities', {}, phone);
  await previous.close();

  const current = host('rust', {}, db);
  current.set(now + 61);
  await current.relay.alarm();
  assert.deepEqual(current.sent.map(s => s.payload.aps.event), ['end']);
  assert.equal(current.store.activities().length, 0);
  assert.equal(current.store.starters()[0].data.suppressed, true);
  const body = fixture('macos');
  body.generatedAt = current.time();
  for (let i = 0; i < 3; i++) await current.route('POST', '/v1/snapshot', body, desktop.token);
  await current.relay.settle();
  assert.equal(current.sent.length, 1);
  assert.ok(!JSON.stringify(contents(current)).includes('Synthetic task'));
  assert.equal((await current.route('GET', '/v1/snapshot', {}, phone)).state.dataVersion, 2);
  await current.close();

  const restored = host('legacy', {}, db);
  restored.set(now + 62);
  await restored.relay.alarm();
  assert.equal(restored.sent.length, 0);
  await restored.route('POST', '/v1/snapshot', { ...body, sessions: [] }, desktop.token);
  await restored.relay.settle();
  await restored.route('POST', '/v1/snapshot', body, desktop.token);
  await restored.relay.settle();
  assert.deepEqual(restored.sent.map(s => s.payload.aps.event), ['start']);
  await restored.close();
});

for (const action of ['redact', 'partial', 'disconnect', 'remove']) {
  test(action + ' erases a live cached title before network completion and rejects a late receipt', async () => {
    let confirm, begin;
    const held = new Promise(resolve => { confirm = resolve; });
    const began = new Promise(resolve => { begin = resolve; });
    let delay = false;
    const c = host('rust', { push: async () => {
      if (delay) { begin(); await held; }
      return { status: 200 };
    } });
    try {
      const { phone, desktop } = await paired(c);
      const titled = fixture('macos', 'shared');
      if (action === 'partial') titled.sessions.push({...titled.sessions[0], title: 'Kept session'});
      await c.route('POST', '/v1/snapshot', titled, desktop.token);
      await c.route('POST', '/v1/activities', { activityID: 'fixture', pushToken: 'a'.repeat(64) }, phone);
      await c.relay.settle();
      assert.ok(c.store.activities()[0].data.sentKey.includes('Synthetic task'));
      c.advance(16);
      delay = true;
      titled.providers[0].todayTokens++;
      titled.generatedAt = c.time();
      await c.route('POST', '/v1/snapshot', titled, desktop.token);
      await began;
      if (action === 'redact') {
        await c.route('POST', '/v1/snapshot', { ...fixture('macos'), generatedAt: c.time() }, desktop.token);
      } else if (action === 'partial') {
        titled.sessions[0].title = '';
        await c.route('POST', '/v1/snapshot', titled, desktop.token);
        assert.ok(JSON.stringify(contents(c)).includes('Kept session'));
      } else if (action === 'disconnect') {
        await c.route('DELETE', '/v1/session', {}, desktop.token);
      } else {
        await c.route('DELETE', '/v1/devices/' + desktop.deviceID, {}, phone);
      }
      assert.ok(!JSON.stringify(contents(c)).includes('Synthetic task'));
      confirm();
      await c.relay.settle();
      assert.ok(!JSON.stringify(contents(c)).includes('Synthetic task'));
      c.advance(1);
      await c.relay.alarm();
      assert.ok(!JSON.stringify(contents(c)).includes('Synthetic task'));
    } finally {
      confirm();
      await c.close();
    }
  });
}

test('a delayed publication cannot restore a title, a removed service or older totals after a restart', async t => {
  const db = path(t);
  const c = host('rust', {}, db);
  const { phone, desktop } = await paired(c);
  const first = fixture('macos');
  first.sessions[0].title = 'Only in old activity';
  await c.route('POST', '/v1/snapshot', first, desktop.token);
  c.advance(5);
  const current = fixture('macos');
  current.providers.pop();
  current.providers[0].todayTokens = 0;
  current.generatedAt = c.time();
  await c.route('POST', '/v1/snapshot', current, desktop.token);
  const state = await c.route('GET', '/v1/snapshot', {}, phone);
  await c.close();

  const restarted = host('rust', {}, db);
  restarted.set(now + 15);
  const before = contents(restarted).devices;
  const ack = await restarted.route('POST', '/v1/snapshot', first, desktop.token);
  assert.equal(ack.superseded, true);
  const after = await restarted.route('GET', '/v1/snapshot', {}, phone);
  assert.equal(after.state.dataVersion, state.state.dataVersion);
  assert.equal(after.devices[0].lastSeen, state.devices[0].lastSeen);
  assert.deepEqual(contents(restarted).devices, before);
  assert.equal(JSON.stringify(contents(restarted)).includes('Only in old activity'), false);
  await restarted.close();
});

test('the new heartbeat checkpoints once per interval without changing the displayed version', async t => {
  const db = path(t);
  const c = host('rust', {}, db);
  const { phone, desktop } = await paired(c);
  const body = { ...fixture('macos'), durablePresence: true };
  const { interval } = await c.route('POST', '/v1/snapshot', body, desktop.token);
  const version = (await c.route('GET', '/v1/snapshot', {}, phone)).state.dataVersion;
  await c.relay.settle();
  c.advance(interval);
  const count = c.store.writes;
  body.generatedAt = c.time();
  await c.route('POST', '/v1/snapshot', body, desktop.token);
  assert.equal(c.store.writes, count + 1);
  c.advance(1);
  await c.route('POST', '/v1/snapshot', { ...body, generatedAt: c.time() }, desktop.token);
  assert.equal(c.store.writes, count + 1, 'duplicates do not add writes');
  await c.close();

  const restarted = host('rust', {}, db);
  restarted.set(now + 661);
  const after = await restarted.route('GET', '/v1/snapshot', {}, phone);
  assert.equal(after.devices[0].online, true);
  assert.equal(after.devices[0].lastSeen, now + interval);
  assert.equal(after.state.dataVersion, version);
  restarted.set(now + interval + 660);
  assert.equal((await restarted.route('GET', '/v1/snapshot', {}, phone)).devices[0].online, false);
  await restarted.close();
});

for (const scope of ['device','session','account']) {
  test('removing a renamed device before the first publication also clears its pending row · ' + scope, async () => {
    const c = host('rust');
    try {
      const { phone, desktop } = await paired(c);
      await c.route('PUT', '/v1/device', { name: 'Changed fixture' }, desktop.token);
      assert.equal(contents(c).pairs.length, 1);
      const path = scope === 'device' ? '/v1/devices/' + desktop.deviceID : '/v1/' + scope;
      await c.route('DELETE', path, {}, scope === 'session' ? desktop.token : phone);
      assert.equal(contents(c).pairs.length, 0);
      assert.equal(contents(c).devices.length, 0);
    } finally { await c.close(); }
  });
}
