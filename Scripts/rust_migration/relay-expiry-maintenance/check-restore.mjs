import assert from 'node:assert/strict';
import {mkdtemp,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {launch} from '../relay-session-access/runtime.mjs';

const epoch=1810000000,year=365*86400;
const source=new URL('fixture.mjs',import.meta.url);
const digest=x=>createHash('sha256').update(x).digest('hex');
const rawHash=x=>digest(JSON.stringify(x));
const sum=[];
for(const rev of ['v2.1.41','22895f0c','candidate']){
 for(const mode of ['offer','session','orphan'])for(const field of ['id','session'])for(const cleanup of ['device','account']){
  const disk=await mkdtemp(join(tmpdir(),'coderim-owned-expiry-'));
  const mobile='phone',name='conflict',sibling='sibling';
  const http=(r,method,path,id,body,bearer)=>r.call('/_run',{action:'http',method,path,id,body,bearer,keepSyntheticIDs:true});
  const state=async r=>(await r.call('/_state')).tables;
  const at=(rows,key)=>rows.devices.find(d=>d.id==='d-'+key);
  const users=[['u',{preferences:{providerIDs:[]},dataFloor:11}],['other',{preferences:{providerIDs:[]},dataFloor:40}]];
  const session=[[mobile,epoch+year,'mobile'],[sibling,epoch+year,'desktop','other']];
  if(mode!=='orphan')session.push([name,epoch+(mode==='session'?0:year),'desktop']);
  const devices=[[name,{[field]:'restored-alternate',receivedAt:0,seq:918,snapshot:{schemaVersion:1,providers:[],sessions:[{title:'owned-history'}]}}],[sibling,{seq:88,receivedAt:epoch},'other']];
  let r,original,other,before,after,post,removed,ownerAfter;
  try{
   r=await launch(rev,disk,source);
   await r.call('/_seed',{users,sessions:session,devices,pairs:mode==='offer'?[['expired',epoch,'u',name]]:[]});
   before=await state(r);original=at(before,name);other=at(before,sibling);
   const next=await r.call('/_run',{action:'alarm'});assert.equal(next.response.ok,true);
   after=await state(r);assert.deepEqual(at(after,sibling),other);
   if(rev==='candidate'){
    assert.deepEqual(at(after,name),original);assert.deepEqual(after.users,before.users);
    assert.equal(after.sessions.length,mode==='offer'?3:2);
    assert.equal(after.pairs.length,0);
    assert.equal((await r.call('/_run',{action:'next'})).response.value,String(epoch+year));
    if(mode==='offer')assert.deepEqual((await http(r,'PUT','/v1/device',name,{name:'Must re-pair'})).response,{status:401,body:{error:'pairing_required'}});
   }else assert.equal(at(after,name),undefined);
   await r.mf.dispose();r=await launch(rev,disk,source);
   assert.deepEqual((await state(r)).devices,after.devices);
   const tick=await r.call('/_run',{action:'alarm'});assert.equal(tick.response.ok,true);
   const offer=(await http(r,'POST','/v1/pairing/start',null,{name:'New computer',platform:'macOS'})).response;
   assert.equal(offer.status,200);
   const pair={id:offer.body.id,secret:offer.body.secret};
   const claim=(await http(r,'POST','/v1/pairing/claim',mobile,pair)).response;assert.equal(claim.status,200);
   const issued=(await http(r,'POST','/v1/pairing/poll',null,pair)).response;assert.equal(issued.status,200);
   const report=(await http(r,'PUT','/v1/device',null,{name:'New verified computer'},issued.body.token)).response;assert.equal(report.status,200);
   post=await state(r);assert.deepEqual(at(post,sibling),other);
   if(rev==='candidate')assert.deepEqual(at(post,name),original);
   const path=cleanup==='account'?'/v1/account':'/v1/devices/d-'+name;
   const deletion=(await http(r,'DELETE',path,mobile)).response;
   assert.equal(deletion.status,cleanup==='device'&&rev!=='candidate'?404:200);
   removed=await state(r);ownerAfter=removed.users.find(row=>row.id==='u');assert.equal(at(removed,name),undefined);assert.deepEqual(at(removed,sibling),other);
   if(cleanup==='account'){assert.equal(ownerAfter,undefined);assert(!removed.devices.some(row=>row.owner==='u'));}
   assert.deepEqual(removed.users.find(x=>x.id==='other'),before.users.find(x=>x.id==='other'));
   sum.push({rev,mode,field,cleanup,seed:rawHash(original),after:at(after,name)?rawHash(at(after,name)):null,restarted:at(post,name)?rawHash(at(post,name)):null,sourceFloor:11,alarmFloor:JSON.parse(after.users.find(x=>x.id==='u').data).dataFloor,explicit:deletion.status});
  }finally{await r?.mf.dispose();await rm(disk,{recursive:true,force:true});}
 }
}
await writeFile(process.argv[3],JSON.stringify(sum)+'\n');
console.log(JSON.stringify({cases:sum.length,restarts:sum.length,oldRemoved:sum.filter(x=>x.after===null).length,preserved:sum.filter(x=>x.restarted===x.seed).length}));
