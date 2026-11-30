import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createRequire } from 'node:module';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const [deps, output, observer] = process.argv.slice(2);
if (!deps || !output) throw Error('Usage: node check-worker.mjs <Miniflare package directory> <output.json> [mac process-usage executable]');
const { Miniflare, convertV4MiniflareOptions } = createRequire(join(resolve(deps),'package.json'))('miniflare');
const repo = fileURLToPath(new URL('../../../',import.meta.url)), root=join(repo,'MobileRelay');
const git=(...args)=>execFileSync('git',args,{cwd:repo});
const hash=x=>createHash('sha256').update(JSON.stringify(x)).digest('hex');
const previous='a093cc7a282eded7c61dbdc200ec60331303e94c';
const date=/^compatibility_date = "([^"]+)"/m.exec(await readFile(join(root,'wrangler.toml'),'utf8'))[1];
const childPids=()=>execFileSync('ps',['-Ao','pid=,ppid=,comm='],{encoding:'utf8'}).split('\n')
  .map(s=>s.trim().split(/\s+/)).filter(([,ppid,...cmd])=>Number(ppid)===process.pid&&cmd.join(' ').endsWith('/workerd'))
  .map(([pid])=>Number(pid));
async function start(ref, persist) {
  const released=ref==='v2.1.41';
  const entry=released?'src/worker.mjs':'migration/worker.mjs';
  const fixture=`
    import {RelayObject} from './${entry}';
    export {default} from './${entry}';
    import {observations,profileSeed,profilePass,recovery} from './scenario.mjs';
    export class Fixture extends RelayObject {
      async fetch(request) {
        const url=new URL(request.url), path=url.pathname;
        if(path==='/probe')return Response.json(Boolean(this.relay.activityDelivery));
        if(path==='/run')return Response.json(await observations(this.relay,r=>super.fetch(r)));
        if(path==='/seed') {profileSeed(this.relay,url.searchParams.get('mode')); return Response.json(true);}
        if(path==='/pass')return Response.json(await profilePass(this.relay,r=>super.fetch(r)));
        if(path==='/recovery')return Response.json(await recovery(this.relay,url.searchParams.has('seed')));
        return super.fetch(request);
      }
    }`;
  const modules=[{path:join(root,'fixture.mjs'),type:'ESModule',contents:fixture}];
  for (const [file,url] of [['scenario.mjs','./scenario.mjs'],['starter-scenario.mjs','../relay-starter/scenario.mjs']])
    modules.push({path:join(root,file),type:'ESModule',contents:await readFile(new URL(url,import.meta.url),'utf8')});
  for (const dir of released?['src']:['src','migration']) {
    const files=ref?git('ls-tree','--name-only',ref+':MobileRelay/'+dir).toString().trim().split('\n'):await readdir(join(root,dir));
    for(const name of files) {
      const binary=name.endsWith('.wasm');
      if((!binary&&!name.endsWith('.mjs'))||['build.mjs','node-sql.mjs'].includes(name))continue;
      const path=join(root,dir,name), bytes=ref?git('show',ref+':MobileRelay/'+dir+'/'+name):await readFile(path);
      modules.push({path,type:binary?'CompiledWasm':'ESModule',contents:binary?bytes:bytes.toString()});
    }
  }
  const existing=observer?new Set(childPids()):new Set();
  let outbound=0;
  const mf=new Miniflare(convertV4MiniflareOptions({modules,modulesRoot:root,compatibilityDate:date,
    compatibilityFlags:['nodejs_compat'],host:'127.0.0.1',port:0,cf:false,
    ...(persist ? {resourcePersistencePath:persist} : {}),
    bindings:{CODERIM_RUST_PUSH_STARTER:'1',CODERIM_RUST_SNAPSHOT_READ:'1'},
    durableObjects:{RELAY:{className:'Fixture',useSQLite:true}},
    outboundService:()=>{outbound++;throw Error('Unexpected outbound request');}}));
  const call=async path=>{
    const response=await mf.dispatchFetch('https://relay.invalid/'+path), body=await response.text();
    assert.ok(response.ok,path+' '+response.status+' '+body.slice(0,180));
    return JSON.parse(body);
  };
  try {
    assert.equal(await call('probe'),ref===null);
    const pid=observer?childPids().find(id=>!existing.has(id)):undefined;
    if(observer)assert.ok(pid,'missing dedicated workerd process');
    return {call,pid,stop:async()=>{await mf.dispose();assert.equal(outbound,0);}};
  }catch(e){await mf.dispose();throw e;}
}
const data={};
const sides={};
try {
  for(const [name,ref] of [['release','v2.1.41'],['previous',previous],['candidate',null]]) {
    sides[name]=await start(ref);
    data[name]=await sides[name].call('run');
  }
  assert.deepEqual(data.candidate,data.previous,'shipping migration control and candidate differed');
  // Other migrations changed read costs for the public release. Keep those counters in the output.
  function observed(value) {
    return {cases:Object.fromEntries(Object.entries(value.cases).map(([k,{reads,writes,...row}])=>[k,row])),routes:value.routes,overlapping:value.overlapping};
  }
  assert.deepEqual(observed(data.candidate),observed(data.release),'published activity behavior differs');
  assert.deepEqual(data.candidate.routes.responses.map(r=>r[0]),[200,400,200]);
  assert.ok(data.candidate.routes.pushes.some(x=>x.payload.aps.event==='end'));
  assert.equal(data.candidate.cases.expired.pushes.length,0);
  assert.equal(data.candidate.cases.unchanged.pushes.length,0);
  assert.equal(data.candidate.cases['inflight-end-{"status":200}'].row.sentKey,undefined);
  assert.equal(data.candidate.cases['inflight-rotate-{"status":410}'].row.token,'synthetic-rotated');
  assert.ok(data.candidate.cases.dailyNotice.pushes[0].payload.aps.alert);
  assert.equal(data.candidate.cases.noticeAcknowledged.pushes[0].options.priority,5);
  assert.equal(data.candidate.cases.waitingAfterNotice.pushes[0].options.priority,10);
  assert.equal(data.candidate.cases.waitingAfterNotice.pushes[0].payload.aps.alert,undefined);
  assert.ok(data.candidate.overlapping.order.findIndex(([event,phone])=>event==='finish'&&phone==='synthetic-update-1')
    <data.candidate.overlapping.order.findIndex(([event,phone])=>event==='finish'&&phone==='synthetic-update-0'));
  data.result={cases:Object.keys(data.candidate.cases).length,observablesSha256:hash(observed(data.candidate)),
    persistedResponsesCostsSha256:hash(data.candidate),externalRequests:0};
  data.recovery=[];
  for (const [from,to] of [[previous,null],[null,previous],['v2.1.41',null]]) {
    const persist=await mkdtemp(join(tmpdir(),'coderim-delivery-recovery-'));
    try {
      const first=await start(from,persist);
      let saved;
      try {saved=await first.call('recovery?seed');} finally {await first.stop();}
      const resumed=await start(to,persist);
      let restored;
      try {restored=await resumed.call('recovery');} finally {await resumed.stop();}
      data.recovery.push({from,to,saved,restored});
      assert.equal(saved.due,60);assert.equal(restored.blocked,60);
      assert.equal(restored.events.length,1);assert.equal(restored.row.retryAfter,0);
    } finally {await rm(persist,{recursive:true,force:true});}
  }
  for(const row of data.recovery.slice(1)) {
    assert.deepEqual(row.saved,data.recovery[0].saved);assert.deepEqual(row.restored,data.recovery[0].restored);
  }
  if(observer) {
    const usage=pid=>JSON.parse(execFileSync(observer,[String(pid)],{encoding:'utf8'}));
    data.profile={};
    for(const mode of ['empty','unchanged','send','retry','end','http-register','idle']) {
      const samples={previous:[],candidate:[]};
      for(let round=0;round<7;round++) {
        for(const side of (round%2?['previous','candidate']:['candidate','previous'])) {
          const worker=sides[side];
          await worker.call('seed?mode='+mode);await worker.call('pass');
          const before=usage(worker.pid),start=performance.now(),counts=[];
          if(mode==='idle')await new Promise(resolve=>setTimeout(resolve,250));
          else for(let i=0;i<18;i++)counts.push(await worker.call('pass'));
          const wallMs=performance.now()-start, after=usage(worker.pid);
          samples[side].push({wallMs,cpuMs:after.cpu_ms-before.cpu_ms,footprintBytes:after.footprint_bytes,
            interruptWakeups:after.interrupt_wakeups-before.interrupt_wakeups,rows:counts});
        }
        assert.deepEqual(samples.previous[round].rows,samples.candidate[round].rows);
        if(mode==='http-register')assert.ok(samples.candidate[round].rows.every(r=>r[2]===200));
      }
      data.profile[mode]=samples;
    }
  }
} finally {
  await Promise.all(Object.values(sides).map(runtime=>runtime.stop()));
  await writeFile(output,JSON.stringify(data,null,2)+'\n');
}
console.log(JSON.stringify(data.result));
