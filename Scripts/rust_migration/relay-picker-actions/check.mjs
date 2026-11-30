// Exercise the checkout's default picker decision import against the tagged and prior model.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { navigate } from '../../../MobileRelay/src/model.mjs';
import { lazyExports, wasmCatalogRange, wasmQuickPicker } from '../../../MobileRelay/migration/picker.mjs';

const checkout = fileURLToPath(new URL('../../../', import.meta.url));
const root = new URL('../../../MobileRelay/', import.meta.url);
async function model(revision) {
  const source = execFileSync('git', ['show', revision + ':MobileRelay/src/model.mjs'], { cwd: checkout });
  return (await import('data:text/javascript;base64,' + source.toString('base64'))).navigate;
}
const published = await model('v2.1.41');
const previous = await model('2fb22176f848cfb6e069038bc3f82a5c3b438516');
const module = await WebAssembly.compile(await readFile(new URL('migration/quick_picker.wasm', root)));
const getExports = lazyExports(module);
const quickPicker = wasmQuickPicker(module, getExports);
const catalogRange = wasmCatalogRange(getExports);
const commands = ['provider-picker','provider-page','provider-all','provider-back','provider-group','provider-pin'];
const calls = Array(commands.length).fill(0);
const pickerAction = (action, ...args) => {
  calls[action]++;
  return getExports().picker_action(action, ...args);
};
const now = 1803000000;
function source(count) {
  const providers = Array.from({ length: count }, (_, i) => ({
    id: 's-' + i, name: ['동일', 'é 12', 'e\u0301 3', '服務 2'][i % 4], state: 'ready',
    updatedAt: now, windows: [{ name: '5h', remainingPercent: i, resetsAt: now + 5 }],
  }));
  return { id: 'desktop', name: 'Synthetic computer', platform: 'macOS', receivedAt: now,
    snapshot: { schemaVersion: 1, generatedAt: now, providers,
      sessions: providers.slice(0,64).map((p,i) => ({ providerID: p.id, phase: i%2 ? 'working':'waiting', since: now-i })) } };
}
const events = commands.flatMap(axis => [-1, 1].flatMap(direction => axis==='provider-group'
  ? ['0','1','2','0.1','2.1','undefined',''].map(groupID=>({ axis, direction, groupID })) : [{ axis, direction }]));
const digest = createHash('sha256');
let operations = 0;
const outcome = (fn, devices, prefs, view, event, options) => {
  try { return {ok: fn(devices, prefs, view, event.axis, event.direction, now, options)}; }
  catch (error) { return {error: error.name, code:error.status, message:error.status ? error.message : undefined}; }
};
function compare(devices, prefs, view, event) {
  const opts={groupID:event.groupID, pickerVersion:event.version};
  const rows = [[published,opts],[previous,{...opts, quickPicker,catalogRange}],
    [navigate,opts],[navigate,{...opts,quickPicker,catalogRange,pickerAction}]]
    .map(([fn,o])=>outcome(fn,devices,prefs,view,event,o));
  for (const actual of rows.slice(1)) assert.deepEqual(actual,rows[0]);
  digest.update(JSON.stringify(rows[0])); operations++;
  return rows[0].ok;
}
for (const size of [0,1,2,3,4,8,13,28,63,100]) {
  const device=source(size), devices=[device, {...source(2),id:'other'}];
  for (const prefs of [{providerIDs:[]},{providerIDs:['s-6','s-0','unknown','s-3']}]) {
    for (const [i,path] of [[],[0],[0,1],[2,2,0],['1'],[null],'0',null].entries()) {
      const base={deviceID:'desktop',providerID:'s-'+(i%5),revision:i,pickerVersion:2,
        pickerOpen:true,pickerPage:i%2 ? i : -i,pickerMode:i%3 ? 'all':'quick',pickerPath:path,
        providerHistory:{desktop:{pinned:i%2 ? ['s-0','s-1','s-2','missing']:['s-4','s-4','missing'],
          recent:['s-4','other','s-0']},deleted:{pinned:['lost'],recent:[]}}};
      for (const event of events) {
        compare(devices,prefs,base,event);
        compare(devices,prefs,{...base,pickerOpen:false},event);
        compare(devices,prefs,{...base,pickerVersion:1},event);
      }
    }
    let step=0, view={};
    for (const event of [...events,...events].sort((a,b)=>a.direction-b.direction)) {
      const next=compare(devices,prefs,view,{...event,version:step++%2?2:undefined});
      if(next) view=JSON.parse(JSON.stringify(next));
    }
  }
}
// Restored JSON is never assumed to have a current picker, history or catalog shape.
for (const mutation of [
  d=>{d.snapshot.sessions=[null];},d=>{d.snapshot.sessions={};},
  d=>{d.snapshot.providers[1].windows=null;},d=>{d.snapshot.providers[1].name={};},
  d=>{d.snapshot.providers[2]=null;},d=>{d.snapshot.providers[2].id=d.snapshot.providers[0].id;},
  d=>{d.onlineWindow=[];},d=>{d.receivedAt='1803000000';},
]) {
  const d=source(9);mutation(d);
  for(const pinned of [[],['s-0','s-0','s-1','dead'],null,{}]) for(const recent of [[],null,{}]) {
    const view={deviceID:'desktop',providerID:'s-1',revision:1,pickerVersion:2,pickerOpen:true,pickerMode:'quick',
      providerHistory:{desktop:{pinned,recent}}};
    for(const event of events) compare([d],{providerIDs:[]},view,event);
  }
}
assert.ok(calls.every(n=>n>0));
console.log(JSON.stringify({operations,wasmCallsByAxis:Object.fromEntries(commands.map((k,i)=>[k,calls[i]])),
  resultSHA256:digest.digest('hex')}));
