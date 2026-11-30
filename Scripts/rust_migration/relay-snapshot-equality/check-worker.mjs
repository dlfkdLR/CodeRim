import assert from 'node:assert/strict';
import {mkdtemp, readdir, rm, writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {launch} from '../relay-session-access/runtime.mjs';
import {snapshot} from './data.mjs';

const [,output] = process.argv.slice(2);
if (!output) throw Error('Expected a Miniflare installation directory and an output JSON path');
const revisions=['v2.1.41','e6bd6191','candidate'];
const start=(ref,dir)=>launch(ref,dir,new URL('fixture.mjs',import.meta.url));
const sha=value=>createHash('sha256').update(JSON.stringify(value)).digest('hex');
const reverse=obj=>Object.fromEntries(Object.entries(obj).reverse());
const stored=(name,change)=>({name,change});
const restored=[
  stored('top order',s=>reverse(s)),
  stored('provider order',s=>{s.providers[7]=reverse(s.providers[7]);return s;}),
  stored('window order',s=>{s.providers[4].windows[1]=reverse(s.providers[4].windows[1]);return s;}),
  stored('session order',s=>{s.sessions[2]=reverse(s.sessions[2]);return s;}),
  stored('missing date',s=>{delete s.generatedAt;return s;}),
  stored('stored date ignored',s=>{s.generatedAt={old:true};return s;}),
  stored('missing optional',s=>{delete s.providers[3].windows[1].resetsAt;return s;}),
  stored('restored extra',s=>{s.sessions[4].unused='restored';return s;}),
  stored('string number',s=>{s.providers[5].todayTokens=String(s.providers[5].todayTokens);return s;}),
  stored('first state changed',s=>{s.providers[0].state='unavailable';return s;}),
  stored('late window changed',s=>{s.providers.at(-1).windows[1].name+='+';return s;}),
  stored('late title changed',s=>{s.sessions.at(-1).title+='+';return s;}),
  stored('null provider',s=>{s.providers[2]=null;return s;}),
  stored('null session',s=>{s.sessions[3]=null;return s;}),
  stored('previous empty',()=>null),
  stored('providers missing',s=>{delete s.providers;return s;}),
  stored('providers null',s=>({...s,providers:null})),
  stored('providers object',s=>({...s,providers:{length:0}})),
  stored('providers number',s=>({...s,providers:7})),
  stored('providers string',s=>({...s,providers:'old'})),
  stored('provider missing labels',s=>{s.providers[2]={};return s;}),
  stored('provider number',s=>{s.providers[3]=19;return s;}),
  stored('provider string',s=>{s.providers[3]='old';return s;}),
  stored('null after different count',s=>{s.providers.push(null);return s;}),
  stored('null after different field',s=>{s.providers[0].name='older';s.providers[5]=null;return s;}),
  stored('snapshot primitive',()=>true),
  stored('snapshot array',()=>[]),
];

const cases=[];
for(const n of [0,1,7,8,9,16,31,32,63,64,65,99,100]) {
  const body=snapshot(n,true);
  cases.push({name:'steady '+n,body,request:{body:{...body,generatedAt:body.generatedAt+0.25}}});
}
const base=snapshot(16,true),now=base.generatedAt;
for(const {name,change} of restored)
  cases.push({name,body:base,storedRaw:JSON.stringify(change(structuredClone(base))),request:{body:base}});
const lexical=JSON.stringify(base);
for(const [name,raw] of [
 ['duplicate member',lexical.replace('"id":"demo-0"','"id":"discarded","id":"demo-0"')],
 ['escaped ID',lexical.replace('"demo-0"','"demo-\\u0030"')],
 ['nonfinite to null',lexical.replace('"remainingPercent":null','"remainingPercent":1e500')],
 ['signed zero',lexical.replace('"remainingPercent":null','"remainingPercent":-0')],
 ['whitespace',JSON.stringify(base,null,2)],
]) cases.push({name,body:base,storedRaw:raw,request:{body:base}});
const reordered=reverse({...base,providers:base.providers.map(p=>reverse({...p,windows:p.windows.map(reverse)})),sessions:base.sessions.map(reverse)});
const extras={...base,localDetails:'synthetic hidden',providers:base.providers.map(p=>({...p,opaqueFixture:'synthetic only'}))};
const dirty=structuredClone(base);dirty.providers[0].name='  '+dirty.providers[0].name+'\u0007 ';
const omitted=structuredClone(base);delete omitted.providers[0].windows[0].remainingPercent;
for(const [name,body] of [['wire reordered',reordered],['wire discarded fields',extras],['wire trimmed',dirty],['wire omitted nullable',omitted],
 ['invalid time',{...base,generatedAt:now+121}],['invalid count',{...base,providers:Array(101).fill(base.providers[0])}],
 ['invalid role state',{...base,sessions:[{...base.sessions[0],phase:'shadow'}]}]])
 cases.push({name,body:base,request:{body}});
cases.push({name:'restore collision',body:base,conflict:true,request:{body:base}},
 {name:'first report',body:base,receivedAt:0,request:{body:base}},
 {name:'deadline change',body:base,window:1860,active:true,request:{body:base}},
 {name:'stale heartbeat',body:base,offset:700,active:true,request:{body:{...base,generatedAt:now+700}}});

function compact(row) {
  return {status:row.result.status,output:row.result.body,work:row.work,rowHash:sha(row.tables),deviceHash:sha(row.tables.devices),
    deviceSequence:JSON.parse(row.tables.devices[0].data).seq,alarm:row.alarm,deadlines:row.deadlines,notifications:row.notifications};
}
async function run(ref) {
 const r=await start(ref), results=[];
 try {
   for(const test of cases) {
     await r.call('/_seed',test);
     if(test.offset)await r.call('/_clock',{offset:test.offset});
     const before=await r.call('/_state');
     for(const [phase,q] of [['post',test.request],['again',test.request],['phone',{method:'GET'}]]) {
       const row=await r.call('/_report',q);
       if(test.name.startsWith('steady ')&&phase!=='phone') {
         assert.equal(row.result.status,200);assert.deepEqual(row.tables.devices,before.tables.devices);
       }
       results.push({name:test.name,phase,...compact(row)});
     }
   }
   await r.call('/_seed',{body:base});
   await r.call('/_fault',{enabled:true});
   const prior=await r.call('/_state');
   for(const [name,body,status] of [['fault-steady',base,200],['fault-changed',{...base,sessions:[]},500]]){
     const row=await r.call('/_report',{body});assert.equal(row.result.status,status);assert.deepEqual(row.tables.devices,prior.tables.devices);
     results.push({name,phase:'write',...compact(row)});
   }
   await r.call('/_fault',{enabled:false});
   const row=await r.call('/_report',{body:{...base,sessions:[]}});assert.equal(row.result.status,200);
   results.push({name:'retry',phase:'write',...compact(row)});
   return results;
 }finally{await r.mf.dispose();}
}

async function disk(dir){
 for(const f of await readdir(dir,{recursive:true})){
   if(!f.endsWith('.sqlite'))continue;
   const db=new DatabaseSync(join(dir,f),{readOnly:true});
   try{
     if(!db.prepare("SELECT 1 FROM sqlite_master WHERE name='devices'").get())continue;
     assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
     return JSON.stringify(db.prepare('SELECT * FROM devices ORDER BY rowid').all());
   }finally{db.close();}
 }throw Error('Missing SQLite file');
}
async function reopen(sequence){
 const dir=await mkdtemp(join(tmpdir(),'coderim-snapshot-equality-'));
 let retained,record=[];
 try{
   for(const [index,ref] of sequence.entries()){
     const r=await start(ref,dir);
     try{
       if(!index)await r.call('/_seed',{body:base});
       else assert.equal(JSON.stringify((await r.call('/_state')).tables.devices),retained);
       const snapshot=index===2?{...base,sessions:[]}:base;
       for(let step=0;step<2;step++){
         const row=await r.call('/_report',{body:{...snapshot,generatedAt:now+step+index}});assert.equal(row.result.status,200);
         record.push({hash:sha(row.tables.devices),seq:JSON.parse(row.tables.devices[0].data).seq});
       }
       retained=JSON.stringify((await r.call('/_state')).tables.devices);
     }finally{await r.mf.dispose();}
     assert.equal(await disk(dir),retained);
   }
   return record;
 }finally{await rm(dir,{recursive:true,force:true});}
}
const detailed={};
for(const ref of revisions)detailed[ref]=await run(ref);
const withoutWork=({work,...rest})=>rest;
const [published,previous,candidate]=revisions.map(r=>detailed[r]);
const repaired=new Set(['null provider','providers missing','providers null','providers object','providers number','providers string','null after different count','null after different field','snapshot primitive','snapshot array']);
const priorDifferences=[];
for(const [i,x] of candidate.entries()) {
  if(repaired.has(x.name)){
    assert.deepEqual(withoutWork(x),withoutWork(published[i]),x.name+'/'+x.phase);
    if(JSON.stringify(previous[i])!==JSON.stringify(x)) priorDifferences.push(x.name+'/'+x.phase);
  } else assert.deepEqual(x,previous[i],x.name+'/'+x.phase);
}
const differences=published.filter((x,i)=>JSON.stringify(withoutWork(x))!==JSON.stringify(withoutWork(candidate[i]))).map(x=>x.name+'/'+x.phase);
const sequences=[revisions,[...revisions].reverse(),['candidate','v2.1.41','candidate']];
const diskResults=[];for(const seq of sequences)diskResults.push(await reopen(seq));
assert.deepEqual(diskResults[0],diskResults[1]);assert.deepEqual(diskResults[1],diskResults[2]);
await writeFile(output,JSON.stringify({cases:cases.length,stepsPerRevision:candidate.length,publicDifferences:differences,priorDifferences,
  revisions:detailed,sequences,diskResults},null,2)+'\n');
console.log(JSON.stringify({cases:cases.length,stepsPerRevision:candidate.length,publicDifferences:differences,priorDifferences}));
