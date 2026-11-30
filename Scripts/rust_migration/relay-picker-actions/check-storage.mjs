// Start distinct local workerd processes on one durable SQLite file and exercise /v1/view.
// Pass the path of a disposable install that provides Miniflare 4 and workerd.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtemp, readdir, readFile, rm, stat } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../MobileRelay/', import.meta.url));
const { Miniflare, convertV4MiniflareOptions } = createRequire(join(resolve(process.argv[2]),'package.json'))('miniflare');
const now = 1803000000;
const sha = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');
const provider = i => ({ id:'s-'+i,name:['도구 9','도구 10','e\u0301','É'][i%4],state:'ready',updatedAt:now,windows:[] });
const device = { id:'desktop',name:'Fixture',platform:'macOS',receivedAt:now,seq:1,
  snapshot:{schemaVersion:1,generatedAt:now,providers:Array.from({length:34},(_,i)=>provider(i)),
    sessions:[{providerID:'s-3',phase:'working',title:'fixture',since:now}] } };
async function runtime(side, dir) {
  const ref = {published:'v2.1.41',previous:'2fb22176f848cfb6e069038bc3f82a5c3b438516'}[side];
  const entry=side==='published'?'src/worker.mjs':'migration/worker.mjs';
  const fixture=`
    import {RelayObject} from './${entry}';
    import {digest} from './src/crypto.mjs';
    export {default} from './${entry}';
    export class Fixture extends RelayObject {
      async fetch(req) {
        const {relay}=this,db=relay.store,path=new URL(req.url).pathname;
        relay.now=()=>${now};relay.budget.now=relay.now;relay.schedule=()=>{};
        if(path==='/_seed') {
          const device=await req.json();
          for (const [name,role] of [['phone','mobile'],['desktop','desktop']]) {
            db.run('INSERT INTO sessions VALUES (?,?,?,?)',digest(name),'owner',role,${now}+864000);
          }
          device.session=digest('desktop');db.saveDevice('owner',device);return Response.json(true);
        }
        if(path==='/_view') {
          if(req.method==='POST') {db.saveView(digest('phone'),await req.json());relay.rateLimits.clear();}
          await relay.settle();return Response.json(db.view(digest('phone')));
        }
        return super.fetch(req);
      }
    }`;
  const git=(...args)=>execFileSync('git',args,{cwd:resolve(root,'..')});
  const modules=[{type:'ESModule',path:join(root,'probe.mjs'),contents:fixture}];
  for(const folder of side==='published'?['src']:['src','migration']) {
    const names=ref?git('ls-tree','--name-only',ref+':MobileRelay/'+folder).toString().trim().split('\n'):await readdir(join(root,folder));
    for(const name of names) {
      const wasm=name.endsWith('.wasm');
      if((!wasm&&!name.endsWith('.mjs'))||['node-sql.mjs','build.mjs'].includes(name))continue;
      const path=join(root,folder,name);
      const data=ref?git('show',ref+':MobileRelay/'+folder+'/'+name):await readFile(path);
      modules.push({type:wasm?'CompiledWasm':'ESModule',path,contents:wasm?data:data.toString()});
    }
  }
  let outbound=0;
  const mf=new Miniflare(convertV4MiniflareOptions({modules,modulesRoot:root,resourcePersistencePath:dir,
    compatibilityDate:'2026-09-01',compatibilityFlags:['nodejs_compat'],cf:false,host:'127.0.0.1',port:0,
    bindings:{CODERIM_RUST_SNAPSHOT_READ:'1',CODERIM_RUST_PUSH_STARTER:'1'},
    durableObjects:{RELAY:{className:'Fixture',useSQLite:true}},outboundService:()=>{outbound++;throw Error('Unexpected outbound request');}}));
  return {mf,async call(path,body) {
    const res=await mf.dispatchFetch('https://example.invalid'+path,{method:body===undefined?'GET':'POST',
      headers:{authorization:'Bearer phone','content-type':'application/json'},body:body===undefined?undefined:JSON.stringify(body)});
    assert.equal(outbound,0);return [res.status,await res.json()];
  }};
}
async function diskView(dir) {
  for(const file of await readdir(dir,{recursive:true})) {
    if(!file.endsWith('.sqlite'))continue;
    const path=join(dir,file),db=new DatabaseSync(path,{readOnly:true});
    try {
      if(!db.prepare("SELECT name FROM sqlite_master WHERE name='views'").get())continue;
      assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check,'ok');
      return {view:JSON.parse(db.prepare('SELECT data FROM views').get().data),bytes:(await stat(path)).size};
    } finally {db.close();}
  }
  throw Error('Expected a persisted views table');
}
async function cycle(sides) {
  const dir=await mkdtemp(join(tmpdir(),'coderim-picker-restart-')),frames=[],files=[];
  let last;
  try {
    for(const [n,side] of sides.entries()) {
      const {mf,call}=await runtime(side,dir);
      try {
        if(n===0)assert.deepEqual(await call('/_seed',device),[200,true]);
        else assert.deepEqual((await call('/_view'))[1],last);
        async function tap(axis,extra={},direction=1) {
          const before=(await call('/_view'))[1];
          const result=await call('/v1/view',{axis,expectedRevision:before.revision??0,direction,...extra});
          const after=(await call('/_view'))[1];
          if(result[0]!==200)assert.deepEqual(after,before);
          frames.push({result,after});return result;
        }
        if(n===0) {
          await tap('provider-picker',{pickerVersion:2});await tap('provider-pin');await tap('provider-all');
          await tap('provider-group',{groupID:'0'});await tap('provider-group',{groupID:'0.1'});
          await tap('provider-group',{groupID:'wrong'});await tap('provider-back',{expectedRevision:0});
        } else if(n===1) {
          await tap('provider-back');await tap('provider-back');await tap('provider-back');
          await tap('provider-pin');await tap('provider-picker',{pickerVersion:2});await tap('provider-page');
          for(const pins of [['s-1','s-2','s-3','missing'],['s-0','s-0','s-4','missing'],null]) {
            const old={deviceID:'desktop',providerID:'s-0',pickerVersion:2,pickerOpen:true,pickerMode:'quick',
              providerHistory:{desktop:{pinned:pins,recent:['s-3']}},revision:10};
            await call('/_view',old);await tap('provider-pin');
          }
          await call('/_view',{deviceID:'desktop',providerID:'s-9',pickerOpen:true,pickerPage:9,revision:4});
          await tap('provider-page',{},-1);
        } else {
          await tap('provider-page');await tap('provider-all');await tap('provider-picker',{pickerVersion:2});
          await tap('provider-picker',{pickerVersion:2});
          const before=(await call('/_view'))[1],cmd={axis:'provider-pin',direction:1,expectedRevision:before.revision};
          const replies=await Promise.all([call('/v1/view',cmd),call('/v1/view',cmd)]);
          assert.deepEqual(replies[0],replies[1]);frames.push({concurrent:replies[0],view:(await call('/_view'))[1]});
        }
        last=(await call('/_view'))[1];assert.ok(last.revision>0);
      } finally {await mf.dispose();}
      const disk=await diskView(dir);assert.deepEqual(disk.view,last);files.push({revision:last.revision,bytes:disk.bytes,viewSHA256:sha(last)});
    }
    return {frames,files};
  } finally {await rm(dir,{recursive:true,force:true});}
}
const result={},sequences={published:['published','published','published'],previous:['previous','previous','previous'],
  candidate:['candidate','candidate','candidate'],upgrade:['published','candidate','candidate'],rollback:['candidate','previous','published']};
let expected;
for(const [key,sides] of Object.entries(sequences)) {
  const v=await cycle(sides);
  if(expected)assert.deepEqual(v.frames,expected);else expected=v.frames;
  result[key]={sides,frames:v.frames.length,digest:sha(v.frames),files:v.files};
}
console.log(JSON.stringify(result));
