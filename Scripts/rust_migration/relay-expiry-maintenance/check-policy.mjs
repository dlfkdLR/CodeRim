import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {wasmExpiryPolicy} from '../../../MobileRelay/src/expiry.mjs';

const bytes=await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url));
const {instance}=await WebAssembly.instantiate(bytes);
const totals={native:0,compatibility:0,decisions:0,deadlines:0};
const uses={retirement_action:0,next_retirement:0};
const binding={
  retirement_action(...args){uses.retirement_action++;return instance.exports.retirement_action(...args);},
  next_retirement(...args){uses.next_retirement++;return instance.exports.next_retirement(...args);},
};
const result=wasmExpiryPolicy(()=>binding);
const numbers=[-Infinity,-Number.MAX_VALUE,-1,-0,0,Number.MIN_VALUE,1,2.25,2**52,Number.MAX_VALUE,Infinity,NaN];
const values=[...numbers,'','12','100',true,null,[],[2],{seq:4}];
for(let reason=0;reason<4;reason++)
  for(const device of [false,true])for(const conflict of [false,true])for(const reported of [false,true])
    for(const sequence of values)for(const loaded of [false,true])for(const floor of values){
      let expected=1;
      if(conflict&&reason!==0)expected=reason===2?4:0;
      else if(reason===1&&(!device||reported))expected=0;
      else if(device&&sequence>0) {
        if(!loaded)expected=2;
        else if(sequence>floor)expected=3;
      }
      const before=uses.retirement_action;
      assert.equal(result.retire(reason,conflict,device,reported,sequence,loaded,floor),expected);
      totals[uses.retirement_action>before?'native':'compatibility']++;totals.decisions++;
    }
for(const pair of [...numbers,null,'12',new Uint8Array([0])])for(const session of [...numbers,null,'12',new Uint8Array([0])]){
  const expected=(pair!==null&&typeof pair!=='number')||(session!==null&&typeof session!=='number')?undefined:
    ((session??Infinity)<(pair??Infinity)?session??Infinity:pair??Infinity);
  assert(Object.is(result.next(pair,session),expected));totals.deadlines++;
}
assert.equal(instance.exports.memory.buffer.byteLength,131072);
const receipt={totals,uses,moduleBytes:bytes.length,memoryBytes:instance.exports.memory.buffer.byteLength};
if(process.argv[2])await writeFile(process.argv[2],JSON.stringify(receipt)+'\n');
console.log(receipt);
