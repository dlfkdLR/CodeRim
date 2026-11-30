import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { wasmCatalogOrder } from '../migration/catalog-order.mjs';
import { wasmCatalogRange } from '../migration/picker.mjs';
import { desktopState } from '../src/model.mjs';

const bytes = await readFile(new URL('../migration/quick_picker.wasm', import.meta.url));
const time = 1804000000;
function snapshot(names, session = 0) {
  return { id: 'desk', name: 'Mac', receivedAt: time, snapshot: {
    generatedAt: time,
    providers: names.map((name, i) => ({id: 'p-' + i, name, state: 'ready', updatedAt: time, windows: []})),
    sessions: [{providerID:'p-' + session, phase:'waiting', title:'Fixture', since:time - 5}],
  }};
}

test('All Providers retains ICU, stable duplicate order and current rows across drills and renames', async () => {
  const {instance: {exports: wasm}} = await WebAssembly.instantiate(bytes);
  let sorts = 0;
  const getExports = () => ({ ...wasm, catalog_names_order(size) {
    sorts++;
    return wasm.catalog_names_order(size);
  } });
  const range = Object.assign(wasmCatalogRange(getExports), {order: wasmCatalogOrder(getExports)});
  const plain = wasmCatalogRange(getExports);
  const names = Array.from({length:100}, (_, i) => 'Service ' + (i * 553 % 837));
  function check(device, path) {
    const view = { deviceID: device.id, providerID: 'p-7', pickerVersion: 2, pickerMode: 'all', pickerOpen: true, pickerPath: path };
    const show = resolver => desktopState([device], {providerIDs:[]}, view, time, undefined, 0, undefined, resolver);
    const actual = show(range);
    assert.deepEqual(actual, show(plain));
    return actual.providerPicker;
  }
  const root = snapshot(names);
  check(root, []); // First visit uses the existing host path.
  for (const path of [[],[0],[1],[0,1],[0,1,2],[0,1,2,0]]) check(root, path);
  assert.equal(sorts, 1);
  wasm.memory.grow(1);
  names.reverse();
  check(snapshot(names), [1]);
  assert.equal(sorts, 2);
  names.fill('Service 002', 4, 20);
  names[5] = 'service 2';
  check(snapshot(names), []);
  names.splice(2, 5, '가', 'Å', 'A\u030a', 'ß', 'ss');
  const changed = snapshot(names, 13);
  changed.snapshot.providers[10].id = changed.snapshot.providers[9].id;
  check(changed, []).groups[0].firstName = 'local caller edit';
  for (const path of [[],[0],[2,1],[2,2,0],[2,2,0,1]]) check(changed, path);
});

test('two recurring devices reuse their order and a third replaces the older one', async () => {
  const {instance: {exports: wasm}} = await WebAssembly.instantiate(bytes);
  let dependencies = 0;
  const order = wasmCatalogOrder(() => { dependencies++; return wasm; });
  const compare = (a,b) => a.name.localeCompare(b.name);
  const list = snapshot(Array.from({ length: 17 }, (_, i) => 'Local ' + i)).snapshot.providers;
  for (const device of ['first','second','third','first','second','third']) assert.equal(order(device,list,compare), undefined);
  assert.equal(order('second',list.slice(0, 15),compare), undefined);
  assert.equal(dependencies, 0);
  const a = order('second',list,compare);
  const b = order('third',list,compare);
  assert.equal(dependencies, 2);
  assert.equal(order('second',list,compare), a);
  assert.equal(order('third',list,compare), b);
  assert.equal(dependencies, 2);
});

test('mixed digit scripts retain the released object sort at every leaf', async () => {
  const {instance: {exports: wasm}} = await WebAssembly.instantiate(bytes);
  const engine = wasmCatalogOrder(() => wasm);
  const collator = new Intl.Collator('en', {numeric:true, sensitivity:'base'});
  const compare = (a,b) => collator.compare(a.name,b.name) || a.id.localeCompare(b.id);
  const names = ['ßA\u030a', '001𝟙', '0𝟙', '001ss', 'Åo', 'da1', 'A\u030aØ', 'ö𝟙',
    'AØ', 'ö＋', 'Øda', 'ßß2', '0ß2', '하나1234', 'Aß', '𝟙ss'];
  const ids = [2,3,0,1,2,3,4,5,6,0,1,2,3,4,5,6];
  const list = names.map((name,i) => ({id:'a'+ids[i]+'-'+i, name}));
  const expected = [...list].sort(compare).map(p => p.id);
  engine('desk',list,compare);
  assert.deepEqual(Array.from(engine('desk',list,compare), i => list[i].id), expected);
});
