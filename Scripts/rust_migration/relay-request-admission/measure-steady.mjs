// Short user-sized groups through the actual Worker gateway. Rotate the measurement order;
// discard each group of objects long before their ordinary per-address quota is reached.
import assert from 'node:assert/strict';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {readProcess,processes} from '../relay-expiry-maintenance/observer.mjs';
import {launch} from '../relay-session-access/runtime.mjs';
const [,output,observer]=process.argv.slice(2),fixture=new URL('shipping.mjs',import.meta.url);
const refs=[process.env.ADMISSION_REFERENCE ?? 'v2.1.41','a051566d','candidate'],results=[];
async function health(worker) {
  const res=await worker.mf.dispatchFetch('https://owned.invalid/health');
  assert.equal(res.status,200);assert.equal((await res.json()).status,'ok');
}
for(let group=0;group<6;group++) {
  const groupOrder=refs.slice(group%3).concat(refs.slice(0,group%3));if(group%2)groupOrder.reverse();
  const workers={};try {
    for(const ref of groupOrder) {
      const old=processes(),w=await launch(ref,undefined,fixture);await w.mf.ready;
      const added=[...processes()].filter(id=>!old.has(id));assert.equal(added.length,1);
      workers[ref]={...w,pid:added[0]};for(let i=0;i<6;i++)await health(w);
    }
    for(let round=0;round<6;round++) {
      const order=refs.slice(round%3).concat(refs.slice(0,round%3));if((round+group)%2)order.reverse();
      const sample={};for(const ref of order) {
        const w=workers[ref],first=readProcess(observer,w.pid),start=performance.now();
        for(let i=0;i<12;i++)await health(w);
        const wall=performance.now()-start,last=readProcess(observer,w.pid);
        sample[ref]={cpu:last.cpu_ms-first.cpu_ms,wall,footprint:last.footprint_bytes};
      }
      results.push(sample);
    }
  }finally{await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
}
await writeFile(output,JSON.stringify({independentObjectGroups:6,warmGetsPerSample:12,results})+'\n');
