import assert from 'node:assert/strict';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {readProcess,processes} from '../relay-expiry-maintenance/observer.mjs';
import {launch} from '../relay-session-access/runtime.mjs';
const [,output,observer]=process.argv.slice(2),fixture=new URL('shipping.mjs',import.meta.url);
const refs=[process.env.ADMISSION_REFERENCE ?? 'v2.1.41','a051566d','candidate'],results=[];
for(let round=0;round<12;round++){
  const order=refs.slice(round%3).concat(refs.slice(0,round%3));if(round%2)order.reverse();
  const sample={};for(const ref of order) {
    const previous=processes(),worker=await launch(ref,undefined,fixture);
    try {
      await worker.mf.ready;
      const added=[...processes()].filter(id=>!previous.has(id));assert.equal(added.length,1);
      const read=()=>readProcess(observer,added[0]),start=read();const t0=performance.now();
      async function health() {
        const res=await worker.mf.dispatchFetch('https://owned.invalid/health');
        assert.equal(res.status,200);assert.equal((await res.json()).status,'ok');
      }
      await health();const coldMs=performance.now()-t0,cold=read();
      for(let i=0;i<3;i++)await health();
      const begin=read(),tb=performance.now();
      for(let i=0;i<24;i++)await health();
      const elapsed=performance.now()-tb,last=read();
      sample[ref]={firstCpu:cold.cpu_ms-start.cpu_ms,firstWall:coldMs,firstFootprint:cold.footprint_bytes,
        warmCpu:last.cpu_ms-begin.cpu_ms,warmWall:elapsed,warmFootprint:last.footprint_bytes};
    }finally{await worker.mf.dispose();}
  }
  results.push(sample);
}
await writeFile(output,JSON.stringify({freshObjectsPerRevision:12,ordinaryGetsPerWarmSample:24,results})+'\n');
