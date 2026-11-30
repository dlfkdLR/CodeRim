import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtemp,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {launch} from '../relay-session-access/runtime.mjs';
import {snapshot} from '../relay-snapshot-equality/data.mjs';

const epoch=1804000000, fixture=new URL('../relay-snapshot-equality/fixture.mjs',import.meta.url);
const refs=['v2.1.41','5700116f','candidate'];
const open=(ref,dir)=>launch(ref,dir,fixture);
const hash=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
const seed=snapshot(2,true);
const cases=[];
function add(name,mutate,expected=200,options={}){
 const b=structuredClone(seed);mutate(b);
 cases.push({name,wire:JSON.stringify(b),expected,...options});
}
add('ordinary changed',b=>{b.providers[0].name='Stored name';});
add('heartbeat',b=>{b.generatedAt+=1;});
for(const count of [0,1,16,32,64,100]){
 const full=snapshot(count,true);
 cases.push({name:'full-'+count,wire:JSON.stringify(full),expected:200});
}
for(const f of ['todayTokens','updatedAt','remainingPercent','resetsAt','since'])for(const v of [null,false,true,{},[],0,-1,0.125,100,100.00000001,4102444800,4102444800.125,Number.MAX_SAFE_INTEGER,2**53,'1']){
 add(f+'='+JSON.stringify(v),b=>{const p=b.providers[0];if(f==='since')b.sessions[0][f]=v;else if(f==='remainingPercent'||f==='resetsAt')p.windows[1][f]=v;else p[f]=v;});
}
for(const s of ['x'.repeat(31)+'🦋','x'.repeat(59)+'🦋','\ud800','\udfff','\u0000\u00ad\u200b\u200d\ufeff','  가나다\t👩‍💻 \u205f','ß\u0301','(사용 안 함)','a\u2028b']){
 add('text '+JSON.stringify(s),b=>{b.providers[0].name=s;b.providers[0].windows[0].name=s;b.sessions[0].title=s;});
}
for(const k of ['ready','partial','stale','loading','disabled','unavailable','needsAuth','accessDenied','unsupported','NEEDSAUTH','',null,3,{}]){
 const valid=typeof k==='string'&&['ready','partial','stale','loading','disabled','unavailable','needsAuth','accessDenied','unsupported'].includes(k);
 add('state '+JSON.stringify(k),b=>{b.providers[0].state=k;},valid?200:400);
 add('local state '+JSON.stringify(k),b=>{b.providers[0].localState=k;});
}
for(const gap of [-120.00005,-120,-119.99,119.99,120,120.00005])add('generated '+gap,b=>{b.generatedAt=epoch+gap;},Math.abs(gap)>120?400:200);
for(const invalid of ['','DUPLICATE','a'.repeat(49),'p_0','a b','👌',null]){
 add('ID '+String(invalid),b=>{b.providers[0].id=invalid;},400);
}
add('duplicate provider',b=>{b.providers[1].id=b.providers[0].id;},400);
add('unknown session provider',b=>{b.sessions[0].providerID='absent';},400);
add('unknown phase',b=>{b.sessions[0].phase='absent';},400);
add('large windows',b=>{b.providers[1].windows.push({});},400);
add('null windows',b=>{b.providers[1].windows=[null];},500);
add('null/session',b=>{b.sessions=[null];},500);
add('null/provider',b=>{b.providers=[null];},500);
add('bad provider and session',b=>{b.providers[0].windows=[null];b.sessions=2;},500);
add('bad time and provider',b=>{b.generatedAt=0;b.providers[0]=null;},400);
add('extra suppressed at all levels',b=>{for(const x of [b,b.providers[0],b.providers[0].windows[1],b.sessions[0]])x.extra='ignored-private-value';});
add('transaction refusal then same input retry',b=>{b.providers[0].localState='stale';},500,{fault:true});
const compare={};
for(const ref of refs){
 const r=await open(ref);const res=[];
 try{
  for(const s of cases){
   await r.call('/_seed',{body:seed});
   if(s.fault)await r.call('/_fault',{enabled:true});
   const before=(await r.call('/_state')).tables;
   for(let pass=0;pass<2;pass++){
    if(s.fault&&pass===1)await r.call('/_fault',{enabled:false});
    const output=await r.call('/_report',{wire:s.wire});
    assert.equal(output.result.status,s.fault&&pass===1?200:s.expected,s.name+' '+ref);
    assert(!JSON.stringify(output.tables).includes('ignored-private-value'));
    if(output.result.status!==200)assert.deepEqual(output.tables.devices,before.devices);
    const names=['devices','users','sessions','activities','views','pairs','starters'];
    res.push({name:s.name,pass,reply:output.result,rows:hash(names.map(n=>output.tables[n])),alarm:output.alarm,pushes:output.notifications,deadlines:output.deadlines});
   }
  }
 }finally{await r.mf.dispose();}
 compare[ref]=res;
}
assert.deepEqual(compare.candidate,compare['5700116f']);assert.deepEqual(compare.candidate,compare['v2.1.41']);
const restarts=[];
for(const order of [refs,[...refs].reverse()]){
 const dir=await mkdtemp(join(tmpdir(),'coderim-sanitized-report-'));
 let expected;
 try{
  for(const [i,rev] of order.entries()){
   const r=await open(rev,dir);
   try{
    if(i===0)await r.call('/_seed',{body:seed});
    else assert.deepEqual((await r.call('/_state')).tables.devices,expected);
    const b=structuredClone(seed);b.providers[1].name=i+'🧭'.repeat(22);b.providers[1].todayTokens=i?2**53:i;b.sessions[0].extra='ignored-private-value';
    const report=await r.call('/_report',{body:b});assert.equal(report.result.status,200);expected=report.tables.devices;
    assert(!JSON.stringify(expected).includes('ignored-private-value'));restarts.push({rev,step:i,rows:hash(expected)});
   }finally{await r.mf.dispose();}
  }
 }finally{await rm(dir,{recursive:true,force:true});}
}
assert.deepEqual(restarts.slice(0,3).map(x=>x.rows),restarts.slice(3).map(x=>x.rows));
const result={cases:cases.length,postsPerVersion:compare.candidate.length,releaseDigest:hash(compare['v2.1.41']),previousDigest:hash(compare['5700116f']),candidateDigest:hash(compare.candidate),restarts};
await writeFile(process.argv[3],JSON.stringify(result)+'\n');console.log(result);
