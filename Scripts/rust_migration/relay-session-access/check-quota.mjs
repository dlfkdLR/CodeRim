import {launch} from './runtime.mjs';
import assert from 'node:assert/strict';
import {writeFile} from 'node:fs/promises';
const [,out]=process.argv.slice(2),observations={};
for(const rev of ['v2.1.41','0b0c9cd5','candidate']){
 const r=await launch(rev);
 try{
   await r.call('/_seed',{});
   observations[rev]=await r.call('/_quota',{reads:590});
   for(const [i,x]of observations[rev].steps.entries()){
     assert.equal(x.status,200);
     assert.equal(x.level,x.reads>=900?'critical':x.reads>=700?'busy':'normal');
     if(i)assert.equal(x.notice,observations[rev].steps[i-1].level!=='normal');
   }
 }finally{await r.mf.dispose();}
}
await writeFile(out,JSON.stringify(observations)+'\n');
