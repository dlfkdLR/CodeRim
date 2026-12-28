import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import { DatabaseSync } from 'node:sqlite';
import { generateKeyPairSync } from 'node:crypto';
import { createAPNs } from '../src/apns.mjs';
import { fixture, now, origin } from './fixtures.mjs';

// Node supplies just the two host-only imports. The Worker entry point,
// Durable Object adapter and packaged Wasm stay byte-identical.
const stub = 'export class DurableObject { constructor(ctx,env) { this.ctx=ctx; this.env=env; } }';
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier === 'cloudflare:workers') {
      return { url: 'data:text/javascript,' + encodeURIComponent(stub), shortCircuit: true };
    }
    return next(specifier, context);
  },
});
const { default: worker, RelayObject } = await import('../candidate/worker.mjs');
hooks.deregister();

function storage(db) {
  return {
    alarm: null,
    async getAlarm() { return this.alarm; },
    async setAlarm(when) { this.alarm = when; },
    transactionSync(action) {
      db.exec('BEGIN IMMEDIATE');
      try {
        const result = action();
        assert.equal(typeof result?.then, 'undefined');
        db.exec('COMMIT');
        return result;
      } catch (err) { db.exec('ROLLBACK'); throw err; }
    },
    sql: {
      exec(query, ...params) {
        if (query.includes('CREATE TABLE')) {
          db.exec(query);
          return { toArray: () => [], rowsRead: 0, rowsWritten: 0 };
        }
        const statement = db.prepare(query);
        if (statement.columns().length) {
          const rows = statement.all(...params);
          return { toArray: () => rows, rowsRead: rows.length, rowsWritten: 0 };
        }
        const result = statement.run(...params);
        return { toArray: () => [], rowsRead: 0, rowsWritten: result.changes };
      },
    },
  };
}

test('Worker HTTPS entry, SQLite cursor, waitUntil, alarms and a cold restart on the stored schema', async t => {
  t.mock.method(Date, 'now', () => now * 1000);
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  const work = [];
  const ctx = { storage: storage(db), waitUntil: action => work.push(action) };
  let instance = new RelayObject(ctx, {});
  const env = { RELAY: { idFromName: name => name, get(id) { assert.equal(id, 'relay'); return instance; } } };
  const plain = await worker.fetch(new Request('http://relay.test/health'), env);
  assert.equal(plain.status, 400);
  async function call(path, input, token, method = 'POST') {
    const headers = { 'content-type': 'application/json', 'cf-connecting-ip': 'fixture' };
    if (token) headers.authorization = 'Bearer ' + token;
    const response = await worker.fetch(new Request(origin + path,
      { method, headers, body: input && JSON.stringify(input) }), env);
    assert.equal(response.status, 200, path);
    await Promise.all(work.splice(0));
    return response.json();
  }
  assert.deepEqual(await call('/health', null, null, 'GET'), { status: 'ok', level: 'normal', push: false });
  const phone = (await call('/v1/accounts', {})).token;
  const offer = await call('/v1/pairing/start', { platform: 'windows' });
  assert.equal(ctx.storage.alarm, (now + 300) * 1000);
  const claim = await call('/v1/pairing/claim', offer, phone);
  instance = new RelayObject(ctx, {});
  const desktop = await call('/v1/pairing/poll', offer);
  assert.equal(desktop.deviceID, claim.deviceID);
  await call('/v1/snapshot', fixture('windows'), desktop.token);
  await call('/v1/activities', { activityID: 'fixture', pushToken: 'a'.repeat(64) }, phone);
  assert.equal(db.prepare('SELECT count(*) as n FROM activities').get().n, 0);
  ctx.storage.alarm = null;
  await instance.alarm();
  assert.ok(ctx.storage.alarm > (now + 300) * 1000);
  const body = await call('/v1/snapshot', null, phone, 'GET');
  assert.equal(body.devices[0].name, 'Windows PC');
  assert.equal(body.state.providers[0].todayTokens, 1200);
  assert.equal(body.state.sessions[0].title, '');
  await call('/v1/account', {}, phone, 'DELETE');
  assert.equal(db.prepare('SELECT count(*) AS n FROM sessions').get().n, 0);
});

test('sandbox and production APNs hosts are explicit and separate, with no redirected or live request', async () => {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const requests = [];
  assert.equal(process.env.PREVIEW_TOPIC, 'dev.coderim.CodeRim.RustPreview.Mobile');
  const options = { teamID: 'TEAM123456', keyID: 'KEY1234567', bundleID: process.env.PREVIEW_TOPIC,
    privateKey: privateKey.export({ type: 'pkcs8', format: 'pem' }),
    fetcher: async (url, init) => {
      assert.equal(init.headers['apns-topic'], process.env.PREVIEW_TOPIC + '.push-type.liveactivity');
      assert.equal(init.headers['apns-push-type'], 'liveactivity');
      requests.push([new URL(url).origin, init.redirect]);
      return Response.json({ reason: 'ServiceUnavailable' }, { status: 503 });
    } };
  for (const environment of ['sandbox', 'production']) {
    const send = createAPNs({ ...options, environment });
    const result = await send('a'.repeat(64), { aps: {} });
    assert.deepEqual(result, { status: 503, reason: 'ServiceUnavailable' });
  }
  assert.deepEqual(requests, [['https://api.sandbox.push.apple.com', 'error'], ['https://api.push.apple.com', 'error']]);
  for (const environment of ['', 'test', undefined]) assert.throws(() => createAPNs({ ...options, environment }));
});
