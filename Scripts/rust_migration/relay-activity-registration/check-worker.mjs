import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';

const [deps,output,observer]=process.argv.slice(2);
if(!deps||!output)throw Error('Expected Miniflare install directory and output JSON path');
const {Miniflare,convertV4MiniflareOptions}=createRequire(join(resolve(deps),'package.json'))('miniflare');
const repo=fileURLToPath(new URL('../../../',import.meta.url)),root=join(repo,'MobileRelay');
const git=(...args)=>execFileSync('git',args,{cwd:repo});
const sha=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
const previous='f6f31a7585f72f5c54f438cab966c36ae6ee30c3';
const body=(id='new',n='c')=>({activityID:id,pushToken:n.repeat(64)});
const epoch=1803000000, act='/v1/activities',resume=act+'/resume',start='/v1/push-to-start';
const pids=()=>execFileSync('ps',['-Ao','pid=,ppid=,comm='],{encoding:'utf8'}).trim().split('\n')
  .map(s=>s.trim().split(/\s+/)).filter(([,pid,...name])=>Number(pid)===process.pid&&name.join(' ').endsWith('/workerd')).map(([pid])=>Number(pid));
async function runtime(ref,dir) {
  const entry=ref==='v2.1.41'?'src/worker.mjs':'migration/worker.mjs';
  const fixture=(await readFile(new URL('fixture.mjs',import.meta.url),'utf8')).replaceAll('WORKER_ENTRY','./'+entry);
  const modules=[{type:'ESModule',path:join(root,'fixture.mjs'),contents:fixture}];
  for(const folder of ref==='v2.1.41'?['src']:['src','migration']) {
    const names=ref?git('ls-tree','--name-only',ref+':MobileRelay/'+folder).toString().trim().split('\n'):await readdir(join(root,folder));
    for(const name of names) {
      const wasm=name.endsWith('.wasm');
      if((!wasm&&!name.endsWith('.mjs'))||['node-sql.mjs','build.mjs'].includes(name))continue;
      const path=join(root,folder,name),data=ref?git('show',ref+':MobileRelay/'+folder+'/'+name):await readFile(path);
      modules.push({type:wasm?'CompiledWasm':'ESModule',path,contents:wasm?data:data.toString()});
    }
  }
  const before=observer?new Set(pids()):undefined;
  const mf=new Miniflare(convertV4MiniflareOptions({modules,modulesRoot:root,resourcePersistencePath:dir,
    compatibilityDate:'2026-09-01',compatibilityFlags:['nodejs_compat'],cf:false,host:'127.0.0.1',port:0,
    bindings:{CODERIM_RUST_SNAPSHOT_READ:'1',CODERIM_RUST_PUSH_STARTER:'1'},
    durableObjects:{RELAY:{className:'Fixture',useSQLite:true}},outboundService:()=>{throw Error('Unexpected outbound request');}}));
  async function call(path,data,method=data===undefined?'GET':'POST',phone='a') {
    const res=await mf.dispatchFetch('https://example.invalid'+path,{method,
      headers:{authorization:'Bearer fixture-'+phone,'content-type':'application/json'},body:data===undefined?undefined:JSON.stringify(data)});
    return {status:res.status,response:await res.json()};
  }
  await call('/_state');
  return {mf,call,pid:before?pids().find(n=>!before.has(n)):undefined};
}
const starter=(data,phone)=>({data,phone});
const row=(id,data,phone)=>({id,data,phone});
const others=[row('one',{}),row('two',{}),row('prior',{ending:true}),row('separate',{},'b')];
const future={manualUntil:epoch+3000,suppressed:false,token:'d'.repeat(64),startedAt:epoch-3,extension:1};
const cases=[
  ['manual and token handoff',{activities:others,starters:[starter(future)]},[
    [resume,{}],[act,body()],[act,body('new','f')],[start,{pushToken:'e'.repeat(64)}],[start,{pushToken:'e'.repeat(64)}],
    [act,undefined,'DELETE'],[act,body('new')],[resume,{}],[start,undefined,'DELETE']]],
  ['no push',{push:false,activities:others,starters:[starter(future)]},[
    [resume,{}],[act,{bad:true}],[start,{}],[act,undefined,'DELETE'],[start,undefined,'DELETE']]],
  ['constraints and isolation',{activities:others,starters:[starter(future),starter({token:'a'.repeat(64)},'b')]},[
    [act,{activityID:'!!!',pushToken:'a'.repeat(64)}],[act,{activityID:'ok',pushToken:'a'}],[start,{pushToken:'BAD'}],
    [act,body('current'),'POST','b'],[resume,{},'POST','b'],[act,undefined,'DELETE','b']]],
  ['late suppression',{},[[act,undefined,'DELETE'],[start,{pushToken:'a'.repeat(64)}],[act,body('current')],[resume,{}],[act,body('next')]]],
  ['re-registration while full',{activities:Array.from({length:16},(_,i)=>row(i?'a'+i:'current',{ending:i%3===1}))},
    [[act,body('new')],[act,body('a1')],[act,body('current')]]],
  ['missing created dates and legacy fields',{activities:[row('one',{createdAt:null}),row('two',{createdAt:'100'}),row('prior',{ending:'false'}),
    row('current',{manualUntil:'old',sentAt:null,sentKey:null})],starters:[starter({...future,manualUntil:String(epoch+12),startedAt:'12'})]},
    [[resume,{}],[act,body('current')],[start,{pushToken:'f'.repeat(64)}],[act,undefined,'DELETE']]],
  ['deadline reached',{activities:[row('current',{createdAt:epoch-28000,manualUntil:null})],starters:[starter({...future,manualUntil:epoch})]},
    [[act,body('current')],[resume,{}],[act,undefined,'DELETE']]],
  ['legacy booleans',{activities:[row('one',{ending:0}),row('two',{ending:[]})],starters:[starter({startedAt:null,manualUntil:0,suppressed:'yes'})]},
    [[start,{pushToken:'f'.repeat(64)}],[act,body()],[resume,{}],[act,undefined,'DELETE']]],
  ['malformed unrelated saved activity',{activities:[...others,{id:'bad',phone:'b',raw:'{' }],starters:[starter(future)]},
    [[act,body()],[resume,{}],[act,undefined,'DELETE']]],
  ['malformed unrelated saved starter',{activities:others,starters:[starter(future),{phone:'b',raw:'{' }]},
    [[act,undefined,'DELETE'],[resume,{}],[act,body()]]],
  ['null owned data',{activities:[{id:'one',raw:'null'}],starters:[starter(future)]},[[resume,{}],[act,body()],[act,undefined,'DELETE']]],
];
for(const [label,command,target] of [['initial starter',resume,'starter'],['resume second row',resume,'two'],
  ['stop initial starter','stop','starter'],['stop second ending','stop','two'],['register second ending',act,'two'],
  ['register selected row',act,'new'],['clear pending manual after registration',act,'starter'],['replace starter',start,'starter']]) {
  const args=command==='stop'?[act,undefined,'DELETE']:command===resume?[resume,{}]:command===start?[start,{pushToken:'a'.repeat(64)}]:[act,body()];
  cases.push(['SQL failure '+label,{activities:others,starters:[starter(future)]},[
    ['/_fault',{action:target==='starter'?'starter':'activity',target}],args,['/_fault',{action:'clear'}],args]]);
}
async function exercise(r) {
  const data={},costs={};
  for(const [name,seed,commands] of cases) {
    await r.call('/_seed',seed);
    for(const [path,body,method,phone] of commands) {
      const result=await r.call(path,body,method,phone);
      if(path==='/_fault'){assert.equal(result.status,200);continue;}
      const state=(await r.call('/_state')).response,cost=state.cost;
      delete state.cost;
      (data[name]??=[]).push({result,state});(costs[name]??=[]).push(cost);
    }
  }
  assert.equal(data['re-registration while full'][0].result.status,429);
  assert.equal(data['re-registration while full'][1].result.status,409);
  for(const [label,rs] of Object.entries(data).filter(([label])=>label.startsWith('SQL failure'))) {
    assert.equal(rs[0].result.status,500,label);assert.equal(rs[1].result.status,200,label);
    assert.equal(rs[0].state.queued,0,label);
  }
  for(const [label,phones] of [['same iPhone',['a','a']],['two iPhones',['a','b']]]) {
    await r.call('/_seed',{starters:[starter(future),starter(future,'b')]});
    const replies=await Promise.all(phones.map((phone,i)=>r.call(act,body('s'+i,i?'c':'b'),'POST',phone)));
    assert.ok(replies.every(x=>x.status===200));
    const state=(await r.call('/_state')).response;
    const visible=state.activities.filter(a=>!JSON.parse(a.data).ending);
    assert.equal(visible.length,phones[0]===phones[1]?1:2);
    assert.equal(state.queued,2);
    const cost=state.cost;delete state.cost;
    data['concurrent '+label]=[{result:{status:200,replies},state}];
    costs['concurrent '+label]=[cost];
  }
  return {data,costs};
}
async function disk(dir) {
  for(const file of await readdir(dir,{recursive:true})) {
    if(!file.endsWith('.sqlite'))continue;
    const db=new DatabaseSync(join(dir,file),{readOnly:true});
    try {
      if(!db.prepare("SELECT name FROM sqlite_master WHERE name='activities'").get())continue;
      assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
      return {activities:db.prepare('SELECT * FROM activities ORDER BY id').all().map(r=>({...r})),
        starters:db.prepare('SELECT * FROM starters ORDER BY session').all().map(r=>({...r}))};
    } finally {db.close();}
  }
  throw Error('Persisted registration database missing');
}
async function restart(versions) {
  const dir=await mkdtemp(join(tmpdir(),'coderim-registration-')),stages=[];let saved;
  try {
    for(const [i,ref] of versions.entries()) {
      const r=await runtime(ref,dir);
      try {
        if(i===0)await r.call('/_seed',{activities:[row('prior',{}),row('other',{},'b')]});
        else {const {activities,starters}=(await r.call('/_state')).response;assert.deepEqual({activities,starters},saved);}
        if(i===0) {
          await r.call(resume,{});await r.call(start,{pushToken:'a'.repeat(64)});
          await r.call(act,body('one'));await r.call(act,body('two','e'));
        } else if(i===1){
          await r.call(act,undefined,'DELETE');await r.call('/_clock',{offset:61,status:503});await r.call('/_flush',{});
        } else {
          await r.call('/_clock',{offset:360,status:200});await r.call(resume,{});await r.call(act,body('three'));
          await r.call('/_flush',{});
        }
        const {activities,starters,delivery,wakes}=(await r.call('/_state')).response;
        saved={activities,starters};stages.push({saved,delivery,wakes});
        if(i===0)assert.equal(activities.length,4);
        if(i===1)assert.equal(starters.some(s=>JSON.parse(s.data).suppressed),true);
      } finally {await r.mf.dispose();}
      assert.deepEqual(await disk(dir),saved);
    }
    return stages;
  } finally {await rm(dir,{recursive:true,force:true});}
}
async function burstMeasurements() {
  const result={},counter=pid=>JSON.parse(execFileSync(resolve(observer),[String(pid)],{encoding:'utf8'}));
  // Reverse process creation in the second block as well as reversing request order each round.
  for(let block=0;block<2;block++) {
    const runners={};
    for(const [key,ref] of (block?[['candidate',null],['previous',previous]]:[['previous',previous],['candidate',null]])) {
      runners[key]=await runtime(ref);
    }
    try {
      for(const mode of ['health','rotation','same']) {
        result[mode]??=[];
        for(let step=0;step<8;step++) {
          const pair={};
          for(const key of ((step+block)%2?['previous','candidate']:['candidate','previous'])) {
            const r=runners[key], count=96;
            await r.call('/_seed',{starters:[starter(future)],frozen:false,status:200});
            const meta=(await r.call('/_metrics')).response,begin=counter(r.pid),start=performance.now();
            const burst=await r.call('/_burst',{mode,count}),wallMs=performance.now()-start,end=counter(r.pid);
            assert.equal(burst.status,200);assert.equal(burst.response.length,count);
            assert.ok(burst.response.every(x=>x[0]===200));
            const final=(await r.call('/_metrics')).response;
            const state=(await r.call('/_state')).response;
            pair[key]={cpuUs:(end.cpu_ms-begin.cpu_ms)*1000/count,wallUs:wallMs*1000/count,
              reads:final.reads-meta.reads,writes:final.writes-meta.writes,body:sha([burst.response,state.activities,state.starters,state.delivery])};
          }
          for(const k of ['reads','writes','body'])assert.equal(pair.previous[k],pair.candidate[k]);
          if(step)result[mode].push(pair);
        }
      }
    } finally {await runners.previous.mf.dispose();await runners.candidate.mf.dispose();}
  }
  return result;
}
async function measure() {
  const runners={previous:await runtime(previous),candidate:await runtime(null)};
  const samples={};
  const counter=pid=>JSON.parse(execFileSync(resolve(observer),[String(pid)],{encoding:'utf8'}));
  const profileCases={
    starterSame:{seed:{starters:[starter(future)]}, command:()=>[start,{pushToken:future.token}]},
    starterRotation:{seed:{starters:[starter(future)]}, command:i=>[start,{pushToken:(i%2?'e':'a').repeat(64)}]},
    activityRotation:{seed:{activities:[row('current',{})]}, command:i=>[act,body('current',i%2?'a':'e')]},
    resumeOne:{seed:{activities:[row('current',{})]}, command:()=>[resume,{}]},
    resumeMany:{seed:{activities:Array.from({length:12},(_,i)=>row(String(i),{}))}, command:()=>[resume,{}]},
    noPush:{seed:{push:false},command:()=>[act,body()]},
    idle:{seed:{},command:null},
  };
  try {
    for(const [mode,{seed,command}] of Object.entries(profileCases)) {
      samples[mode]=[];
      for(let round=0;round<8;round++) {
        const pair={};
        for(const key of (round%2?['previous','candidate']:['candidate','previous'])) {
          const r=runners[key];
          await r.call('/_seed',{...seed,status:200,frozen:false});
          const before=(await r.call('/_metrics')).response,first=counter(r.pid);
          const start=performance.now(),responses=[];
          if(command) {
            for(let i=0;i<32;i++) {
              const response=await r.call(...command(i));assert.equal(response.status,200,mode);
              responses.push(response);
            }
          } else await new Promise(resolve=>setTimeout(resolve,750));
          const after=(await r.call('/_metrics')).response,wallMs=performance.now()-start,last=counter(r.pid);
          const observed=(await r.call('/_state')).response;
          pair[key]={requests:responses.length,cpuMs:last.cpu_ms-first.cpu_ms,wallMs,
            footprintBytes:last.footprint_bytes,reads:after.reads-before.reads,writes:after.writes-before.writes,
            observables:sha([responses,observed.activities,observed.starters,observed.delivery])};
        }
        for(const field of ['reads','writes','observables','requests'])assert.equal(pair.previous[field],pair.candidate[field],mode+'/'+field);
        if(round)samples[mode].push(pair);
      }
    }
  } finally {await runners.previous.mf.dispose();await runners.candidate.mf.dispose();}
  return samples;
}

if(observer) {
  await writeFile(output,JSON.stringify(await (process.argv[5]==='burst'?burstMeasurements():measure()),null,2)+'\n');
} else {
const report={cases:cases.length+2,operations:0,execution:{},restarts:{}};
let original,previousCosts;
for(const [key,ref] of [['published','v2.1.41'],['previous',previous],['candidate',null]]) {
  const r=await runtime(ref);
  try {
    const v=await exercise(r);
    if(original)assert.deepEqual(v.data,original);else original=v.data;
    if(key==='previous')previousCosts=v.costs;
    if(key==='candidate')assert.deepEqual(v.costs,previousCosts);
    if(key==='candidate')report.caseOutcomes=Object.fromEntries(Object.entries(v.data).map(([name,rs])=>[name,{statuses:rs.map(x=>x.result.status),savedAndEffectsSHA256:sha(rs)}]));
    report.operations=Object.values(v.data).reduce((n,v)=>n+v.length,0);
    report.execution[key]={observations:sha(v.data),rowCounts:sha(v.costs),
      reads:Object.values(v.costs).flat(2).reduce((n,v)=>n+v[0],0),
      writes:Object.values(v.costs).flat(2).reduce((n,v)=>n+v[1],0)};
  } finally {await r.mf.dispose();}
}
let restore;
for(const [name,versions] of Object.entries({public:['v2.1.41','v2.1.41','v2.1.41'],candidate:[null,null,null],upgrade:['v2.1.41',null,null],rollback:[null,previous,'v2.1.41']})){
 const frames=await restart(versions);if(restore)assert.deepEqual(frames,restore);else restore=frames;
 report.restarts[name]={statesSHA256:sha(frames),activityRows:frames.map(f=>f.saved.activities.length),
   starterRows:frames.map(f=>f.saved.starters.length),outboundMockCalls:frames.map(f=>f.delivery.length)};
}
await writeFile(output,JSON.stringify(report,null,2)+'\n');

}
