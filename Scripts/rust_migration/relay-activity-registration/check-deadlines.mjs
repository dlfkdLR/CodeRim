// Manual holds and start retries retain the public double arithmetic and legacy JSON coercion.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { wasmActivityRegistration } from '../../../MobileRelay/src/activity-registration.mjs';

const binary=await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url));
const {instance}=await WebAssembly.instantiate(binary);
const policy=wasmActivityRegistration(()=>instance.exports)();
const hash=createHash('sha256');
const numbers=[-Number.MAX_VALUE,-(2**53)+1,-28800,-28440,-300,-240,-1,-0,0,Number.MIN_VALUE,.125,.5,
  240,300,28440,28800,1803000000.125,1803000000.9999998,Number.MAX_SAFE_INTEGER,Number.MAX_VALUE];
const restored=[null,undefined,'','1234.5','not-a-timestamp',[],[2],{},false,true];
let cases=0;
for(const now of numbers) {
  for(const prior of [...numbers,...restored]) {
    const outputs=[
      [policy.manualUntil(now,prior,28800),Math.min(now+28800-360,prior+28800-360)],
      [policy.startRetry(prior,now,300,60),Math.min(prior,now-300+60)],
      [Boolean(policy.inheritManual(prior,now)),prior>now],
    ];
    for(const [actual,expected] of outputs) {
      assert.ok(Object.is(actual,expected),'deadline mismatch at '+String(now)+'/'+String(prior));
      hash.update(JSON.stringify([String(actual),Object.is(actual,-0)]));cases++;
    }
  }
}
console.log(JSON.stringify({cases,sha256:hash.digest('hex')}));
