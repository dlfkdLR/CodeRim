// Optional local macOS measurement. The counter executable is built from
// Scripts/rust_migration/mac_process_usage.c and reads only the test process.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
const sha = v => createHash('sha256').update(v).digest('hex');

export async function profile(previous, candidate, counter) {
  const measure = pid => JSON.parse(execFileSync(counter,[String(pid)],{encoding:'utf8'}));
  const samples = {};
  for (const level of ['normal','busy','critical']) {
    for (const operation of ['health','snapshot','alarm','settle','idle']) {
      const n = operation === 'idle' ? 1 : 24;
      const group = [];
      for (let round = 0; round < (operation === 'idle' ? 4 : 10); round++) {
        const values = {};
        for (const [name,runtime] of (round%2 ? [['previous',previous],['candidate',candidate]] : [['candidate',candidate],['previous',previous]])) {
          const {call,mf,pid} = runtime;
          assert.equal((await call('profile-seed?level='+level)).level,level);
          const beforeRows = await call('profile-rows');
          let body = '';
          const cpu = measure(pid), start = performance.now();
          for (let i = 0; i < n; i++) {
            if (operation === 'idle') { await new Promise(done=>setTimeout(done,250)); continue; }
            if (operation === 'alarm' || operation === 'settle') {
              assert.equal(await call('profile-'+operation),'ready'); continue;
            }
            const url = 'https://relay.invalid/'+(operation==='health'?'health':'v1/snapshot');
            const response = await mf.dispatchFetch(url,{headers:{authorization:'Bearer fixture-phone'}});
            assert.equal(response.status,200);
            const content = await response.text();
            if (!i) body = content; else assert.equal(content,body);
          }
          const wallUs = (performance.now()-start)*1000/n;
          const end = measure(pid), rows = await call('profile-rows');
          values[name] = {cpuUs:(end.cpu_ms-cpu.cpu_ms)*1000/n,wallUs,
            reads:rows.reads-beforeRows.reads,writes:rows.writes-beforeRows.writes,body:sha(body)};
        }
        for (const k of ['reads','writes','body']) assert.equal(values.candidate[k],values.previous[k],level+'/'+operation+'/'+k);
        if (round) group.push(values);
      }
      samples[level+'/'+operation] = {operations:n,samples:group};
    }
  }
  return {unit:'per operation, or per 250 ms sleep for idle',samples};
}
