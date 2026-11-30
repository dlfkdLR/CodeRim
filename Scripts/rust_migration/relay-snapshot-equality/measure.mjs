import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {launch} from '../relay-session-access/runtime.mjs';
import {snapshot} from './data.mjs';

const [,output,observer] = process.argv.slice(2);
if (!observer) throw Error('Expected Miniflare directory, output JSON and macOS process counter');
const revisions = ['v2.1.41','e6bd6191','candidate'];
const fixture = new URL('fixture.mjs',import.meta.url);
const readProcess = pid => JSON.parse(execFileSync(observer,[pid],{encoding:'utf8'}));
function processes() {
  const ps = execFileSync('ps',['-Ao','pid=,ppid=,comm='],{encoding:'utf8'});
  const owned = ps.trim().split('\n').map(line => line.trim().split(/\s+/));
  return new Set(owned.filter(([,parent,...path]) => Number(parent) === process.pid && path.join(' ').endsWith('/workerd')).map(([pid]) => pid));
}
const metrics = {}, count=64;
for(let group=0;group<2;group++){
  const workers={};
  try {
    for (const ref of group ? [...revisions].reverse() : revisions) {
      const before=processes(), instance=await launch(ref,undefined,fixture);
      await instance.call('/_state');
      const newProcesses=[...processes()].filter(pid=>!before.has(pid));
      assert.equal(newProcesses.length,1);
      workers[ref]={...instance,pid:newProcesses[0]};
    }
    for (const size of [0,1,16,64,100]) {
      const body=snapshot(size,size>1), wire=JSON.stringify({...body,generatedAt:body.generatedAt+1});
      for (const mode of size ? ['steady','changed'] : ['idle']) {
        const key=size+'-'+mode;
        const changed=structuredClone(body);
        if(mode==='changed')changed.sessions.at(-1).title+=' changed';
        const alternate=mode==='changed'?JSON.stringify(changed):undefined;
        for(let round=0;round<7;round++) {
          const offset=(round+group)%3;
          const order=revisions.slice(offset).concat(revisions.slice(0,offset));
          const comparison={};
          for (const ref of round%2 ? order.reverse() : order) {
            const r=workers[ref];
            await r.call('/_seed',{body});
            const before=readProcess(r.pid), start=performance.now();
            let work;
            if (mode==='idle') await new Promise(done=>setTimeout(done,400));
            else {
              const result=await r.call('/_burst',{wire,alternate,count});
              assert.equal(result.ok,count);
              work=result.work;
            }
            const wallMs=performance.now()-start, after=readProcess(r.pid);
            comparison[ref]={cpuMs:after.cpu_ms-before.cpu_ms,wallMs,footprintBytes:after.footprint_bytes,
              interruptWakeups:after.interrupt_wakeups-before.interrupt_wakeups,work};
          }
          if(round)(metrics[key]??=[]).push(comparison);
        }
      }
    }
  }finally{await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
}
await writeFile(output,JSON.stringify({requestsPerBurst:count,idleMilliseconds:400,metrics})+'\n');
