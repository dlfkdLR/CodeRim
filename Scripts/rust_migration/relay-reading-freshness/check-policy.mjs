import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {resolve} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
const dir=fileURLToPath(new URL('../../../MobileRelay/migration/',import.meta.url));
const module=new WebAssembly.Instance(new WebAssembly.Module(await readFile(resolve(dir,'quick_picker.wasm')))).exports;
const {wasmFocusedReading}=await import(pathToFileURL(resolve(dir,'reading.mjs')));
const reading=wasmFocusedReading(()=>module);
const n=[-300.25,-0.00001,-0,0,Number.MIN_VALUE,1,300,300.125,301,660,2500000000.55];
let count=0, changed=0, signed=0;
for(const now of n)for(const updated of n)for(const r0 of [undefined,null,-0,0,1,now,now+1,updated+300.125])for(const r1 of [undefined,-0,0,now,now+0.125])for(const received of [0,1,now-660,now-659.5])for(const name of ['ready','partial','stale']) {
 const p={id:'x',state:name,updatedAt:updated,windows:[{resetsAt:r0},{resetsAt:r1}]};
 const act=reading({receivedAt:received,snapshot:{},onlineWindow:660},p,now);
 const eligible=['ready','partial'].includes(name);
 const stale=eligible&&(!updated||now-updated>300||p.windows.some(w=>w.resetsAt&&w.resetsAt<=now));
 const offlineAt=received?received+660:now;
 const until=[updated?updated+301:Infinity,...p.windows.map(w=>w.resetsAt??Infinity)].reduce((a,d)=>eligible&&!stale&&d>now?Math.min(a,d):a,Infinity);
 assert.equal(act.connection,now>=offlineAt?'offline':'connected');
 assert(Object.is(act.staleAt,offlineAt));assert(Object.is(act.nextChange,until),JSON.stringify([now,updated,r0,r1,Object.is(until,-0),Object.is(act.nextChange,-0)]));
 assert.equal(act.providers[0].state,stale?'stale':name);
 if(stale)changed++;if(Object.is(until,-0))signed++;count++;
}
console.log(JSON.stringify({count,changed,signed}));
