import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { jsActivityDelivery,wasmActivityDelivery } from '../../../MobileRelay/src/activity-delivery.mjs';

const wasm=new WebAssembly.Instance(await WebAssembly.compile(await readFile(
  new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url)))).exports;
const select=wasmActivityDelivery(()=>wasm);
let seed=8294431,cases=0,restored=0;
function next() { seed=(Math.imul(seed,1664525)+1013904223)>>>0;return seed; }
function pick(a) {return a[next()%a.length];}
const offsets=[-28801,-28800,-28440,-28439.999,-121,-120,-119.9999,-61,-60,-16,-15,-14.99999,-1,-0.01,0,0.01,1,5,59.99,60,120,3600];
for(let i=0;i<70000;i++) {
  const now=pick([-3600,-1,0,0.99,1.01,1739999999.998,Number.MAX_SAFE_INTEGER]);
  const time=()=>now+pick(offsets);
  const opt=()=>pick([undefined,0,time()]);
  const row={createdAt:time(),sentAt:time(),manualUntil:opt(),idleSince:opt(),retryAfter:opt(),lastEnqueuedAt:opt()};
  if(i%11===0)row[pick(Object.keys(row))]=pick([null,'3',{},[2],false,'']);
  const compiled=select(row,now), reference=jsActivityDelivery;
  if(compiled===reference)restored++;
  const mandatory=pick([false,true]), ending=pick([false,true]), busy=pick([false,true]);
  const stale=pick([Infinity,time(),undefined]),fresh=pick([Infinity,time()]);
  const wake=a=>a.wake(ending,busy,now,row.manualUntil,row.idleSince,stale,fresh,row.createdAt);
  assert.equal(compiled.age(now,row.createdAt),reference.age(now,row.createdAt));
  assert.equal(compiled.phase(mandatory,ending,busy,now,row.manualUntil,row.idleSince),
               reference.phase(mandatory,ending,busy,now,row.manualUntil,row.idleSince));
  assert.equal(wake(compiled),wake(reference));
  const changed=pick([false,true]),urgent=pick([false,true]);
  const hold=a=>a.hold(now,row.sentAt,row.lastEnqueuedAt??row.sentAt,row.retryAfter,urgent,changed,wake(a));
  assert.equal(hold(compiled),hold(reference));
  const status=pick([200,200.1,201,400,410,429,503,0,undefined,'200',4294967496]),refused=pick([false,true]);
  assert.equal(compiled.reply(status,refused,ending,mandatory),reference.reply(status,refused,ending,mandatory));
  assert.equal(compiled.envelope(changed,urgent,busy),reference.envelope(changed,urgent,busy));
  assert.equal(compiled.retry(now),reference.retry(now));cases++;
}
console.log(JSON.stringify({cases,restoredRowsOnHost:restored}));
