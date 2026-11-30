// Synthetic DO host; all normal requests use the shipped Fetch handler and SQL adapter.
import { RelayObject } from 'ENTRY';
export { default } from 'ENTRY';
import { digest } from './src/crypto.mjs';

const base = 1804000000, owner = 'fixture-owner';
const session = who => digest('fixture-' + who);
export class Fixture extends RelayObject {
  constructor(ctx,env) {
    super(ctx,env);
    const relay = this.relay;
    this.now = base; this.wakes = []; this.sends = [];
    relay.now = () => this.now;
    if (relay.budget) relay.budget.now = relay.now;
    relay.schedule = at => { this.wakes.push(at); return this.schedule(at); };
    relay.pushConfigured = true;
    relay.push = async (_token,payload,options) => { this.sends.push({payload,options}); return {status:200}; };
    this.invocations = 0;
    if (relay.readingPolicy) {
      const project = relay.readingPolicy;
      relay.readingPolicy = (...args) => { this.invocations++;return project(...args); };
    }
  }
  seed(x) {
    const r = this.relay,s = r.store;
    for (const table of ['activities','starters','views','devices','sessions','users','meta','pairs','limits'])
      s.run('DELETE FROM '+table);
    this.now = base; r.seen.clear();r.rateLimits.clear();r.recovery=false;
    this.wakes.length=0;this.sends.length=0;this.invocations=0;
    for (const [name,role] of [['mobile','mobile'],['desk','desktop'],['other','desktop']])
      s.run('INSERT INTO sessions VALUES (?,?,?,?)',session(name),owner,role,base+86400*150);
    s.saveUser(owner,{preferences:{providerIDs:x.prefs??[]}});
    for (const [i,report] of (x.devices??[]).entries()) {
      const id=i?'other':'desk';
      s.saveDevice(owner, {id,session:session(id),name:id,platform:'macOS',seq:i+1,...report});
    }
    s.saveView(session('mobile'),x.view??{});
    if (x.live) s.run('INSERT INTO activities VALUES (?,?,?,?)',session('mobile')+':act',owner,session('mobile'),
      JSON.stringify({token:'a'.repeat(64),createdAt:base-200,manualUntil:base+4000,needsPush:true}));
    if (x.mismatch) s.run("UPDATE devices SET data=json_set(data,'$.id','restored-other') WHERE id='desk'");
  }
  counters() { const s=this.relay.store; return [s.sql.reads??0,s.sql.writes]; }
  async ordinary(path,method='GET',body,who='mobile',ip='fixture') {
    const r=await super.fetch(new Request('https://fixture.invalid'+path,{method,
      headers:{'CF-Connecting-IP':ip,authorization:'Bearer fixture-'+who,'content-type':'application/json'},
      body:body===undefined?undefined:JSON.stringify(body)}));
    await this.relay.settle();return {status:r.status,body:await r.json()};
  }
  async fetch(req) {
    const path=new URL(req.url).pathname;
    if (!path.startsWith('/_')) return super.fetch(req);
    const x=req.method==='POST'?await req.json():{};
    if (path==='/_seed') { await this.ctx.storage.deleteAlarm(); this.seed(x);return Response.json(true); }
    if (path==='/_rows') return Response.json(['devices','activities','views'].map(
      table => this.ctx.storage.sql.exec('SELECT * FROM '+table+' ORDER BY rowid').toArray()));
    if (path==='/_clock') {this.now=base+x.offset;return Response.json(true);}
    if (path==='/_run') {
      const before=this.counters(),n=this.invocations;
      const result=x.alarm ? (await this.ctx.storage.deleteAlarm(), await super.alarm(),true) : await this.ordinary(x.path,x.method,x.body,x.who);
      const after=this.counters();
      const db=this.ctx.storage.sql;
      const rows=['devices','activities','views'].map(t=>db.exec('SELECT * FROM '+t+' ORDER BY rowid').toArray());
      return Response.json({result,rows,storedAlarm:await this.ctx.storage.getAlarm(),wakes:this.wakes.splice(0),sends:this.sends.splice(0),
        work:after.map((a,i)=>a-before[i]),rustCalls:this.invocations-n});
    }
    if (path==='/_batch') {
      this.relay.rateLimits.clear();
      const before=this.counters();let generation=0;
      for (let i=0;i<x.count;i++) {
        if (x.alarm) {
          await super.alarm();generation++;continue;
        }
        const {status,body}=await this.ordinary(x.path??'/v1/snapshot','GET',undefined,'mobile','burst-'+i);
        if (status!==200) throw Error('HTTP '+status);
        generation+=body.state?.dataVersion??1;
      }
      const after=this.counters();
      return Response.json({generation,work:after.map((a,i)=>a-before[i])});
    }
    if(path==='/_counts')return Response.json(this.counters());
    throw Error('Unknown fixture request');
  }
}
