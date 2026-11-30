import assert from 'node:assert/strict';
import {readProcess,processes} from './observer.mjs';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {launch} from '../relay-session-access/runtime.mjs';

const [,output,observer] = process.argv.slice(2);
if (!observer) throw Error('Expected Miniflare directory, output JSON and macOS process counter');
const revisions = ['v2.1.41','22895f0c','candidate'];
const fixture = new URL('fixture.mjs',import.meta.url);
const metrics={}, count=24;
for(let group=0;group<2;group++){
  const workers={};
  try{
    for(const ref of group?[...revisions].reverse():revisions){
      const before=processes(), instance=await launch(ref,undefined,fixture);
      await instance.call('/_state');
      const newProcesses=[...processes()].filter(pid=>!before.has(pid));
      assert.equal(newProcesses.length,1);workers[ref]={...instance,pid:newProcesses[0]};
    }
    const matrix=[[0,'idle'],[1,'alarm'],[1,'account'],[1,'pairing'],[1000,'alarm'],[1000,'account'],[1000,'pairing'],[1000,'backlog']];
    for(const [size,mode]of matrix){
      for(let round=0;round<6;round++){
        const offset=(round+group)%3, order=revisions.slice(offset).concat(revisions.slice(0,offset)), results={};
        for(const ref of round%2?order.reverse():order){
          const r=workers[ref];
          await r.call('/_seed',{count:size,bench:true,expiring:mode==='backlog'?4*count:0});
          const before=readProcess(observer,r.pid),start=performance.now();let work;
          if(mode==='idle')await new Promise(done=>setTimeout(done,400));
          else {
            const burst=await r.call('/_bench',{mode,count});assert.equal(burst.successes,count);assert.equal(burst.level,'normal');work=burst.work;
          }
          const wallMs=performance.now()-start,end=readProcess(observer,r.pid);
          results[ref]={cpuMs:end.cpu_ms-before.cpu_ms,wallMs,footprintBytes:end.footprint_bytes,
            interruptWakeups:end.interrupt_wakeups-before.interrupt_wakeups,work};
        }
        if(round)(metrics[size+'-'+mode]??=[]).push(results);
      }
    }
  }finally{await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
}
await writeFile(output,JSON.stringify({requestsPerBurst:count,metrics,idleMs:400})+'\n');
