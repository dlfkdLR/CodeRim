import { writeFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';
import assert from 'node:assert/strict';
import { launch } from '../relay-session-access/runtime.mjs';
import { processes, readProcess } from '../relay-expiry-maintenance/observer.mjs';
const [, observer, output, ...refs] = process.argv.slice(2);
const picks = [[1, 2, 1], [2, 14, 1], [8, 64, 1], [16, 100, 1], [8, 64, 0]];
function fixtures(deviceCount, providerCount, overlap) {
  const labels = ['Café', 'Ångström', 'Custom', 'Quota', 'Zed', 'alpha'];
  return Array.from({ length: deviceCount }, (_, device) => ({
    schemaVersion: 1, generatedAt: 1804000000, sessions: [],
    providers: Array.from({ length: providerCount }, (_, i) => {
      const key = overlap ? i : i + device * providerCount;
      return {
        id: 'fixture-' + key, name: labels[key % labels.length] + ' ' + ((key * 827319) % 12721),
        state: 'ready', localState: 'ready', updatedAt: 1804000000, todayTokens: 5341,
        windows: [{ name: 'Daily', remainingPercent: 80, resetsAt: 1804055123 }],
      };
    }),
  }));
}
const samples = [];
for (let launchRound = 0; launchRound < 2; launchRound++) {
    const workers = new Map();
    try {
        for (const ref of launchRound ? [...refs].reverse() : refs) {
            const prev = processes(), worker = await launch(ref, undefined, new URL('./fixture.mjs', import.meta.url));
            await worker.mf.ready;
            const added = [...processes()].filter(i => !prev.has(i));
            assert.equal(added.length, 1);
            workers.set(ref, { ...worker, pid: added[0] });
        }
        for (const [d, n, overlap] of picks) {
            const devices = fixtures(d, n, overlap);
            for (const w of workers.values())
                await w.call('/_seed', { devices, twin: true });
            for (const mode of ['http', 'alternate']) {
                for (const w of workers.values())
                    await w.call('/_batch', { mode, times: 12 });
                for (let batch = 0; batch < 10; batch++) {
                    const ord = refs.slice(batch % refs.length).concat(refs.slice(0, batch % refs.length));
                    if ((batch + launchRound) % 2)
                        ord.reverse();
                    for (const ref of ord) {
                        const w = workers.get(ref), read = () => readProcess(observer, w.pid), times = 44;
                        const before = read(), beg = performance.now(), res = await w.call('/_batch', { mode, times });
                        const elapsed = performance.now() - beg, after = read();
                        samples.push({ launchRound, batch, d, n, overlap, mode, ref, times, cpu: (after.cpu_ms - before.cpu_ms) / times, wall: elapsed / times, footprint: after.footprint_bytes, ...res });
                    }
                }
            }
            writeFileSync(output, JSON.stringify(samples));
        }
    }
    finally {
        for (const w of workers.values())
            await w.mf.dispose();
    }
}
