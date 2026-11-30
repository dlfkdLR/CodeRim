import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtemp,readFile,rm,writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {sanitizeSnapshot,activityPayload,deviceLabel} from '../../../MobileRelay/src/model.mjs';
import {wasmSnapshotSanitizer} from '../../../MobileRelay/migration/sanitize.mjs';

const epoch=1_807_890_123.625;
const source=execFileSync('git',['show','v2.1.41:MobileRelay/src/model.mjs']);
const temporary=await mkdtemp(join(tmpdir(),'owned-report-oracle-'));
let publicModel,reference;
try{
 const file=join(temporary,'public.mjs');await writeFile(file,source);
 publicModel=await import(pathToFileURL(file));reference=publicModel.sanitizeSnapshot;
}finally{await rm(temporary,{recursive:true,force:true});}
const wasm=(await WebAssembly.instantiate(await readFile(new URL('../../../MobileRelay/migration/quick_picker.wasm',import.meta.url)))).instance.exports;
const calls={header:0,provider:0,session:0},binding={};
for(const key of Object.keys(calls))binding['sanitize_'+key]=(...args)=>{calls[key]++;return wasm['sanitize_'+key](...args);};
const native=wasmSnapshotSanitizer(()=>binding);
const base={schemaVersion:1,generatedAt:epoch,
 providers:[{id:'sample',name:'Source',state:'ready',windows:[{name:'A',remainingPercent:0,resetsAt:null},{name:'B',remainingPercent:100,resetsAt:epoch}],todayTokens:0,localState:'ready',updatedAt:epoch}],
 sessions:[{providerID:'sample',phase:'waiting',title:'Owned title',since:epoch}]};
const rows={total:0,accepted:0,errors:{},prunedExtras:0};
const capture=(fn,input,now,policy)=>{try{return {ok:fn(input,now,policy)};}catch(error){return {error:error.constructor.name,code:error.message,status:error.status};}};
function check(value,now=epoch){
 const prev=capture(reference,value,now);
 for(const policy of [undefined,native])assert.deepEqual(capture(sanitizeSnapshot,value,now,policy),prev);
 if(prev.ok){rows.accepted++;if(JSON.stringify(value)?.includes('ignored-private-value')){assert(!JSON.stringify(prev.ok).includes('ignored-private-value'));rows.prunedExtras++;}}
 else rows.errors[prev.code]=(rows.errors[prev.code]??0)+1;
 rows.total++;
}
const values=[undefined,null,false,true,-Infinity,Infinity,NaN,-918,-0,0,Number.MIN_VALUE,0.125,99.875,100,100.0001,epoch-120,epoch+120,4102444800,4102444800.000001,2**52,Number.MAX_SAFE_INTEGER,2**53,{},[],[6],'3',''];
for(const v of values){
 for(const field of ['schemaVersion','generatedAt','providers','sessions'])check({...base,[field]:v});
 for(const field of ['id','state','localState','todayTokens','updatedAt','windows']){const b=structuredClone(base);b.providers[0][field]=v;check(b);}
 for(const field of ['remainingPercent','resetsAt','name']){
  for(let i=0;i<2;i++){const b=structuredClone(base);b.providers[0].windows[i][field]=v;check(b);}
 }
 for(const field of ['providerID','phase','since','title']){const b=structuredClone(base);b.sessions[0][field]=v;check(b);}
}
for(const dt of [-120.000001,-120,-119.999,-0,119.999,120,120.000001])check({...base,generatedAt:epoch+dt});
for(const [field,address] of [['provider','name'],['window','name'],['session','title']]){
 const target=b=>field==='provider'?b.providers[0]:field==='window'?b.providers[0].windows[1]:b.sessions[0];
 for(let cp=0;cp<=0x10ffff;cp+=197){
  const b=structuredClone(base),ch=String.fromCodePoint(cp),len=address==='title'?60:32;
  target(b)[address]=' '.repeat(cp%2)+'a'.repeat(len-2)+ch+'🪴\u200b\n';check(b);
 }
 for(const ch of ['\u007f','\u0085','\ufeff','\u200d','\ud800','\udfff','\u200e','\u00a0','\u2028','\u205f','\u{e0020}','가','🪴'])for(const length of [0,1,31,32,33,59,60,61,612]){
   const b=structuredClone(base);target(b)[address]=ch+'u'.repeat(length)+ch;check(b);
 }
}
const states=['ready','partial','stale','loading','disabled','unavailable','needsAuth','accessDenied','unsupported','wrong',null];
for(let i=0;i<states.length;i++)for(const phase of ['working','waiting','idle','unavailable','bad']){
 const b=structuredClone(base);b.providers[0].state=states[i];b.providers[0].localState=states.at(-1-i);b.sessions[0].phase=phase;check(b);
}
for(const count of [0,1,2,15,16,48,63,64,65,99,100,101]){
 const b=structuredClone(base);
 b.providers=Array.from({length:count},(_,i)=>({...base.providers[0],id:'p-'+i,extra:'ignored-private-value',windows:base.providers[0].windows.map(w=>({...w,extra:'ignored-private-value'}))}));
 b.sessions=Array.from({length:Math.min(64,count)},(_,i)=>({...base.sessions[0],providerID:'p-'+i}));
 b.extra='ignored-private-value';check(b);
 if(count>=2){b.providers.at(-1).id=b.providers[0].id;check(b);}
}
const malformed=[null,{},[],false,'string'];
for(const v of malformed){
 for(const key of ['providers','sessions'])check({...base,[key]:[v]});
 for(const n of [0,1]){const b=structuredClone(base);b.providers[0].windows[n]=v;check(b);}
}
for(const count of [0,1,2,3,65,100]){const b=structuredClone(base);b.providers[0].windows=Array(count).fill({});check(b);}
let otherLabels=0;
for(const part of [' ', 'x', '⌘', '𝄞', '\ud800', '\udfff', '\ufeff', '\u200e', '\x06', '\u{e0030}'])for(const size of [0,1,23,24,25,59,60,61,159,160,161]){
  const value='A'.repeat(size)+part+'end '+part, body={name:value,platform:'windows'};
  assert.deepEqual(deviceLabel(body),publicModel.deviceLabel(body));
  const state={staleAt:epoch,providers:[],sessions:[]},options={alert:{title:value,body:value}};
  assert.deepEqual(activityPayload(state,epoch,'update',options),publicModel.activityPayload(state,epoch,'update',options));
  otherLabels+=2;
}
const repeated=structuredClone(base);
repeated.providers=Array.from({length:16},(_,i)=>({...base.providers[0],id:'q-'+i,
  windows:i%7===0?[]:Array.from({length:i%3?2:1},(_,j)=>({name:[undefined,null,'  q  ','q','q','🪴'.repeat(50),{},'​weekly'][((i%4?0:i)+j)%8]}))}));
repeated.sessions=[];check(repeated);
const output={rows,calls,otherLabels,publicRevision:'v2.1.41'};
if(process.argv[2])await writeFile(process.argv[2],JSON.stringify(output)+'\n');
console.log(JSON.stringify(output));
