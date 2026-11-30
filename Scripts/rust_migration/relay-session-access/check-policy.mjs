import assert from 'node:assert/strict';
import {readFile,mkdtemp,rm,mkdir,writeFile} from 'node:fs/promises';
import {execFileSync} from 'node:child_process';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath,pathToFileURL} from 'node:url';
const repo=fileURLToPath(new URL('../../../',import.meta.url)),[out]=process.argv.slice(2),dir=await mkdtemp(join(tmpdir(),'session-access-'));
const uri=x=>pathToFileURL(x).href;
try {
  const folder=resolve(repo,'MobileRelay'),legacy=join(dir,'src');await mkdir(legacy);
  for(const f of ['store.mjs','model.mjs','crypto.mjs'])await writeFile(join(legacy,f),execFileSync('git',['show','v2.1.41:MobileRelay/src/'+f],{cwd:repo}));
  const {Store:oldStore}=await import(uri(join(legacy,'store.mjs'))),{Store}=await import(uri(join(folder,'src/store.mjs')));
  const {wasmSessionAccess}=await import(uri(join(folder,'src/session-access.mjs')));
  const api=new WebAssembly.Instance(new WebAssembly.Module(await readFile(join(folder,'migration/quick_picker.wasm')))).exports;
  const policy=wasmSessionAccess(()=>api);
  const day=86400,points=[-0,0,0.125,1,1780000000,Infinity,-Infinity,NaN];
  const roles=['mobile','desktop','retired','',null,24];
  function observe(C,plan,row,role,now){
    let written,validated=0;
    const subject={sessionAccess:plan,one:()=>row&&{...row},checkDevicePairing:()=>{validated++},
      run:(_statement,expires,_hash)=>{written=expires}};
    try{
      const r=C.prototype.auth.call(subject,'fixture-token',role,now);
      return {ok:true,expires:r.expires,written,validated};
    }catch(error){return {ok:false,status:error.status,message:error.message,written,validated};}
  }
  let comparisons=0,renewed=0,checkedDesktop=0,denied=0;
  for(const now of points)for(const expires of [null,undefined,new Uint8Array([53]),'older','170','',false,[],{},
    now,now+0.125,now-0.125,now+30*day-0.125,now+30*day,now+30*day+0.125,...points])for(const wanted of roles)for(const actual of roles){
      const row={role:actual,hash:'fixture',expires};
      const a=observe(oldStore,null,row,wanted,now),b=observe(Store,policy,row,wanted,now);
      // The migration checks the restored desktop pairing before a renewal.
      if(b.validated){assert.equal(actual,'desktop');assert(b.ok);checkedDesktop++;}
      assert.equal(a.ok,b.ok);assert.equal(a.status,b.status);assert.equal(a.message,b.message);
      assert(Object.is(a.expires,b.expires));assert(Object.is(a.written,b.written));
      comparisons++;if(b.written!==undefined)renewed++;if(!b.ok)denied++;
    }
  for(const now of points)assert(Object.is(api.session_expires_at(now),now+365*day));
  for (const unknown of [3,4,255,4294967295])assert.equal(api.session_access(100,0,unknown,unknown),1);
  await writeFile(out,JSON.stringify({comparisons,renewed,denied,checkedDesktop,issueBoundaryBits:points.length,unknownRawRoleDenials:4})+'\n');
}finally{await rm(dir,{recursive:true,force:true});}
