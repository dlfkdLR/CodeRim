// Exercise the configured Worker and its SQLite Durable Object with disposable paired devices.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile, readdir } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../MobileRelay/', import.meta.url));
const released = 'v2.1.41';
const { Miniflare, convertV4MiniflareOptions } = createRequire(join(resolve(process.argv[2]), 'package.json'))('miniflare');
const config = await readFile(join(root, 'wrangler.toml'), 'utf8');
const configured = /^main = "([^"]+)"$/m.exec(config)[1];
const compatibilityDate = /^compatibility_date = "([^"]+)"$/m.exec(config)[1];
const bindings = Object.fromEntries([...config.matchAll(/^(CODERIM_RUST_[A-Z_]+) = "([^"]+)"$/gm)]
  .map(([, name, value]) => [name, value]));
const now = 1_802_000_000;
const git = (...args) => execFileSync('git',args,{cwd:resolve(root,'..')});
const digest = value => createHash('sha256').update(JSON.stringify(value)).digest('hex');

async function runtime(side, profile = false) {
  const legacy = side === 'released';
  const entry = legacy ? 'src/worker.mjs' : configured;
  const fixture = `
    import { RelayObject } from './${entry}';
    import { digest } from './src/crypto.mjs';
    export { default } from './${entry}';
    export class Fixture extends RelayObject {
      async fetch(request) {
        const relay = this.relay, store = relay.store, path = new URL(request.url).pathname;
        if (path === '/fixture/initialize') {
          relay.now = () => ${now};
          relay.budget.now = relay.now;
          relay.schedule = () => {};
          if (${side === 'before'}) relay.catalogRange = undefined;
          for (const [name,role] of [['phone','mobile'],['mac','desktop'],['pc','desktop']]) {
            const session = digest(name);
            store.run('INSERT INTO sessions VALUES (?,?,?,?)',session,'fixture-owner',role,relay.now()+365*86400);
            if (role === 'desktop') store.saveDevice('fixture-owner', { id:name, session, name,
              platform:name === 'mac' ? 'macOS' : 'windows', snapshot:null, receivedAt:0 });
          }
          return Response.json({rust: typeof relay.catalogRange === 'function'});
        }
        if (path === '/fixture/profile') {
          relay.rateLimits.clear();
          const grouped = new URL(request.url).searchParams.get('mode') === 'group';
          store.saveView(digest('phone'),{deviceID:'mac',providerID:'p-0',pickerVersion:2,
            pickerOpen:grouped,pickerMode:grouped?'all':'quick',pickerPath:[],revision:5});
          return Response.json(true);
        }
        if (path === '/fixture/rows') {
          await relay.settle();
          return Response.json({writes:store.writes,reads:store.reads,view:store.view(digest('phone'))});
        }
        return super.fetch(request);
      }
    }`;
  const modules = [{type:'ESModule', path:join(root,'fixture.mjs'), contents:fixture}];
  for (const dir of legacy ? ['src'] : ['src','migration']) {
    const names = legacy ? git('ls-tree','--name-only',released+':MobileRelay/'+dir).toString().trim().split('\n') : await readdir(join(root,dir));
    for (const name of names) {
      const wasm = name.endsWith('.wasm');
      if ((!wasm && !name.endsWith('.mjs')) || ['build.mjs','node-sql.mjs'].includes(name)) continue;
      const file = dir+'/'+name;
      const bytes = legacy ? git('show',released+':MobileRelay/'+file) : await readFile(join(root,file));
      modules.push({path:join(root,file),type:wasm?'CompiledWasm':'ESModule',contents:wasm?bytes:bytes.toString()});
    }
  }
  let outbound = 0;
  const children = () => execFileSync('ps',['-Ao','pid=,ppid=,comm='],{encoding:'utf8'}).trim().split('\n')
    .map(line=>line.trim().split(/\s+/)).filter(([,ppid,...name])=>Number(ppid)===process.pid && name.join(' ').endsWith('/workerd'))
    .map(([pid])=>Number(pid));
  const previousChildren = profile && new Set(children());
  const mf = new Miniflare(convertV4MiniflareOptions({modules,modulesRoot:root,compatibilityDate,
    compatibilityFlags:['nodejs_compat'],bindings,cf:false,host:'127.0.0.1',port:0,
    durableObjects:{RELAY:{className:'Fixture',useSQLite:true}},
    outboundService:()=>{outbound++; throw Error('Unexpected outbound request');}}));
  async function call(path,token,body) {
    const result = await mf.dispatchFetch('https://relay.invalid'+path,{method:body===undefined?'GET':'POST',
      headers:{'content-type':'application/json',...(token?{authorization:'Bearer '+token}:{})},
      ...(body===undefined?{}:{body:JSON.stringify(body)})});
    return {status:result.status,body:await result.json()};
  }
  try {
    assert.deepEqual(await call('/fixture/initialize'),{status:200,body:{rust:side==='candidate'}});
    const frames=[], changes=[];
    let revision = 0, state;
    async function observe(path,token,body,status=200) {
      const before = (await call('/fixture/rows')).body;
      const result = await call(path,token,body);
      const after = (await call('/fixture/rows')).body;
      assert.equal(result.status,status,path+' '+JSON.stringify(result.body.error));
      changes.push([after.reads-before.reads,after.writes-before.writes]);
      frames.push({result,view:after.view});
      if (result.body.state) { state=result.body.state; revision=state.viewRevision; }
    }
    const names=['서비스 10','E','e\u0301','É','service 11','service 2','服务','Same','Same'];
    async function post(computer,n) {
      const providers=Array.from({length:n},(_,i)=>({id:'p-'+i, name:names[i%names.length],state:'ready',windows:[],updatedAt:now}));
      const sessions=providers.slice(0,32).map((p,i)=>({providerID:p.id,phase:i%3?'working':'waiting',since:now-i,title:'Fixture'}));
      await observe('/v1/snapshot',computer,{schemaVersion:1, generatedAt:now, providers, sessions});
    }
    const nav = (axis,extra={},status=200)=>observe('/v1/view','phone',{axis,direction:1,expectedRevision:revision,...extra},status);
    if (profile) {
      const pids = children().filter(pid=>!previousChildren.has(pid));
      assert.equal(pids.length,1);
      return {mf, call, post, pid:pids[0]};
    }
    await post('mac',100); await post('pc',1);
    await observe('/v1/snapshot','phone');
    await nav('provider-picker',{pickerVersion:2}); await nav('provider-pin'); await nav('provider-all');
    assert.equal(state.providerPicker.groups.reduce((total,g)=>total+g.count,0),100);
    for (const group of [...state.providerPicker.groups]) {
      await nav('provider-group',{groupID:group.id});
      await nav('provider-back');
    }
    await nav('provider-group',{groupID:'missing'},400);
    await nav('provider-group',{groupID:'0',expectedRevision:revision-1});
    while(state.providerPicker.groups.length) await nav('provider-group',{groupID:state.providerPicker.groups.at(-1).id});
    const leaf=state.providerPicker.options.at(-1).id;
    await observe('/v1/snapshot','phone');
    await nav('provider',{providerID:leaf,deviceID:'mac'});
    assert.equal(state.providers[0].id,leaf);
    await nav('device-select',{deviceID:'pc'}); await nav('device-select',{deviceID:'mac'});
    assert.equal(state.providers[0].id,leaf);
    await nav('provider-picker',{pickerVersion:2}); await nav('provider-all');
    await post('mac',4); await observe('/v1/snapshot','phone');
    assert.equal(state.providerPicker.isOpen,false);
    assert.equal(outbound,0);
    return {frames,changes};
  } catch (error) { if (profile) await mf.dispose(); throw error; }
  finally { if (!profile) await mf.dispose(); }
}

if (process.argv[3]) {
  const { measure } = await import('./profile.mjs');
  const before = await runtime('before',true);
  try {
    const after = await runtime('candidate',true);
    try { console.log(JSON.stringify(await measure(before,after,process.argv[3]))); }
    finally { await after.mf.dispose(); }
  } finally { await before.mf.dispose(); }
} else {
  const legacy = await runtime('released');
  const before = await runtime('before');
  const after = await runtime('candidate');
  assert.deepEqual(after.frames,legacy.frames);
  assert.deepEqual(after.frames,before.frames);
  assert.deepEqual(after.changes,before.changes);
  const totals = rows => rows.reduce(([r,w],[a,b])=>[r+a,w+b],[0,0]);
  console.log(JSON.stringify({routes:after.frames.length,responseAndPersistedViewSHA256:digest(after.frames),
    releasedRows:totals(legacy.changes),beforeRows:totals(before.changes),candidateRows:totals(after.changes)}));
}
