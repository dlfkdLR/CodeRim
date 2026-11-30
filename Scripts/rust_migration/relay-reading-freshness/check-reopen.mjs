import {launch,sample,device,base} from './runtime.mjs';
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {mkdtemp,readdir,rm,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
const [,out]=process.argv.slice(2);
if (!out) throw Error('Expected Miniflare installation and output JSON path');
async function disk(dir) {
  for(const f of await readdir(dir,{recursive:true})) {
    if(!f.endsWith('.sqlite'))continue;
    const db=new DatabaseSync(join(dir,f),{readOnly:true});
    try {
      if(!db.prepare("SELECT name FROM sqlite_master WHERE name='devices'").get())continue;
      assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
      return ['devices','activities','views'].map(t=>db.prepare('SELECT * FROM '+t+' ORDER BY rowid').all().map(row=>({...row})));
    } finally {db.close();}
  }
  throw Error('Nonempty DO database not found');
}
async function cycle(versions) {
  const dir=await mkdtemp(join(tmpdir(),'reading-reopen-')),stages=[];
  try {
    for(const [i,v] of versions.entries()) {
      const r=await launch(v,dir);
      let last;
      try {
        if(!i) await r.call('/_seed',{devices:[device(sample(3,base,[base+3,base+90]))],view:{deviceID:'desk',providerID:'p2'},live:true});
        const offsets=[0,3,301];await r.call('/_clock',{offset:offsets[i]});
        if(i>0) assert.deepEqual(await r.call('/_rows'),stages.at(-1).rows);
        const first=await r.call('/_run',{path:'/v1/snapshot'});
        const wake=await r.call('/_run',{alarm:true});
        assert.equal(first.result.status,200);
        if(i===1){
          const b=sample(3,base+3,[base+400,base+1000],'partial');b.generatedAt=base+3;
          const posted=await r.call('/_run',{path:'/v1/snapshot',method:'POST',body:b,who:'desk'});
          assert.equal(posted.result.status,200);
        }
        last=await r.call('/_run',{path:'/v1/snapshot'});
        stages.push({first:first.result,wake:wake.wakes,storedAlarm:last.storedAlarm,push:wake.sends,rows:last.rows,final:last.result});
      } finally {await r.mf.dispose();}
      const onDisk=await disk(dir);
      assert.equal(onDisk[0].length,1);assert.equal(onDisk[1].length,1);
      assert.deepEqual(onDisk,last.rows);
    }
  } finally {await rm(dir,{recursive:true,force:true});}
  return stages;
}
const publicRef='v2.1.41',previous='dfe1b10a';
const runs=[[publicRef,publicRef,publicRef],[previous,previous,previous],['candidate','candidate','candidate'],
  [publicRef,'candidate',publicRef],[previous,'candidate',previous],['candidate',previous,'candidate']];
let expected;const checked=[];
for(const seq of runs) {
  const result=await cycle(seq);
  if(expected)assert.deepEqual(result,expected);else expected=result;
  checked.push(seq);
}
await writeFile(out,JSON.stringify({sequences:checked,stages:expected})+'\n');
