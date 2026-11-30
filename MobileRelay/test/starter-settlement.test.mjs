import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {Relay} from '../src/relay.mjs';
import {Store} from '../src/store.mjs';
import {nodeSQL} from '../src/node-sql.mjs';
import {settleStarter, wasmStarterSettlement} from '../src/starter-settlement.mjs';
import {wasmStarterPlan} from '../migration/starter.mjs';

const {instance} = await WebAssembly.instantiate(await readFile(new URL('../migration/quick_picker.wasm', import.meta.url)));
const exports = () => instance.exports;
const now = 1804000000.5;

test('a delayed launch reply targets the attempt and token that were submitted', t => {
  const sql = nodeSQL();
  t.after(() => sql.close());
  const store = new Store(sql);
  const sent = {session:'phone', owner:'account', data:{token:'original', startedAt:now}};
  const policy = wasmStarterSettlement(exports);
  function finish(current, status, reason) {
    store.saveStarter({...sent, data:current});
    return settleStarter(store, sent, now, {status, reason}, policy);
  }
  assert.equal(finish({token:'replacement', startedAt:now + 11}, 410), now + 311);
  assert.equal(store.starter(sent.session).data.token, 'replacement');
  assert.equal(finish({token:'original', startedAt:now + 1}, 503), Infinity);
  assert.equal(store.starter(sent.session).data.startedAt, now + 1);
  assert.equal(finish({...sent.data, newerField:true}, 400, 'BadDeviceToken'), Infinity);
  assert.equal(store.starter(sent.session).data.newerField, true);
  assert.equal(finish(sent.data, 503), now + 60);
  assert.equal(store.starter(sent.session).data.startedAt, now - 240);
  assert.equal(finish(sent.data, 400, 'DeviceTokenNotForTopic'), Infinity);
  assert.equal(store.starter(sent.session), undefined);
});

test('a restored owner index keeps a bulk starter pass in the original mutation order', async t => {
  const sql = nodeSQL();
  t.after(() => sql.close());
  const store = new Store(sql);
  const relay = new Relay({store, now:() => now});
  relay.starterPlan = wasmStarterPlan(exports);
  relay.starterSettlement = wasmStarterSettlement(exports);
  sql.exec('DROP INDEX starters_owner; CREATE INDEX restored_order ON starters(owner,session)');
  for (let i = 4; i >= 0; i--) {
    store.run('INSERT INTO sessions VALUES (?,?,?,?)', 'phone-'+i, 'account', 'mobile', now + 1000);
    store.saveStarter({session:'phone-'+i, owner:'account', data:{}});
  }
  await relay.startActivities('account', now, []);
  store.run("UPDATE sessions SET role='desktop' WHERE hash='phone-0'");
  sql.exec(`CREATE TRIGGER change_login AFTER DELETE ON starters WHEN old.session='phone-0'
    BEGIN UPDATE sessions SET role='desktop' WHERE hash='phone-4'; END`);
  await relay.startActivities('account', now, []);
  assert.deepEqual(store.starters('account').map(row => row.session), ['phone-1','phone-2','phone-3']);
});
