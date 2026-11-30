import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { Relay } from '../src/relay.mjs';
import { Store } from '../src/store.mjs';
import { nodeSQL } from '../src/node-sql.mjs';
import { jsPairing, wasmPairing } from '../src/pairing.mjs';

const { instance } = await WebAssembly.instantiate(await readFile(new URL('../migration/quick_picker.wasm', import.meta.url)));
const policies = [jsPairing, wasmPairing(() => instance.exports)];

for (const [index, policy] of policies.entries()) {
  test(`pairing policy ${index} rechecks a waiting poll and reuses a claimed offer`, async t => {
    const store = new Store(nodeSQL());
    let now = 1800000000;
    const relay = new Relay({ store, now: () => now, pollWait: 1 });
    relay.pairing = policy;
    t.after(async () => { await relay.settle(); store.sql.close(); });
    const post = (path, body, token) => relay.route('POST', '/v1/' + path, body, token, 'local');
    const mobile = (await post('accounts', {})).token;
    const offer = await post('pairing/start', { name: 'Fixture', platform: 'macOS' });
    let reads = 0;
    const read = relay.pairRow.bind(relay);
    relay.pairRow = id => { reads++; return read(id); };
    const waiting = post('pairing/poll', offer);
    assert.equal(reads, 1);
    await post('pairing/claim', offer, mobile);
    const result = await waiting;
    assert.equal(reads, 3);
    assert.deepEqual(await post('pairing/poll', offer), result);
    assert.equal(reads, 4);
    const next = await post('pairing/start', { name: 'Other', platform: 'macOS' });
    const expiring = post('pairing/poll', next);
    now = next.expiresAt;
    await assert.rejects(expiring, { status: 401, message: 'pairing_expired' });
    assert.equal(reads, 6);
  });

  test(`pairing policy ${index} preserves restored identities and unreadable rows at capacity`, t => {
    const store = new Store(nodeSQL()), now = 1800000000;
    t.after(() => store.sql.close());
    for (let n = 0; n < 16; n++) {
      store.run('INSERT INTO sessions VALUES (?,?,?,?)', 's'+n, 'fixture', 'desktop', now + 60);
      store.run('INSERT INTO devices VALUES (?,?,?,?)', 'd'+n, 'fixture', 's'+n, '{}');
    }
    for (const [payload, available] of [
      ['{}', false], ['null', false], ['{', false], ['{"snapshot":{"id":"old"}}', false],
      [String.raw`{"\u0069d":"old"}`, true], [String.raw`{"id":"old","\u0069d":"d0"}`, false],
      [String.raw`{"session":"s0","\u0073ession":null}`, true], ['{"session":0}', true],
    ]) {
      store.run('UPDATE devices SET data=? WHERE id=?', payload, 'd0');
      assert.equal(store.hasPairingSlot('fixture', now, 16, policy), available);
      assert.equal(store.one("SELECT data FROM devices WHERE id='d0'").data, payload);
    }
  });
}
