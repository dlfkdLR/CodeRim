import assert from 'node:assert/strict';
import {readProcess,processes} from './process.mjs';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {launch} from '../relay-session-access/runtime.mjs';
import {snapshot} from '../relay-snapshot-equality/data.mjs';

const [,output,observer] = process.argv.slice(2);
if (!observer) throw Error('Expected Miniflare directory, output JSON and macOS process counter');
const revisions = ['v2.1.41','5700116f','candidate'];
const fixture = new URL('../relay-snapshot-equality/fixture.mjs',import.meta.url);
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
    for (const [size,mode] of [[0,'idle'],[1,'plain'],[1,'unicode'],[16,'unicode'],[64,'plain'],[100,'plain'],[100,'unicode'],[100,'unique'],[100,'changed']]) {
      const body=snapshot(size,mode!=='plain');
      if(mode==='unique')for(const [i,p] of body.providers.entries())for(const [j,w]of p.windows.entries())w.name='Window '+j+' source '+i;
      const wire=JSON.stringify({...body,generatedAt:body.generatedAt+1}),key=size+'-'+mode;
      const changed=structuredClone(body);
      if(mode==='changed')changed.sessions.at(-1).title+=' updated';
      const alternate=mode==='changed'?JSON.stringify(changed):undefined;
        for(let round=0;round<6;round++) {
          const offset=(round+group)%3;
          const order=revisions.slice(offset).concat(revisions.slice(0,offset));
          const comparison={};
          for (const ref of round%2 ? order.reverse() : order) {
            const r=workers[ref];
            await r.call('/_seed',{body});
            const before=readProcess(observer,r.pid), start=performance.now();
            let work;
            if (mode==='idle') await new Promise(done=>setTimeout(done,400));
            else {
              const result=await r.call('/_burst',{wire,alternate,count});
              assert.equal(result.ok,count);
              work=result.work;
            }
            const wallMs=performance.now()-start, after=readProcess(observer,r.pid);
            comparison[ref]={cpuMs:after.cpu_ms-before.cpu_ms,wallMs,footprintBytes:after.footprint_bytes,
              interruptWakeups:after.interrupt_wakeups-before.interrupt_wakeups,work};
          }
          if(round)(metrics[key]??=[]).push(comparison);
        }
    }
  }finally{await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
}
await writeFile(output,JSON.stringify({requestsPerBurst:count,idleMilliseconds:400,metrics})+'\n');
