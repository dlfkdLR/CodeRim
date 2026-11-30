import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { readFile,readdir } from 'node:fs/promises';
import { join,resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const work=fileURLToPath(new URL('../../../',import.meta.url)), [deps]=process.argv.slice(2);
if(!deps)throw Error('Expected the local Miniflare installation directory');
const root=resolve(work,'MobileRelay'),git=(...args)=>execFileSync('git',args,{cwd:work});
const {Miniflare,convertV4MiniflareOptions}=createRequire(resolve(deps,'package.json'))('miniflare');
const base=1804000000;
async function launch(rev,dir) {
  const live=rev==='candidate',entry=rev==='v2.1.41'?'src/worker.mjs':'migration/worker.mjs';
  const modules=[{path:join(root,'fixture.mjs'),type:'ESModule',contents:(await readFile(new URL('fixture.mjs',import.meta.url),'utf8')).replaceAll('ENTRY','./'+entry)}];
  for (const d of rev==='v2.1.41'?['src']:['src','migration']) {
    const names=live?await readdir(join(root,d)):git('ls-tree','--name-only',rev+':MobileRelay/'+d).toString().trim().split('\n');
    for(const f of names) {
      const binary=f.endsWith('.wasm');if(!binary&&(!f.endsWith('.mjs')||['build.mjs','node-sql.mjs'].includes(f)))continue;
      const path=join(root,d,f),buf=live?await readFile(path):git('show',rev+':MobileRelay/'+d+'/'+f);
      modules.push({path,contents:binary?buf:buf.toString(),type:binary?'CompiledWasm':'ESModule'});
    }
  }
  const mf=new Miniflare(convertV4MiniflareOptions({modules,modulesRoot:root,resourcePersistencePath:dir,
    compatibilityDate:'2026-09-01',compatibilityFlags:['nodejs_compat'],cf:false,host:'127.0.0.1',port:0,
    bindings:{CODERIM_RUST_SNAPSHOT_READ:'1',CODERIM_RUST_PUSH_STARTER:'1'},
    durableObjects:{RELAY:{className:'Fixture',useSQLite:true}},outboundService:()=>{throw Error('Unexpected outbound');}}));
  return {mf,call:async(path,data={})=>{
    const res=await mf.dispatchFetch('https://fixture.invalid'+path,{method:'POST',body:JSON.stringify(data)});
    if (res.status!==200) throw Error(path+' '+await res.text());
    return res.json();
  }};
}
const sample=(n=1,updated=base,resets=[],state='ready')=>({ schemaVersion:1,generatedAt:base,providers:Array.from({length:n},(_,i)=>({
  id:'p'+i,name:'Provider '+i,state,windows:resets.map((at,j)=>({name:'Window '+j,resetsAt:at,remainingPercent:50})),
  updatedAt:updated,localState:'ready',todayTokens:24})),sessions:[{providerID:'p'+(n-1),phase:'working',title:'Synthetic',since:base-40}]});
const device=(snapshot,x={})=>({receivedAt:base,onlineWindow:660,snapshot,...x});

export { launch, sample, device, base };
