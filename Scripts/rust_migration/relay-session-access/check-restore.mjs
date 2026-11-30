import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {createHash} from 'node:crypto';
import {mkdtemp,readdir,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {launch,base} from './runtime.mjs';
const [,out]=process.argv.slice(2),year=365*86400,thirty=30*86400;
const digest=v=>createHash('sha256').update(v).digest('hex');
async function readDisk(dir){
  for(const f of await readdir(dir,{recursive:true})){
    if(!f.endsWith('.sqlite'))continue;
    const db=new DatabaseSync(join(dir,f),{readOnly:true});
    try{
      if(!db.prepare("select name from sqlite_master where name='sessions'").get())continue;
      assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
      return ['sessions','devices','views','activities','starters','users'].map(t=>db.prepare('SELECT * FROM '+t+' ORDER BY rowid').all().map(r=>({...r})));
    }finally{db.close();}
  }
  throw Error('Missing SQLite store');
}
async function journey(sequence) {
  const root=await mkdtemp(join(tmpdir(),'paired-lifetime-')),observed=[];
  let prior,phone,desktop,expectedGeneration;
  try{
    for(const [i,rev]of sequence.entries()){
      const r=await launch(rev,root);
      try{
        if(i===0){
          await r.call('/_seed',{});
          const wire=(q)=>r.call('/_wire',q);
          await r.call('/_fault',{mode:'insert'});
          const before=await r.call('/_state');
          assert.equal((await wire({method:'POST',path:'/v1/accounts',body:{},token:null})).status,500);
          assert.deepEqual(await r.call('/_state'),before);
          await r.call('/_fault',{});
          const account=await wire({method:'POST',path:'/v1/accounts',body:{},token:null});
          assert.equal(account.status,200);phone=account.body.token;assert.equal(account.body.expiresAt,base+year);
          const pairing=await wire({method:'POST',path:'/v1/pairing/start',body:{name:'End to end',platform:'macOS'},token:null});
          assert.equal(pairing.status,200);
          assert.equal((await wire({method:'POST',path:'/v1/pairing/claim',body:pairing.body,token:phone})).status,200);
          const poll=await wire({method:'POST',path:'/v1/pairing/poll',body:pairing.body,token:null});
          assert.equal(poll.status,200);desktop=poll.body.token;assert.equal(poll.body.expiresAt,base+year);
          const report={schemaVersion:1,generatedAt:base,providers:[],sessions:[]};
          assert.equal((await wire({method:'POST',path:'/v1/snapshot',body:report,token:desktop})).status,200);
          const first=await wire({token:phone});assert.equal(first.status,200);expectedGeneration=first.body.state.dataVersion;
          observed.push(['issued',first.body.devices.length,expectedGeneration]);
        }else{
          assert.deepEqual(await r.call('/_state'),prior);
          const look=token=>r.call('/_wire',{token});
          const expires=async token=>(await r.call('/_state'))[0].find(row=>row.hash===digest(token))?.expires;
          if(i===1){
            await r.call('/_advance',{offset:year-thirty});
            assert.equal((await look(phone)).status,200);assert.equal(await expires(phone),base+year);
            await r.call('/_advance',{offset:year-thirty+0.125});
            await r.call('/_fault',{mode:'update'});
            assert.equal((await look(phone)).status,500);assert.equal(await expires(phone),base+year);
            const before=await r.call('/_state');
            assert.equal((await r.call('/_wire',{token:desktop,method:'PUT',path:'/v1/device',body:{name:'Recovered'}})).status,500);
            assert.deepEqual(await r.call('/_state'),before);
            await r.call('/_fault',{});
            const success=await look(phone);assert.equal(success.status,200);assert.equal(success.body.state.dataVersion,expectedGeneration);
            assert.equal(await expires(phone),base+year*2-thirty+0.125);
            assert.equal((await r.call('/_wire',{token:desktop,method:'PUT',path:'/v1/device',body:{name:'Recovered'}})).status,200);
            assert.equal(await expires(desktop),await expires(phone));
            observed.push(['renewed',await expires(phone),(await look(phone)).body.devices[0].name]);
          }else{
            await r.call('/_advance',{offset:year+1});
            assert.equal((await look(phone)).status,200);
            const ended=await r.call('/_wire',{token:desktop,method:'DELETE',path:'/v1/session'});
            assert.equal(ended.status,200);assert.equal(await expires(desktop),undefined);
            const after=await look(phone);assert.equal(after.body.devices.length,0);
            assert.equal((await r.call('/_wire',{token:desktop,method:'PUT',path:'/v1/device',body:{name:'old'}})).status,401);
            assert.equal((await r.call('/_wire',{token:phone,method:'DELETE',path:'/v1/account'})).status,200);
            assert.equal((await look(phone)).status,401);
            observed.push(['revoked',after.body.devices.length,after.body.state.dataVersion]);
          }
        }
        prior=await r.call('/_state');
      }finally{await r.mf.dispose();}
      assert.deepEqual(await readDisk(root),prior);
    }
    return observed;
  }finally{await rm(root,{recursive:true,force:true});}
}
const v='v2.1.41',p='0b0c9cd5',c='candidate',observations=[];
for(const sequence of [[v,v,v],[p,p,p],[c,c,c],[v,c,v],[p,c,p],[c,p,c]]){
  const results=await journey(sequence);
  if(observations.length)assert.deepEqual(results,observations[0].results);
  observations.push({sequence,results});
}
await writeFile(out,JSON.stringify(observations)+'\n');
