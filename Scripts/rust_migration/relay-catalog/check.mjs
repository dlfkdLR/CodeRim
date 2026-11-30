// Compare real picker responses and state transitions with the released model.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import * as candidate from '../../../MobileRelay/src/model.mjs';
import { lazyExports, wasmCatalogRange, wasmQuickPicker } from '../../../MobileRelay/migration/picker.mjs';

const releasedSource = execFileSync('git', ['show', 'v2.1.41:MobileRelay/src/model.mjs']);
const released = await import('data:text/javascript;base64,' + releasedSource.toString('base64'));
const wasm = await WebAssembly.compile(await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm', import.meta.url)));
const exportsForPicker = lazyExports(wasm);
const locate = wasmCatalogRange(exportsForPicker), quick = wasmQuickPicker(wasm, exportsForPicker);
const now = 1_802_000_000;
const hash = createHash('sha256');
let comparisons = 0;
function observed(fn) {
  try { return { value: fn() }; }
  catch (error) { return { error: error.message, status: error.status }; }
}
function same(a, b) {
  const before = observed(a), after = observed(b);
  assert.deepEqual(after, before);
  hash.update(JSON.stringify(before));
  comparisons++;
  return before.value;
}
const names = ['Service 10', 'service 2', '가', 'é', 'e\u0301', 'Same', 'Same', '服务'];
function device(count) {
  const providers = Array.from({ length: count }, (_, i) => ({
    id: 'peer-' + i, name: names[(i * 7) % names.length], state: 'ready', windows: [], updatedAt: now,
  }));
  return { id: 'peer-mac', name: 'Mac', platform: 'macOS', receivedAt: now - 30,
    snapshot: { generatedAt: now - 30, providers, sessions: providers.slice(0, 64).map((p, i) => ({
      providerID: p.id, title: 'Fixture', phase: i % 3 ? 'working' : 'waiting', since: now - i,
    })) } };
}
function view(d) {
  return { revision: 7, deviceID: d.id, providerID: 'peer-2', pickerVersion: 2, pickerMode: 'all',
    pickerOpen: true, pickerPath: [], providerHistory: { [d.id]: { pinned: ['peer-4'], recent: ['peer-2'] } } };
}
const prefs = { providerIDs: [] };
const visited = new Set();
for (let n = 0; n <= 100; n++) {
  const d = device(n), devices = [d];
  function walk(current, descend) {
    const input = [devices, prefs, current, now];
    const state = same(() => released.desktopState(...input),
      () => candidate.desktopState(...input, quick, undefined, undefined, locate));
    const tap = (axis, extra = {}) => {
      const args = [devices, prefs, current, axis, 1, now];
      return same(() => released.navigate(...args, extra), () => candidate.navigate(...args, { ...extra, quickPicker: quick, catalogRange: locate }));
    };
    for (const group of state.providerPicker.groups ?? []) {
      const next = tap('provider-group', { groupID: group.id });
      if (descend && next) walk(next, true);
    }
    if (descend) for (const option of state.providerPicker.options) visited.add(n + '/' + option.id);
    for (const axis of ['provider-back', 'provider-all', 'provider-pin', 'provider-page', 'provider', 'device', 'provider-picker']) tap(axis);
    tap('provider-group', { groupID: '19.2' });
    const provider = [devices, prefs, current, 'peer-2', d.id, now];
    same(() => released.selectProvider(...provider), () => candidate.selectProvider(...provider, quick, locate));
    const computer = [devices, prefs, current, d.id, now];
    same(() => released.selectDevice(...computer), () => candidate.selectDevice(...computer, quick, locate));
  }
  walk(view(d), true);
  // Old and malformed persisted paths use the same JavaScript property semantics.
  for (const path of [[2, 2, 2, 2, 2], ['0', '1'], [19], [-1], [], [null]]) {
    walk({ ...view(d), pickerPath: path, pickerOpen: n % 2 === 0 }, false);
  }
}
assert.equal(visited.size, 5050);
console.log(JSON.stringify({ comparisons, reachableProviders: visited.size, sha256: hash.digest('hex') }));
