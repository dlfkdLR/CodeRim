import assert from 'node:assert/strict';
import {mkdtemp,rm,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {launch,base} from './runtime.mjs';
const [,out]=process.argv.slice(2),revisions=['v2.1.41','0b0c9cd5','candidate'];
if (!out) throw Error('Expected Miniflare installation directory and output JSON path');
const renewal=30*86400;
const snapshot={schemaVersion:1,generatedAt:base,providers:[],sessions:[]};
const get={},post={who:'desk',path:'/v1/snapshot',method:'POST',body:snapshot},rename={who:'desk',method:'PUT',path:'/v1/device',body:{name:'Renamed'}};
const routeSet=[get,post,rename,{method:'DELETE',path:'/v1/session'},{who:'desk',path:'/v1/session',method:'DELETE'},{path:'/missing'},{who:'desk'},{who:'phone',method:'PUT',path:'/v1/device',body:{name:'Local'}}];
const results={};const tmp=await mkdtemp(join(tmpdir(),'session-policy-'));
try {
for(const rev of revisions){
  const runtime=await launch(rev,join(tmp,rev.replaceAll('/','-'))), {call}=runtime;
  const cases={};
  try {
    for(const who of ['phone','desk'])for(const expiryOffset of [-1,0,0.125,renewal-0.125,renewal,renewal+0.125,365*86400]){
      for(const [i,cmd]of routeSet.entries()){
        await call('/_seed',{changed:who,expires:base+expiryOffset});
        cases[who+'/'+expiryOffset+'/'+i]=await call('/_run',cmd);
      }
    }
    for(const [name,seed,cmd]of [
      ['pair-conflict-near-renewal',{changed:'desk',expires:base+1,conflict:true},post],
      ['pair-conflict-current',{changed:'desk',expires:base+renewal,conflict:true},rename],
      ['pair-conflict-delete',{changed:'desk',expires:base+5,conflict:true},{method:'DELETE',path:'/v1/session',who:'desk'}],
      ['malformed-owner',{badUser:true},get],
      ['missing',{absent:'desk'},post],
      ['none',{}, {token:null}],['over-limit',{}, {token:'t'.repeat(129)}],['unknown',{}, {token:'unknown-synthetic'}],
      ['limited-before-desktop-check',{changed:'phone',rateCount:120,expires:base+1},{...post,who:'phone'}],
      ['wrong-role-before-session-limit',{changed:'desk',rateCount:120,expires:base+1},{who:'desk'}],
      ['legacy-text-expiry',{changed:'phone',expires:'legacy'},get],
      ['legacy-text-renewal',{changed:'desk',expires:'unknown'},post],
      ['legacy-role',{changed:'phone',role:'retired',expires:base+1},get],
      ['legacy-role-no-requirement',{changed:'desk',role:'retired',expires:base+1},rename]
    ]){
      await call('/_seed',seed);cases[name]=await call('/_run',cmd);
    }
    for(const [k,seed]of Object.entries({active:{},expired:{expires:base},otherOwner:{owner:'other'},otherRole:{role:'desktop'},oldDate:{expires:'legacy'},near:{expires:base+10}})){
      await call('/_seed',{changed:'phone',...seed,activity:true,starter:true});
      cases['alarm/'+k]=await call('/_run',{alarm:true});
      cases['after-alarm/'+k]=await call('/_run',get);
    }
    for(const who of ['mobile','desktop']){
      await call('/_seed',{});cases['issue/'+who]=await call('/_issue',{role:who});
    }
  }finally{await runtime.mf.dispose();}
  results[rev]=cases;
}
}finally{await rm(tmp,{recursive:true,force:true});}
const release=results['v2.1.41'],previous=results['0b0c9cd5'],candidate=results.candidate;
const conflicts=new Set(['pair-conflict-near-renewal','pair-conflict-current','pair-conflict-delete']);
for (const [label,row] of Object.entries(candidate)) {
  const {work,...value}=row,{work:oldWork,...before}=previous[label],{work:releaseWork,...published}=release[label];
  assert.deepEqual(value,before,label);
  if(conflicts.has(label)) {
    assert.equal(value.reply.status,401);assert.equal(value.reply.body.error,'pairing_required');
    assert.equal(JSON.parse(value.rows[1][0].data).id,'other');
  } else assert.deepEqual(value,published,label);
  assert.equal(work[1],oldWork[1],label+' write count');
  assert(work[0]<=oldWork[0],label+' read count');
}
assert.equal(candidate['phone/2592000/0'].work[0],previous['phone/2592000/0'].work[0]-1);
assert.equal(candidate['limited-before-desktop-check'].reply.status,429);
assert.equal(candidate['wrong-role-before-session-limit'].reply.status,403);
await writeFile(out,JSON.stringify(results)+'\n');
