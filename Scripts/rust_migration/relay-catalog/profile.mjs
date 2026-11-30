// Optional native workerd process measurements. Each sample drives ordinary authenticated requests.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';

export async function measure(before, after, counter) {
  const collect = pid => JSON.parse(execFileSync(counter,[String(pid)],{encoding:'utf8'}));
  const measurements = {};
  for (const count of [4,100]) {
    for (const runner of [before,after]) await runner.post('mac',count);
    for (const mode of ['group','foreground']) {
      const samples=[];
      for (let round=0;round<10;round++) {
        const result={};
        const order=round%2?[['before',before],['after',after]]:[['after',after],['before',before]];
        for (const [key,runner] of order) {
          assert.equal((await runner.call('/fixture/profile?mode='+mode)).body,true);
          const rows=(await runner.call('/fixture/rows')).body;
          const hash=createHash('sha256'), requests=48;
          let revision=5;
          const initial=collect(runner.pid),start=performance.now();
          for (let i=0;i<requests;i++) {
            const change=i%2?{axis:'provider-back'}:{axis:'provider-group',groupID:'0'};
            const response=mode==='group'?await runner.call('/v1/view','phone',{...change,direction:1,expectedRevision:revision}):
              await runner.call('/v1/snapshot','phone');
            assert.equal(response.status,200);
            revision=response.body.state.viewRevision;
            hash.update(JSON.stringify(response.body));
          }
          const elapsed=performance.now()-start, end=collect(runner.pid), final=(await runner.call('/fixture/rows')).body;
          result[key]={cpuUs:(end.cpu_ms-initial.cpu_ms)*1000/requests,wallUs:elapsed*1000/requests,
            reads:final.reads-rows.reads,writes:final.writes-rows.writes,body:hash.digest('hex'),requests};
        }
        for (const k of ['reads','writes','body']) assert.equal(result.before[k],result.after[k],count+'/'+mode+'/'+k);
        if (round>0) samples.push(result);
      }
      measurements[count+'/'+mode]=samples;
    }
  }
  return {unit:'microseconds per complete request',measurements};
}
