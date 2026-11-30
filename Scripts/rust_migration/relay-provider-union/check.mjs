import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { wasmProviderUnion } from '../../../MobileRelay/migration/provider-union.mjs';
const module = await WebAssembly.compile(await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm', import.meta.url)));
const kernel = new WebAssembly.Instance(module).exports;
let calls = 0;
const exports = { ...kernel, provider_union(...args) { calls++; return kernel.provider_union(...args); } };
const closures = [wasmProviderUnion(() => exports), wasmProviderUnion(() => exports)];
let cases = 0, rows = 0;
function reference(devices) {
    const map = new Map();
    for (const d of devices)
        for (const p of d.snapshot?.providers ?? [])
            map.set(p.id, { id: p.id, name: p.name });
    return [...map.values()].sort((a, b) => a.name.localeCompare(b.name));
}
function check(which, owner, devices, expectedFast) {
    const result = closures[which](owner, devices);
    if (expectedFast !== undefined)
        assert.equal(result !== undefined, expectedFast);
    assert.deepEqual(result ?? reference(devices), reference(devices));
    cases++;
    rows += devices.reduce((n, d) => n + (d.snapshot?.providers?.length ?? 0), 0);
    return result;
}
const labels = ['Alpha', 'Ångström', 'A\u030angström', 'alpha', '東京', '9', '09', '🚀', '\ud800', 'Z', ''];
function profile(d, n, modulus = n) {
    return Array.from({ length: d }, (_, j) => ({ snapshot: { providers: Array.from({ length: n }, (_, i) => ({
                id: 'custom-' + ((i * 17 + j * 89) % modulus), name: labels[(i + j) % labels.length],
            })) } }));
}
for (const [devices, per, fast] of [[1, 31, false], [1, 32, true], [16, 100, true], [1, 1600, true], [1, 1601, false], [17, 2, false], [1, 0, false]]) {
    const ds = profile(devices, per, 57);
    check(0, 'owned', ds);
    check(0, 'owned', ds, fast);
}
// Two objects share one Wasm instance but each holds its own plan. An unchanged
// hit needs no borrowed view, while both closures must recover on the next miss.
const a = profile(3, 82, 51), b = profile(4, 38, 73);
check(0, 'first', a);
check(0, 'first', a, true);
check(1, 'second', b);
check(1, 'second', b, true);
for (const pages of [0, 1, 0, 2]) {
    const before = calls, old = kernel.memory.buffer;
    kernel.memory.grow(pages);
    assert.equal(old.byteLength, 0);
    const ra = check(0, 'first', a);
    ra[0].name = 'caller edited';
    ra.reverse();
    check(1, 'second', b);
    assert.equal(calls, before);
    for (const [i, ds] of [[0, a], [1, b]]) {
        ds[0].snapshot.providers.unshift(ds[0].snapshot.providers.pop());
        check(i, i === 0 ? 'first' : 'second', ds, false);
        check(i, i === 0 ? 'first' : 'second', ds, true);
    }
    assert.equal(calls, before + 2);
}
let state = 249613;
const next = n => ((state = (Math.imul(1664525, state) + 1013904223) >>> 0) % n);
for (let i = 0; i < 1500; i++) {
    const ds = i % 3 ? a : b, list = ds[next(ds.length)].snapshot.providers;
    const row = list[next(list.length)], op = next(5);
    if (op === 0)
        list.reverse();
    if (op === 1)
        row.id = 'owner-' + next(110);
    if (op === 2)
        row.name = labels[next(labels.length)];
    if (op === 3)
        row.todayTokens = next(3000);
    if (op === 4)
        ds.reverse();
    check(i % 2, 'own-' + next(3), ds);
}
const bad = profile(1, 35);
bad[0].snapshot.providers[0].id = null;
check(0, 'owned', bad, false);
bad[0].snapshot.providers[0].id = 'custom-0';
bad[0].snapshot.providers[0].name = 'x'.repeat(33);
check(0, 'owned', bad, false);
const addr = kernel.provider_union_buffer();
const raw = new Uint16Array(kernel.memory.buffer, addr);
assert.equal(kernel.provider_union(17), -1);
raw.fill(0, 0, 16);
raw[0] = 1601;
assert.equal(kernel.provider_union(1), -1);
raw[0] = 1;
raw[16] = 1;
assert.equal(kernel.provider_union(1), -1);
raw[0] = 0;
assert.equal(kernel.provider_union(1), 0);
console.log(JSON.stringify({ cases, rows, rustCalls: calls, detachedBuffers: 4, objects: 2, rawBounds: 4 }));
