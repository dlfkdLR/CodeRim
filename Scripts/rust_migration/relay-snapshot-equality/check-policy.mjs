import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {wasmSnapshotEquality} from '../../../MobileRelay/migration/snapshot-equality.mjs';
import {sanitizeSnapshot} from '../../../MobileRelay/src/model.mjs';
import {snapshot} from './data.mjs';

const api=(await WebAssembly.instantiate(await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url)))).instance.exports;
const verify=wasmSnapshotEquality(()=>api);
const release=(a,b)=>JSON.stringify({...a,generatedAt:0}) === JSON.stringify({...b,generatedAt:0});
const reversed=obj=>Object.fromEntries(Object.entries(obj).reverse());
let same=0,changed=0,unknown=0,releaseEqual=0;
function compare(previous,next) {
  const truth=release(previous,next), result=verify(previous,next), proven=result===true;
  if(proven) {same++;assert.equal(truth,true);}
  else if (result===false) {changed++;assert.equal(truth,false);}
  else unknown++;
  if(truth)releaseEqual++;
  return {truth,proven};
}
for(const count of [0,1,7,8,9,10,11,16,32,63,64,65,99,100]){
  for(const sessions of [0,1,31,63,64]){
    for(const windows of [0,1,2]){
      const data=snapshot(count,true);
      data.sessions=Array.from({length:count?sessions:0},(_,i)=>({...data.sessions[i%data.sessions.length],since:i+0.5}));
      data.providers.forEach(p=>p.windows.length=windows);
      const next=sanitizeSnapshot(data,data.generatedAt);
      const previous=structuredClone(next);
      previous.generatedAt={restored:true};
      assert.deepEqual(compare(previous,next),{truth:true,proven:true});
      for(const mutate of [
        p=>reversed(p),p=>{delete p.generatedAt;return p;},
        p=>{if(p.providers.length)p.providers.at(-1).name+='!';return p;},
        p=>{if(p.sessions.length)p.sessions.at(-1).title='e\u0301 洗🧭';return p;},
        p=>{if(p.providers.length)p.providers[0]=reversed(p.providers[0]);return p;},
        p=>{if(p.sessions.length)p.sessions[0]=reversed(p.sessions[0]);return p;},
        p=>{if(p.sessions.length)p.sessions[0].additional='local';return p;},
      ])compare(mutate(structuredClone(previous)),next);
      if(count) {
        const fields=[[p=>p.providers[0],'todayTokens'],[p=>p.providers.at(-1),'updatedAt']];
        if(windows) fields.push([p=>p.providers[0].windows[0],'remainingPercent'],[p=>p.providers.at(-1).windows.at(-1),'resetsAt']);
        if(sessions)fields.push([p=>p.sessions.at(Math.min(63,sessions-1)),'since']);
        for(const [target,key] of fields){
          for(const replacement of [0,-0,1.5,99,Infinity,-Infinity,'0',null,[],{}]){
            const prior=structuredClone(previous);target(prior)[key]=replacement;compare(prior,next);
          }
          const missing=structuredClone(previous);delete target(missing)[key];compare(missing,next);
        }
      }
    }
  }
}
const buffer=new Float64Array(api.memory.buffer,api.report_equality_buffer(),128);
let rawChecks=0;
for(const len of [0,1,31,32,63,64]){
  buffer.fill(0);
  for(let i=0;i<len;i++){
    buffer[i*2]=i%3===0?NaN:i%3===1?-0:i+0.125;
    buffer[i*2+1]=i%3===0?NaN:i%3===1?0:i+0.125;
  }
  assert.equal(api.report_equal_numbers(len),1);rawChecks++;
  for(let i=0;i<len;i++) {
    const before=buffer[i*2+1];buffer[i*2+1]=i+2;
    assert.equal(api.report_equal_numbers(len),0);
    buffer[i*2+1]=before;rawChecks++;
  }
}
for(const size of [65,128,0xffffffff]){assert.equal(api.report_equal_numbers(size),0);rawChecks++;}
const result={same,changed,unknown,releaseEqual,comparisons:same+changed+unknown,rawChecks};
if(process.argv[2])await writeFile(process.argv[2],JSON.stringify(result,null,2)+'\n');
console.log(result);
