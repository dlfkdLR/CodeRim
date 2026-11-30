import assert from 'node:assert/strict';
import {mkdtemp,readdir,rm,writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {launch} from '../relay-session-access/runtime.mjs';

const [,output]=process.argv.slice(2);
if(!output)throw Error('Expected local Miniflare directory and output JSON path');
const epoch=1810000000, future=epoch+30, revisions=['v2.1.41','22895f0c','candidate'];
const openWorker=(revision,dir)=>launch(revision,dir,new URL('fixture.mjs',import.meta.url));
const fingerprint=value=>createHash('sha256').update(JSON.stringify(value)).digest('hex');
const base={sessions:[['phone',future,'mobile'],['used',future],['unused',future],['exp',epoch],['bad',epoch,'desktop','fail'],['other',future,'desktop','induced']],
  devices:[['used',{receivedAt:4,seq:7}],['unused',{receivedAt:0,seq:13}],['exp',{receivedAt:9,seq:15}],['bad',{receivedAt:3,seq:19},'fail'],['orphan',{receivedAt:6,seq:20}]],
  pairs:[['unclaimed',epoch,null],['established',epoch,'u','used'],['never-used',epoch,'u','unused'],['duplicate',epoch,'u','unused'],['next',future,null]],limits:[['now',epoch],['later',future]]};
const cases=[['empty',{}],['expired and retained',base],['indexed history',{...base,index:true}],['DDL induced expiries',{...base,trigger:true}],
 ['atomic failure then retry',{...base,fault:true}],['bad owned pair',{...base,pairs:[...base.pairs,['bad',epoch,'u',null,'{']]}],
 ['unclaimed unreadable',{...base,pairs:[['bad',epoch,null,null,'{']]}],
 ['expired null manifest',{...base,devices:[['unused','null']]}],['expired bad manifest',{...base,devices:[['unused','{']]}],
 ['invalid owner record after partial progress',{...base,users:[['u','{']]}],
 ['future text',{sessions:[['desk','restored']],pairs:[['later','old-text',null]],limits:[['limit','text']]}],
 ['mixed blob',{sessions:[['desk',{blob:[2,7,255]}]],pairs:[['late',{blob:[4,3]},null]]}],
 ['stale unset receipts',{...base,devices:[['unused',{seq:"007"}],['used',{receivedAt:"0",seq:"z"}]]}],
 ['missing referred row',{...base,pairs:[['missing',epoch,'u','unlinked'],['no-session',epoch,'u',null]]}],
 ['orphan reverse floor',{devices:[['one',{seq:43}],['two',{seq:19}],['three',{seq:70}]]}],
 ['reported conflict at expiry',{...base,devices:[['used',{id:'restored-other',receivedAt:8,seq:19}],['unused',{receivedAt:0,seq:3}]]}]];
for(const n of [0,1,32,256,1000])for(const backlog of [false,true])
 cases.push(['load '+n+' backlog '+backlog,{count:n,backlog}]);
for(const seq of [0,-1,null,2,4,3.5,'4','20',[],{v:4}])for(const receipt of [0,1,false,'0'])
 cases.push(['floor '+JSON.stringify(seq)+' receipt '+JSON.stringify(receipt),{
   sessions:[['u',future]],devices:[['u',{receivedAt:receipt,seq}]],pairs:[['expiry',epoch,'u','u']]}]);

async function run(ref,report){
 const r=await openWorker(ref),result=[];
 try{
  for(const [name,input] of cases){
   await r.call('/_seed',input);
   for(const command of [{action:'next'},{action:'alarm'},{action:'next'},{action:'http',path:'/health'},{action:'recover'},{action:'alarm'},{action:'next'}]){
    if(command.action==='recover'){await r.call('/_unfault');await r.call('/_time',{at:future});continue;}
    const x=await r.call('/_run',command),state=await r.call('/_state');
    result.push({name,action:command.action,reply:x.response,alarm:x.alarm,pushes:x.pushes,rows:fingerprint(state.tables),cost:x.counts});
   }
  }
  for(const kind of ['accounts','pairing/start'])for(const n of [0,1,256,1000]){
   await r.call('/_seed',{count:n});
   const x=await r.call('/_run',{action:'http',method:'POST',path:'/v1/'+kind,body:{name:'Synthetic Mac',platform:'macOS'}});
   assert.equal(x.response.status,200);report.push({kind,n,reply:x.response,cost:x.counts,alarm:x.alarm});
  }
 }finally{await r.mf.dispose();}return result;
}
async function fileRows(dir){
 for(const name of await readdir(dir,{recursive:true})){
  if(!name.endsWith('.sqlite'))continue;
  const db=new DatabaseSync(join(dir,name),{readOnly:true});
  try{
   if(!db.prepare("SELECT 1 FROM sqlite_master WHERE name='sessions'").get())continue;
   assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
   const tables={};
   for(const t of ['pairs','limits','sessions','devices','users','views','starters','activities'])
    tables[t]=db.prepare('SELECT * FROM '+t+' ORDER BY rowid').all();
   return tables;
  }finally{db.close();}
 }throw Error('SQLite history absent');
}
async function reopen(order){
 const dir=await mkdtemp(join(tmpdir(),'coderim-expiry-')),states=[];let prior;
 try{
  for(const [i,ref] of order.entries()){
   const r=await openWorker(ref,dir);
   try{
    if(!i)await r.call('/_seed',{...base,fault:true});
    else {assert.equal(fingerprint((await r.call('/_state')).tables),prior);await r.call('/_unfault');}
    if(i===2)await r.call('/_time',{at:future+10});
    const x=await r.call('/_run',{action:'alarm'}),state=await r.call('/_state');
    prior=fingerprint(state.tables);states.push({reply:x.response,alarm:x.alarm,rows:prior});
   }finally{await r.mf.dispose();}
   assert.equal(fingerprint(await fileRows(dir)),prior);
  }
 }finally{await rm(dir,{recursive:true,force:true});}return states;
}
const comparisons={},enrollment={};
for(const ref of revisions){enrollment[ref]=[];comparisons[ref]=await run(ref,enrollment[ref]);}
const effects=({cost,...rest})=>rest;
const unaffected=row=>row.name!=='reported conflict at expiry';
assert.deepEqual(comparisons.candidate.filter(unaffected).map(effects),comparisons['22895f0c'].filter(unaffected).map(effects));
assert.deepEqual(enrollment.candidate.map(effects),enrollment['22895f0c'].map(effects));
const publishedDifferences=comparisons['v2.1.41'].flatMap((x,i)=>JSON.stringify(effects(x))===JSON.stringify(effects(comparisons.candidate[i]))?[]:[[x.name,x.action]]);
assert(publishedDifferences.every(([name])=>name==='reported conflict at expiry'));
assert(publishedDifferences.length>0);
const sequences=[revisions,[...revisions].reverse(),['candidate','candidate','candidate']];
const restarts=[];for(const seq of sequences)restarts.push(await reopen(seq));
assert.deepEqual(restarts[0],restarts[1]);assert.deepEqual(restarts[1],restarts[2]);
await writeFile(output,JSON.stringify({cases:cases.length,comparisons,enrollment,publishedDifferences,sequences,restarts})+'\n');
console.log(JSON.stringify({cases:cases.length,actions:comparisons.candidate.length,publishedDifferences}));
