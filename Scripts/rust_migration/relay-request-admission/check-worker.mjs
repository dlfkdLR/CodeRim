import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {DatabaseSync} from 'node:sqlite';
import {mkdtemp,readdir,rm,stat,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {launch} from '../relay-session-access/runtime.mjs';

const epoch=1850000000, refs=['v2.1.41','a051566d','candidate'];
const fixture=new URL('fixture.mjs',import.meta.url), output=process.argv[3];
const hash=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
async function real(worker,route='/health') {
  const post=route==='/v1/accounts';
  const res=await worker.mf.dispatchFetch('https://fixture.invalid'+route,{method:post?'POST':'GET',
    headers:{'content-type':'application/json','CF-Connecting-IP':'fixture'},body:post?'{}':undefined});
  const body=await res.json();if(body.token)body.token='issued';
  return {status:res.status,headers:[...res.headers],body};
}
const histories={},restores=[],one=(worker,action,props={})=>worker.call('/_run',{action,...props});
for(const ref of refs) {
  const w=await launch(ref,undefined,fixture),records=[];
  try {
    for(const until of [epoch-1,epoch,epoch+0.5,'legacy text',{blob:[49]}]) {
      for(const count of [-2,4,5,6,'legacy count',{blob:[50]}]) {
        await w.call('/_seed',{row:[count,until],guard:true});
        const initial=await w.call('/_rows'),attempt=await one(w,'durable',{max:5,period:5});
        const first=await w.call('/_rows');await w.call('/_unguard');
        const retry=await one(w,'durable',{max:5,period:5});await w.call('/_time',{at:epoch+0.5});
        const third=await one(w,'durable',{max:5,period:5});
        records.push([initial.rows,attempt,first.rows,retry,third,(await w.call('/_rows')).rows]);
      }
    }
    for(const size of [0,1,9999,10000,10001,10007]) {
      await w.call('/_seed',{size,expiring:true});
      for(const at of [epoch,epoch+0.99,epoch+1,epoch-2,epoch+60,epoch+901]) {
        await w.call('/_time',{at});const snapshots=[];
        for(const k of ['sample-0','sample-6','sample-9999','kept-busy','kept-busy']) {
          snapshots.push(await one(w,'limit',{key:k,max:2,period:60}));
        }
        const http=await real(w);records.push([size,at,snapshots,http]);
      }
    }
    for(const initial of [{health:180},{account:[5,epoch+1]},{account:[4,epoch+1]},{budget:75000,account:[1,epoch+1]}]) {
      await w.call('/_seed',initial);
      for(const at of [epoch,epoch+0.99,epoch+1,epoch+60]) {
        await w.call('/_time',{at});records.push([initial,at,await real(w),await real(w,'/v1/accounts'),(await w.call('/_rows')).rows]);
      }
    }
    await w.call('/_seed',{health:180,account:[5,epoch+60],budget:0});
    const traffic=['/health','/v1/accounts','/health?unsupported=yes','/v1/unknown'];
    let previous=(await w.call('/_rows')).requests;
    for(const route of traffic) {
      const response=await real(w,route), current=(await w.call('/_rows')).requests;
      assert.equal(current-previous,1);records.push([route,response,current-previous]);previous=current;
    }
  } finally {await w.mf.dispose();}
  histories[ref]=records;
}
for(const ref of refs.slice(1))assert.deepEqual(histories[ref],histories[refs[0]]);
// A fresh instance must lose the per-object counter and reopen the same on-disk limit.
for(const [from,to] of [[refs[0],refs[2]],[refs[1],refs[2]],[refs[2],refs[0]],[refs[2],refs[2]]]) {
  const disk=await mkdtemp(join(tmpdir(),'coderim-admission-owned-'));
  let w;
  try {
    w=await launch(from,disk,fixture);await w.call('/_seed',{health:180,account:[5,epoch+5]});
    assert.equal((await real(w)).status,429);assert.equal((await real(w,'/v1/accounts')).status,429);
    const before=(await w.call('/_rows')).rows;assert.equal(before.length,1);
    await w.mf.dispose();w=null;
    const files=await readdir(disk,{recursive:true});
    const sqlite=files.filter(f=>f.endsWith('.sqlite'));
    assert(sqlite.length);assert((await stat(join(disk,sqlite[0]))).size>0);
    let stored;
    for (const name of sqlite) {
      const db = new DatabaseSync(join(disk,name),{readOnly:true});
      try {
        if(db.prepare("SELECT 1 FROM sqlite_master WHERE name='limits' AND type='table'").get()) {
          assert.equal(stored,undefined);
          stored=db.prepare('SELECT key,typeof(count) AS ct,quote(count) AS c,typeof(until) AS ut,quote(until) AS u FROM limits ORDER BY key').all().map(row=>({...row}));
        }
      } finally {db.close();}
    }
    assert.deepEqual(stored,before);
    w=await launch(to,disk,fixture);const restored=(await w.call('/_rows')).rows;assert.deepEqual(restored,before);
    assert.equal((await real(w)).status,200);assert.equal((await real(w,'/v1/accounts')).status,429);
    assert.deepEqual((await w.call('/_rows')).rows,before);
    await w.call('/_time',{at:epoch+5});assert.equal((await real(w,'/v1/accounts')).status,200);
    const final=(await w.call('/_rows')).rows;assert.equal(final[0].c,'1');
    restores.push({from,to,files:sqlite.length,diskRow:hash(stored),restored:hash(before),reset:hash(final)});
  } finally {await w?.mf.dispose();await rm(disk,{recursive:true,force:true});}
}
await writeFile(output,JSON.stringify({historyLength:histories.candidate.length,digests:Object.fromEntries(refs.map(r=>[r,hash(histories[r])])),restores,histories})+'\n');
