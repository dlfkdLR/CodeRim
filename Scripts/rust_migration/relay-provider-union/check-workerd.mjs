import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { launch } from '../relay-session-access/runtime.mjs';
const [, output] = process.argv.slice(2);
const fixture = new URL('fixture.mjs', import.meta.url), pre = '22b000b4', post = process.env.PRODUCT ?? 'candidate', refs = ['v2.1.41', pre, post];
const hash = x => createHash('sha256').update(JSON.stringify(x)).digest('hex');
const labels = ['Å', 'A\u030a', 'Æ', 'Z', 'Z 2', 'z 02', '𐐀', '은', '次', 'ß', 'a', '', String.fromCharCode(0xd800)];
function snapshot(device, count = 63, distinct = 86) {
  return {
    schemaVersion: 1, generatedAt: 1804000000, sessions: [],
    providers: Array.from({ length: count }, (_, i) => ({
      id: 'fixture-' + ((device * 41 + i) % distinct), name: labels[(i + device) % labels.length],
      state: 'ready', updatedAt: 1804000000, localState: 'ready', todayTokens: 81, windows: [],
    })),
  };
}
const persist = await mkdtemp(join(tmpdir(), 'own-relay-union-'));
const results = [];
let ordinary = 0, sql = 0;
async function compare(ref) {
    const w = await launch(ref, undefined, fixture), digests = [];
    try {
        for (const [num, n] of [[1, 0], [1, 2], [2, 15], [2, 16], [4, 35], [8, 100], [16, 100], [1, 1601], [17, 2]]) {
            let devices = Array.from({ length: num }, (_, d) => snapshot(d, n));
            await w.call('/_seed', { devices, twin: true });
            const record = async (req) => { const out = await w.call('/_ordinary', req); ordinary++; digests.push(hash(out)); return out; };
            for (const who of ['mobile', 'mobile', 'other', 'mobile'])
                assert.equal((await record({ who })).status, 200);
            if (n > 100)
                continue;
            const change = snapshot(num - 1, n, Math.max(n, 86));
            if (n)
                change.providers[0].name = 'changed ω';
            const write = await record({ method: 'POST', who: 'desk-' + (num - 1), body: change });
            assert.equal(write.status, 200);
            const view = await record({ method: 'POST', path: '/v1/view', body: { expectedRevision: 42, axis: 'device' } });
            assert.equal(view.status, 200);
            for (const suffix of ['\u0301', 'last', '-3']) {
                if (n)
                    change.providers[0].name += suffix;
                await w.call('/_restore', { id: 'desk-' + (num - 1), row: { snapshot: change } });
                assert.equal((await record({})).status, 200);
            }
            const rows = await w.call('/_rows');
            sql += rows.reduce((k, t) => k + t.length, 0);
            digests.push(hash(rows));
            for (const broken of (n >= 16 ? [{ providers: [null], sessions: [] }, { providers: {}, sessions: [] }, { providers: [{ id: 'one', name: 4 }, { id: 'two', name: 6 }], sessions: [] }] : [])) {
                await w.call('/_restore', { id: 'desk-0', row: { snapshot: broken } });
                const before = await w.call('/_rows');
                await record({});
                const after = await w.call('/_rows');
                assert.deepEqual(after, before);
                digests.push(hash(after));
            }
        }
    }
    finally {
        await w.mf.dispose();
    }
    return digests;
}
try {
    const base = await compare(refs[0]);
    for (const ref of refs.slice(1))
        assert.deepEqual(await compare(ref), base);
    for (const order of [[refs[0], post, refs[0]], [post, pre, post], [pre, post, pre]]) {
        const own = join(persist, order.join('-'));
        let expected;
        for (const [i, ref] of order.entries()) {
            const w = await launch(ref, own, fixture);
            try {
                if (!i) {
                    await w.call('/_seed', { devices: Array.from({ length: 8 }, (_, d) => snapshot(d)), twin: true });
                    const input = snapshot(7);
                    input.providers[12].name = 'persisted Ω';
                    assert.equal((await w.call('/_ordinary', { who: 'desk-7', method: 'POST', body: input })).status, 200);
                }
                const ordinary = await w.call('/_ordinary', {});
                assert.equal(ordinary.status, 200);
                const rows = await w.call('/_rows');
                assert(rows[0].length === 16);
                const compared = { ordinary, rows };
                if (!i)
                    expected = compared;
                else
                    assert.deepEqual(compared, expected);
                results.push({ ref, step: i, public: hash(ordinary), rows: hash(rows), count: rows[0].length });
            }
            finally {
                await w.mf.dispose();
            }
        }
    }
    await writeFile(output, JSON.stringify({ refs, casesPerVersion: base.length, http: ordinary, sqlRows: sql, completeComparisons: hash(base), restart: results }, null, 2) + '\n');
}
finally {
    await rm(persist, { recursive: true, force: true });
}
