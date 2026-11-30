// Compare the entire emitted dense record table with the public Map on clock changes.
// Capacity is prepared directly through a local typed fixture. No requests are generated here.
import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import {wasmAdmission,JSRateWindows} from '../../../MobileRelay/src/admission.mjs';
import {wasmQuickPicker} from '../../../MobileRelay/migration/picker.mjs';
const bytes=await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url));
const module=await WebAssembly.compile(bytes);
assert.deepEqual(WebAssembly.Module.imports(module),[]);
let states=0, entries=0, decisions=0, swaps=0, maxBytes=0;
const roll=(key,now,cap,period)=>({key,now,cap,period});
const call=(f)=>{try{f();return 0;}catch(error){if(error.status===429)return 1;if(error.status===503)return 2;throw error;}};
for(let round=0;round<9;round++){
  const api=new WebAssembly.Instance(module).exports,model=new JSRateWindows(),adapter=wasmAdmission(module);
  const ids=[],slots=new Map(),base=api.admission_base();assert.equal(base%16,0);
  function append(key) {slots.set(key,ids.length);ids.push(key);}
  function check() {
    assert.equal(ids.length,model.size);const view=new Float64Array(api.memory.buffer,base,ids.length*2);
    for (let i=0;i<ids.length;i++) {
      const row=model.get(ids[i]);assert(row);assert.equal(slots.get(ids[i]),i);
      assert(Object.is(view[2*i],row.count));assert(Object.is(view[2*i+1],row.until));
    }
    states++;entries+=ids.length;
  }
  function action({key,now,cap,period}) {
    const slot=slots.get(key),expected=call(()=>model.limit(key,cap,period,now));
    assert.equal(call(()=>adapter.limit(key,cap,period,now)),expected);
    const v=api.admit(slot??-1,now,cap,period)>>>0;assert.equal(v&3,expected);
    if(slot===undefined)append(key);
    const removed=v>>>2,table=new Float64Array(api.memory.buffer,base,ids.length*2);
    for(let j=0;j<removed;j++) {
      const where=table[(ids.length-1)*2],key=ids[where],last=ids.pop();
      assert(!model.has(key));slots.delete(key);if(where!==ids.length){ids[where]=last;slots.set(last,where);}
    }
    swaps+=removed;decisions++;maxBytes=Math.max(maxBytes,api.memory.buffer.byteLength);
  }
  const periods=[0,-0,1,5,8,120,Infinity,NaN,1e99],n=[0,2,9998,9999,10000,10001,10007,12293,16997][round];
  for(let i=0;i<n;i++) {
    const key='record-'+i,count=(i*13)%9,until=periods[(i*61+round)%periods.length];
    model.set(key,{count,until});adapter.set(key,{count,until});api.assign_window(-1,count,until);append(key);
  }
  check();
  for(let i=0;i<330;i++){
    const k=(i*3271%(n+13)),t=[-Infinity,-100,-0,0,0.5,1,5,8,20,150,1e99,NaN][Math.floor(i/11)%12];
    action(roll('record-'+k,t,1+(i%9),periods[(i*11)%periods.length]));
    if(i%17===0)check();
  }
  check();
}
const shared=new WebAssembly.Instance(module).exports,buffer=shared.memory.buffer;
const quick=wasmQuickPicker(module,()=>shared),p=[{id:'a',name:'A'},{id:'b',name:'B'}];
const pick=()=>quick(p,[],[],undefined,[]),expected=pick();
const a=wasmAdmission(module),b=wasmAdmission(module);
for(let i=0;i<13000;i++)a.set('a'+i,{count:i,until:0});
assert.equal(call(()=>a.limit('a2',1,3,0)),0);
assert.deepEqual(pick(),expected);assert.equal(shared.memory.buffer,buffer);
a.limit('only-a',1,3,0);assert.equal(call(()=>a.limit('only-a',1,3,0)),1);
assert.equal(call(()=>b.limit('only-a',1,3,0)),0);
a.clear();assert.equal(call(()=>a.limit('only-a',1,3,0)),0);
const odd=[-Infinity,-2,-0,0,.5,2,Infinity,NaN,'4','bad',new ArrayBuffer(2)];
let durable=0;
for(const count of odd)for(const until of odd)for(const now of [-1,0,1,Infinity,NaN])for(const max of [0,1,3]) {
  assert.equal(a.durable({count,until},now,max),new JSRateWindows().durable({count,until},now,max));durable++;
}
const result={states,entries,decisions,swaps,durable,maxBytes,wasmSHA256:createHash('sha256').update(bytes).digest('hex')};
console.log(JSON.stringify(result));if(process.argv[2])await writeFile(process.argv[2],JSON.stringify(result)+'\n');
