import assert from 'node:assert/strict';
import {readProcess,processes} from './observer.mjs';
import {writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {launch} from '../relay-session-access/runtime.mjs';

const [,output,observer] = process.argv.slice(2);
if (!observer) throw Error('Expected Miniflare directory, output JSON and macOS process counter');
const fixture = new URL('fixture.mjs',import.meta.url);
const result=[],states=['previous','candidate','candidate-release-minimum'], count=160;
for(let group=0;group<2;group++){
  const workers={};
  try{
    for(const ref of (group?['candidate','22895f0c']:['22895f0c','candidate'])){
      const prior=processes(),worker=await launch(ref,undefined,fixture);
      await worker.call('/_seed',{count:1000,bench:true});
      const pids=[...processes()].filter(p=>!prior.has(p));assert.equal(pids.length,1);workers[ref]={...worker,pid:pids[0]};
    }
    for(let pair=0;pair<11;pair++){
      const row={},offset=(pair+group)%3,order=states.slice(offset).concat(states.slice(0,offset));
      for(const mode of pair%2?order.reverse():order){
        const r=workers[mode==='previous'?'22895f0c':'candidate'],before=readProcess(observer,r.pid),start=performance.now();
        const got=await r.call('/_bench',{mode:'alarm',count,releaseMinimum:mode==='candidate-release-minimum'});
        const wallMs=performance.now()-start,end=readProcess(observer,r.pid);
        assert.equal(got.successes,count);row[mode]={cpuUs:(end.cpu_ms-before.cpu_ms)*1000/count,wallUs:wallMs*1000/count,work:got.work};
      }
      if(pair)result.push(row);
    }
  }finally{await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));}
}
await writeFile(output,JSON.stringify({n:count,samples:result})+'\n');
