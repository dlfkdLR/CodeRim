import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fixture, host, now, origin, versions } from './fixtures.mjs';

const profiles = ['macos', 'windows'];
const native = Boolean(process.env.LEGACY_APPLE && process.env.LEGACY_WINDOWS);
const comparable = value => JSON.parse(JSON.stringify(value, (_, v) => v === null ? undefined : v));

function invoke(cmd, args, input) {
  const process = spawnSync(cmd, args, { input: JSON.stringify(input) + '\n', encoding: 'utf8', timeout: 10000 });
  assert.equal(process.status, 0, 'Client fixture process failed');
  const reply = JSON.parse(process.stdout);
  assert.equal(reply?.error, undefined);
  return reply;
}
function v1(profile, op, input, fallback = input) {
  if (!native) return fallback;
  const env = process.env;
  return profile === 'macos' ? invoke(env.LEGACY_APPLE, [op], input) : invoke('dotnet', [env.LEGACY_WINDOWS, op], input);
}
const contract = args => invoke(process.env.MOBILE_CONTRACT, [], args);

for (const profile of profiles) {
  test(profile + ' v1 desktop snapshots and Rust projection match with and without title sharing', () => {
    const source = JSON.parse(readFileSync(join(process.env.RELAY_BASELINE, profile, 'snapshot.json'), 'utf8'));
    const sessions = [{ providerID: 'codex', phase: 'working', since: now - 20, title: 'Synthetic task' }];
    for (const shareTitles of [false, true]) {
      const expected = fixture(profile, shareTitles ? 'shared' : 'snapshot');
      const body = contract({ op: 'snapshot', profile, source, now, zone: 'UTC', sessions, shareTitles });
      assert.deepEqual(comparable(body), comparable(expected));
      assert.equal(body.sessions[0].title, shareTitles ? 'Synthetic task' : '');
    }
  });
}

// Run actual Desktop::next/complete and Command::send, replacing only the
// HTTPS transport with a bounded pipe terminating at the local Fetch host.
function clients(c, profile) {
  const child = spawn(process.env.MOBILE_MATRIX, [profile], { stdio: ['pipe', 'pipe', 'pipe'] });
  const finished = once(child, 'close');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const write = obj => child.stdin.write(JSON.stringify(obj) + '\n');
  async function run(command) {
    write(command);
    for (;;) {
      const { value, done } = await lines.next();
      assert.ok(!done, 'Rust mobile contract terminated while processing ' + (command.desktop ?? command.phone.kind));
      const reply = JSON.parse(value);
      if (!reply.call) return reply.result;
      const result = await c.wire(reply.call);
      assert.equal(result.status, 200, 'Mobile request returned ' + result.status);
      write(result);
    }
  }
  async function close() {
    child.stdin.end();
    const [status] = await finished;
    assert.equal(status, 0);
  }
  return { run, close };
}

async function scenario(profile, server, desktop, phone) {
  const c = host(server, { pushConfigured: false });
  const rust = clients(c, profile);
  const command = phone => rust.run({ phone });
  const step = (desktop, titles = false) => rust.run({ desktop, titles, now: c.time() });
  let phoneToken, desktopToken, payload;
  const platform = profile === 'macos' ? 'macOS' : 'windows';
  const oldPhone = (action, value, fallback) => v1('macos', action, value, fallback);
  try {
    if (desktop === 'legacy') {
      const label = v1(profile, 'label', {}, { platform, name: 'Fixture' });
      const offer = await c.route('POST', '/v1/pairing/start', label);
      assert.equal(offer.expiresAt, now + 300);
      const expected = contract({ op: 'qr', relay: origin, id: offer.id, secret: offer.secret });
      payload = v1(profile, 'offer', offer, ['CODERIM-PAIR-1', origin, offer.id, offer.secret].join('\n'));
      assert.ok(payload === expected);
    } else {
      const offer = await step('start');
      assert.equal(offer.event, 'OfferReady');
      payload = offer.payload;
    }
    const [prefix, relay, id, secret] = payload.split('\n');
    assert.equal(prefix, 'CODERIM-PAIR-1');
    assert.equal(relay, origin);
    const pair = { id, secret };
    if (phone === 'legacy') {
      const scan = oldPhone('scan', payload, pair);
      phoneToken = oldPhone('account', await c.route('POST', '/v1/accounts', {})).token;
      const claimed = oldPhone('claimed', await c.route('POST', '/v1/pairing/claim', scan, phoneToken));
      assert.equal(claimed.platform, platform);
    } else {
      assert.equal((await command({ kind: 'create', payload })).kind, 'created');
      assert.equal((await command({ kind: 'claim', payload })).claim.platform, platform);
    }

    async function publish(titles) {
      if (desktop === 'rust') {
        assert.equal((await step('step', titles)).event, 'Published');
      } else {
        const data = fixture(profile, titles ? 'shared' : 'snapshot');
        data.generatedAt = c.time();
        const ack = await c.route('POST', '/v1/snapshot', data, desktopToken);
        assert.equal(v1(profile, 'reply', ack, ack.ok), true);
      }
    }
    if (desktop === 'legacy') {
      desktopToken = v1(profile, 'poll', await c.route('POST', '/v1/pairing/poll', pair)).token;
    } else {
      assert.equal((await step('step')).event, 'Connected');
      assert.equal((await step('step')).event, 'Renamed');
    }
    await publish(false);
    await c.route('POST', '/v1/pairing/poll', pair, null, 401);
    async function snapshot(navigation) {
      if (phone === 'rust') {
        const action = navigation ? { kind: 'navigate', navigation } : { kind: 'refresh' };
        return (await command(action)).response;
      }
      const response = navigation
        ? await c.route('POST', '/v1/view', oldPhone('navigation', navigation), phoneToken)
        : await c.route('GET', '/v1/snapshot', {}, phoneToken);
      const decoded = oldPhone('response', response);
      assert.deepEqual(comparable(decoded), comparable(contract({ op: 'response', source: response })));
      return decoded;
    }
    const first = await snapshot();
    assert.equal(first.pushConfigured, false);
    assert.equal(first.devices.length, 1);
    assert.equal(first.devices[0].platform, platform);
    assert.equal(first.state.providers[0].todayTokens, 1200);
    assert.equal(first.state.sessions[0].title, '');
    assert.equal(first.state.connection, 'connected');
    assert.equal(first.state.dataVersion, 1);
    const navigation = { axis: 'provider-picker', direction: 1, expectedRevision: first.state.viewRevision };
    if (phone === 'rust') navigation.pickerVersion = 2;
    const picked = await snapshot(navigation);
    assert.equal(picked.state.providerPicker.isOpen, true);
    if (phone === 'rust') assert.equal(picked.state.providerPicker.mode, 'quick');
    assert.equal((await snapshot(navigation)).state.viewRevision, picked.state.viewRevision);

    c.advance(15);
    await publish(true);
    assert.equal((await snapshot()).state.sessions[0].title, 'Synthetic task');
    c.advance(1);
    await publish(false);
    assert.equal((await snapshot()).state.sessions[0].title, '');
    const preferences = { providerIDs: ['claude'] };
    if (phone === 'rust') await command({ kind: 'preferences', preferences });
    else await c.route('PUT', '/v1/preferences', oldPhone('preferences', preferences), phoneToken);
    const filtered = await snapshot();
    assert.equal(filtered.state.providers[0].id, 'claude');
    assert.equal(filtered.state.sessions.length, 0);
    c.advance(661);
    assert.equal((await snapshot()).state.connection, 'offline');

    if (desktop === 'rust') assert.equal((await step('disconnect')).event, 'Disconnected');
    else await c.route('DELETE', '/v1/session', {}, desktopToken);
    assert.deepEqual((await snapshot()).devices, []);
    if (phone === 'rust') await command({ kind: 'deleteAccount' });
    else await c.route('DELETE', '/v1/account', {}, phoneToken);
    await c.relay.settle();
    for (const table of ['users', 'sessions', 'views', 'devices', 'pairs', 'activities', 'starters']) {
      assert.equal(c.sql.all('SELECT count(*) AS n FROM ' + table)[0].n, 0, table);
    }
  } finally {
    await c.close();
    await rust.close();
  }
}

for (const profile of profiles) {
  for (const server of Object.keys(versions)) {
    for (const desktop of Object.keys(versions)) {
      for (const phone of Object.keys(versions)) {
        test([profile, desktop + ' desktop', phone + ' iPhone', server + ' relay'].join(' / '),
          { timeout: 30000 }, () => scenario(profile, server, desktop, phone));
      }
    }
  }
}
