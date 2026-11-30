import assert from 'node:assert/strict';
import {writeFile} from 'node:fs/promises';
import {launch} from '../relay-session-access/runtime.mjs';
import {snapshot} from '../relay-snapshot-equality/data.mjs';
import {processes,readProcess} from './process.mjs';

const [,output,observer]=process.argv.slice(2);
if(!observer)throw Error('Expected Miniflare directory, output path and macOS process counter');
const refs=['v2.1.41','5700116f','candidate'];
const fixture=new URL('fixture-kernel.mjs',import.meta.url);
const timings=[],workers={},count=4096;
try {
  for(const ref of refs){
    const before=processes(),worker=await launch(ref,undefined,fixture);
    await worker.call('/_ready');
    const pids=[...processes()].filter(p=>!before.has(p));
    assert.equal(pids.length,1);
    workers[ref]={...worker,pid:pids[0]};
  }
  for(const [size,mode] of [[1,'unicode'],[16,'unicode'],[100,'unique'],[100,'common'],[100,'unicode']]){
    const body=snapshot(size,mode!=='common');
    if(mode==='unique')for(const [i,p]of body.providers.entries())for(const[j,w]of p.windows.entries())w.name='Window '+j+' source '+i;
    for(let pair=0;pair<11;pair++){
      const row={size,mode,sides:{}},offset=pair%3,order=refs.slice(offset).concat(refs.slice(0,offset));
      for(const ref of pair%2?order.reverse():order){
        const worker=workers[ref],start=readProcess(observer,worker.pid);
        const result=await worker.call('/_normalize',{body,count});
        const end=readProcess(observer,worker.pid);
        assert.equal(result,count*(body.providers.length+body.sessions.length+body.providers[0].name.length));
        row.sides[ref]=(end.cpu_ms-start.cpu_ms)*1000/count;
      }
      if(pair)timings.push(row);
    }
  }
}finally{
  await Promise.all(Object.values(workers).map(w=>w.mf.dispose()));
}
await writeFile(output,JSON.stringify({timings,count,refs})+'\n');
