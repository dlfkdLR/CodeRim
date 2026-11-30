import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { launch, sample, device, base } from './runtime.mjs';
const [,out]=process.argv.slice(2), versions=['v2.1.41','dfe1b10a','candidate'];
if (!out) throw Error('Expected Miniflare installation and output JSON path');
const read={path:'/v1/snapshot'},alarm={alarm:true};
const stages=[0,0.125,1,2,299,300,300.125,301,659,660,661,1860];
async function scenario(r) {
  const traces={},costs={},invocations={};
  const cases=[['empty',{}],['no report',{devices:[device(null,{receivedAt:0})]}],
    ['ready',{devices:[device(sample())],live:true}],['partial',{devices:[device(sample(1,base,[base+2,base+300.125],'partial'))],live:true}],
    ['zero reset',{devices:[device(sample(1,base,[0,null]))],live:true}],
    ['catalog',{devices:[device(sample(100,base,[base+300,base+30]))],view:{deviceID:'desk',providerID:'p99'},live:true}],
    ['filtered 100',{devices:[device(sample(100))],prefs:Array.from({length:100},(_,i)=>'p'+(99-i)),view:{deviceID:'desk',providerID:'p82'},live:true}],
    ['restored repeated preference',{devices:[device(sample(52))],prefs:Array.from({length:66},(_,i)=>i%3===0?'p38':null),view:{deviceID:'desk',providerID:'missing'},live:true}],
    ['restored string preference',{devices:[device(sample(40))],prefs:'p32',live:true}],
    ['second desktop',{devices:[device(sample(4,base-1000,[base+35.125])),device(sample(3,base-299.875,[base+10,base+99]))],view:{providerID:'p2',deviceID:'other'},live:true}],
    ['legacy timestamp',{devices:[device(sample(1,String(base),[String(base+12)]))],live:true}],
    ['long window',{devices:[device(sample(1,null,[base+5]),{onlineWindow:1860})],live:true}],
    ['restored null heartbeat window',{devices:[device(sample(2),{onlineWindow:null})],live:true}],
    ['old three-reset reading',{devices:[device(sample(1,base,[base+1,base+19,base+55]))],live:true}],
    ['restored null reset entry',{devices:[device({...sample(),providers:[{...sample().providers[0],windows:[null]}]})]}],
    ['duplicate provider ID',{devices:[device({...sample(),providers:[sample().providers[0],{...sample().providers[0],state:'loading'}]})],live:true}],
    ['untracked state',{devices:[device(sample(1,base,[],'loading'))],live:true}]];
  for(const [name,seed] of cases){
    const trace=[],cost=[],calls=[];await r.call('/_seed',seed);
    for(const offset of stages){
      await r.call('/_clock',{offset});
      for(const action of seed.live?[read,alarm]:[read]) {
        const {work,rustCalls,...result}=await r.call('/_run',action);trace.push(result);cost.push(work);calls.push(rustCalls);
      }
    }
    traces[name]=trace;costs[name]=cost;invocations[name]=calls;
  }
  for(const mismatch of [false,true]){
    const name=mismatch?'mismatched identity':'heartbeats';
    await r.call('/_seed',{devices:[device(sample(4))],mismatch,live:false}); const trace=[],cost=[],calls=[];
    for(const [offset,change] of [[0,false],[30,false],[120,true],[300,false],[660,false],[990,false],[2000,true]]){
      await r.call('/_clock',{offset});const payload=sample(4);
      payload.generatedAt=base+offset; if(change)payload.providers[2].updatedAt=base+offset;
      const {work,rustCalls,...result}=await r.call('/_run',{path:'/v1/snapshot',method:'POST',body:payload,who:'desk'});
      trace.push(result);cost.push(work);calls.push(rustCalls);
    }
    traces[name]=trace;costs[name]=cost;invocations[name]=calls;
  }
  await r.call('/_seed',{devices:[device(sample(5))]});
  const errors=[],errorWork=[],errorCalls=[];
  for(const action of [{path:'/v1/snapshot',method:'POST',who:'desk',body:{schemaVersion:3}},
    {path:'/v1/snapshot',method:'POST',who:'desk',body:{...sample(),generatedAt:base+400}},
    {path:'/v1/snapshot',method:'POST',who:'mobile',body:sample()},{path:'/v1/snapshot',who:'unknown'}]) {
    const {work,rustCalls,...reply}=await r.call('/_run',action);errors.push(reply);errorWork.push(work);errorCalls.push(rustCalls);
  }
  traces['rejected requests']=errors;costs['rejected requests']=errorWork;invocations['rejected requests']=errorCalls;
  return {traces,costs,invocations};
}
const results={};
for(const rev of versions) {
  const dir=await mkdtemp(join(tmpdir(),'reading-behavior-'));const r=await launch(rev,dir);
  try {results[rev]=await scenario(r);}
  finally{await r.mf.dispose();await rm(dir,{recursive:true,force:true});}
}
if (results.candidate && results.dfe1b10a) {
  const {traces,costs,invocations}=results.candidate;
  assert.deepEqual(traces,results.dfe1b10a.traces);
  assert.deepEqual(costs,results.dfe1b10a.costs);
  assert(Object.values(invocations).flat().some(n=>n>0));
  assert.deepEqual(traces['rejected requests'].map(s=>s.result.status),[400,400,403,401]);
  assert(traces['mismatched identity'].every(s=>s.result.status===401 && s.result.body.error==='pairing_required'));
  if (results['v2.1.41']) {
    for (const [name,rows] of Object.entries(traces))
      if(name!=='mismatched identity')assert.deepEqual(rows,results['v2.1.41'].traces[name],name);
    assert(traces['mismatched identity'].every(s=>JSON.parse(s.rows[0][0].data).id==='restored-other'));
  }
}
await writeFile(out,JSON.stringify(results)+'\n');
