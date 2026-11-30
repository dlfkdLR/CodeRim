// Each workerd instance owns its data and synthetic clock. All measured calls use the normal Worker fetch.
import {RelayObject} from 'ENTRY';
export {default} from 'ENTRY';
import {digest} from './src/crypto.mjs';

const epoch = 1850000000;
const key = 'owned-window';
const stored = value => value?.blob ? new Uint8Array(value.blob).buffer : value;
export class Fixture extends RelayObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.at = epoch;
    this.systemClock = this.relay.now;
    this.fixtureClock = () => this.at;
    this.relay.now = this.fixtureClock;
    this.relay.budget.now = this.relay.now;
  }
  async fetch(req) {
    const path = new URL(req.url).pathname, r = this.relay, sql = this.ctx.storage.sql;
    if (!path.startsWith('/_')) return super.fetch(req);
    const q = await req.json();
    if (path === '/_seed') {
      this.at = epoch;
      r.now = q.systemClock ? this.systemClock : this.fixtureClock;
      r.budget.now = r.now;
      const windowStart = r.now();
      r.rateLimits.clear();
      r.recovery = false;
      this.ctx.storage.transactionSync(() => {
        sql.exec('DROP TRIGGER IF EXISTS guard_limit');
        sql.exec('DELETE FROM limits');
        if(q.mobile) {
          sql.exec("INSERT OR REPLACE INTO sessions VALUES (?, 'owned-mobile', 'mobile', ?)",digest('owned-mobile'),windowStart+365*86400);
          sql.exec("INSERT OR REPLACE INTO users VALUES ('owned-mobile',?)",JSON.stringify({preferences:{providerIDs:[]},dataFloor:1}));
        }
        if (q.row) sql.exec('INSERT INTO limits VALUES (?,?,?)',digest(key),stored(q.row[0]),stored(q.row[1]));
        if(q.guard) sql.exec("CREATE TRIGGER guard_limit BEFORE UPDATE ON limits BEGIN SELECT RAISE(ABORT,'write attempted'); END");
        if(q.account) sql.exec('INSERT OR REPLACE INTO limits VALUES (?,?,?)',digest('account:fixture'),q.account[0],q.account[1]);
      });
      for (let i=0;i<(q.size??0);i++) r.rateLimits.set('sample-'+i,{count:1,until:windowStart+(q.expiring&&i%5===0?(q.systemClock?-1:1):900)});
      if(q.health) r.rateLimits.set('health:fixture',{count:q.health,until:epoch+60});
      if(q.budget) {r.budget.usage={day:Math.floor(epoch/86400),requests:q.budget,writes:0,reads:0};}
      return Response.json(true);
    }
    if (path === '/_unguard') {sql.exec('DROP TRIGGER IF EXISTS guard_limit');return Response.json(true);}
    if (path === '/_time') {this.at=q.at; return Response.json(true);}
    if (path === '/_rows') {
      const rows=sql.exec('SELECT key,typeof(count) AS ct,quote(count) AS c,typeof(until) AS ut,quote(until) AS u FROM limits ORDER BY key').toArray();
      return Response.json({rows,requests:r.usage.requests,alarm:await this.ctx.storage.getAlarm()});
    }
    const before=[r.store.reads,r.store.writes,r.usage.requests],result=[];
    for(let i=0;i<(q.count??1);i++) {
      try {
        if(q.action==='limit') {r.limit(q.key??key,q.max,q.period);result.push('ok');}
        else if(q.action==='durable') {r.durableLimit(key,q.max,q.period);result.push('ok');}
        else {
          // Pair/account return random tokens; compare only their presence.
          const route=q.route??'/health', method=route==='/v1/accounts'?'POST':'GET';
          const response=await super.fetch(new Request('https://fixture.invalid'+route,{method,
            headers:{'content-type':'application/json',...(route==='/v1/snapshot'?{authorization:'Bearer owned-mobile'}:{}),'CF-Connecting-IP':q.clients?'fixture-'+(i%q.clients):'fixture'},
            body:method==='POST'?'{"name":"Owned Computer","platform":"macOS"}':undefined}));
          const body=await response.json();await r.settle();
          if(body.token)body.token='issued';if(body.secret){body.id='offer';body.secret='sealed';}
          result.push([response.status,body]);
        }
      } catch(error) { result.push([error.status??'exception',error.status?error.message:'store error']); }
    }
    const after=[r.store.reads,r.store.writes,r.usage.requests];
    return Response.json({result,work:after.map((v,i)=>v-before[i])});
  }
}
