import assert from 'node:assert/strict';
import {performance} from 'node:perf_hooks';
import {writeFile} from 'node:fs/promises';
import {readProcess,processes} from '../relay-expiry-maintenance/observer.mjs';
import {launch} from '../relay-session-access/runtime.mjs';
const [,output,observer] = process.argv.slice(2);
const refs=[process.env.ADMISSION_REFERENCE ?? 'v2.1.41','a051566d','candidate'],fixture=new URL('fixture.mjs',import.meta.url);
const workers={}, samples={}, epoch=1850000000;
try {
  for(const ref of refs) {
    const old=processes(),w=await launch(ref,undefined,fixture);await w.call('/_rows');
    const added=[...processes()].filter(id=>!old.has(id));assert.equal(added.length,1);workers[ref]={...w,pid:added[0]};
  }
  // Fill sample state directly, outside the observed interval. No traffic is needed to reach a boundary.
  const profiles=[
    ['idle',{},null],['health-1',{size:1},{count:64,clients:4}],
    ['health-512',{size:512},{count:64,clients:4}],['mobile-32',{size:32,mobile:true},{route:'/v1/snapshot',count:24,clients:1}],['account',{size:16},{route:'/v1/accounts',count:8,clients:8}],
    ['health-capacity',{size:10000},{count:4,clients:1}],
    ['health-expired',{size:10000,expiring:true},{count:4,clients:1}],
  ];
  for(const [name,input,call] of profiles) {
    samples[name]=[];
    for(let round=0;round<13;round++) {
      const order=refs.slice(round%3).concat(refs.slice(0,round%3));if(round%2)order.reverse();
      const sample={};
      for(const ref of order) {
        const w=workers[ref];await w.call('/_seed',{...input,systemClock:true});
        const first=readProcess(observer,w.pid),start=performance.now();
        const reply=call?await w.call('/_measure',call):await new Promise(r=>setTimeout(r,160));
        const duration=performance.now()-start,last=readProcess(observer,w.pid);
        const statuses=reply?.result.map(([status])=>status);if(call)assert(statuses.every(s=>s===(name==='health-capacity'?503:200)));
        sample[ref]={cpuMs:last.cpu_ms-first.cpu_ms,wallMs:duration,footprint:last.footprint_bytes,wakeups:last.interrupt_wakeups-first.interrupt_wakeups,work:reply?.work,statuses};
      }
      if(round) samples[name].push(sample);
    }
  }
} finally {await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
await writeFile(output,JSON.stringify({perProfileSamples:12,samples})+'\n');
