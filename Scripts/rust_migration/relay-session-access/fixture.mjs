// Only local synthetic CodeRim identities enter this fixture.
import {RelayObject} from 'ENTRY';
export {default} from 'ENTRY';
import {digest} from './src/crypto.mjs';
const epoch=1804000000, year=365*86400, marker='fixture-session-';
const hash=who=>digest(marker+who);
export class Fixture extends RelayObject {
  constructor(ctx,env){
    super(ctx,env);
    const r=this.relay;
    this.now=epoch;this.pushes=[];this.wakes=[];
    r.now=()=>this.now;
    if(r.budget)r.budget.now=r.now;
    r.pushConfigured=true;
    r.push=async(_token,payload,options)=>{this.pushes.push({payload,options});return {status:200};};
    r.schedule=at=>{this.wakes.push(at);return this.schedule(at);};
  }
  counters(){const s=this.relay.store;return [s.sql.reads??0,s.sql.writes];}
  rows(){
    const sql=this.ctx.storage.sql;
    return ['sessions','devices','views','activities','starters','users'].map(table=>sql.exec('SELECT * FROM '+table+' ORDER BY rowid').toArray());
  }
  async seed(x){
    const r=this.relay,s=r.store;
    await this.ctx.storage.deleteAlarm();
    for(const table of ['sessions','devices','views','activities','starters','users','pairs','limits','meta'])s.run('DELETE FROM '+table);
    this.now=epoch;r.recovery=false;r.rateLimits.clear();r.seen.clear();this.pushes=[];this.wakes=[];
    for(const [who,role]of [['phone','mobile'],['desk','desktop'],['second','mobile']]){
      if(x.absent===who)continue;
      const selected=x.changed===who,owner=selected&&x.owner?x.owner:'owner';
      const expires=selected?x.expires??epoch+year:epoch+year;
      s.run('INSERT INTO sessions VALUES (?,?,?,?)',hash(who),owner,selected&&x.role!==undefined?x.role:role,expires);
    }
    if(x.batch)for(let i=0;i<x.batch.count;i++){
      s.run('INSERT INTO sessions VALUES (?,?,?,?)',hash('batch-'+i),'owner','mobile',epoch+x.batch.lifetime);
    }
    s.saveUser('owner',{preferences:{providerIDs:[]},dataFloor:1});
    s.saveUser('other',{preferences:{providerIDs:[]},dataFloor:3});
    s.saveDevice('owner',{id:'desk',session:hash('desk'),name:'Local',platform:'macOS',seq:5,receivedAt:epoch,
      snapshot:{schemaVersion:1,generatedAt:epoch,providers:[{id:'demo',name:'Demo',state:'ready',updatedAt:epoch,windows:[]}],
        sessions:[{providerID:'demo',phase:'working',title:'Example',since:epoch}]}});
    if(x.conflict)s.run("UPDATE devices SET data=json_set(data,'$.id','other') WHERE id='desk'");
    if(x.badUser)s.run("UPDATE users SET data='{' WHERE id='owner'");
    if(x.activity) s.run('INSERT INTO activities VALUES (?,?,?,?)',hash('phone')+':test','owner',hash('phone'),
      JSON.stringify({token:'a'.repeat(64),createdAt:epoch-30,needsPush:true,manualUntil:epoch+3600}));
    if(x.starter)s.run('INSERT INTO starters VALUES (?,?,?)',hash('phone'),'owner',JSON.stringify({token:'b'.repeat(64)}));
    if(x.rateCount)r.rateLimits.set('session:'+hash(x.changed),{count:x.rateCount,until:this.now+60});
  }
  async normal(q,ip='session-peer') {
    const raw=q.token===undefined?marker+(q.who??'phone'):q.token;
    const headers={'content-type':'application/json','CF-Connecting-IP':ip};
    if(raw!==null)headers.authorization='Bearer '+raw;
    const res=await super.fetch(new Request('https://fixture.invalid'+(q.path??'/v1/snapshot'),{method:q.method??'GET',headers,
      body:q.body===undefined?undefined:JSON.stringify(q.body)}));
    await this.relay.settle();return {status:res.status,body:await res.json()};
  }
  async fetch(req){
    const path=new URL(req.url).pathname;
    if(!path.startsWith('/_'))return super.fetch(req);
    const x=await req.json();
    if(path==='/_seed'){await this.seed(x);return Response.json(true);}
    if(path==='/_state')return Response.json(this.rows());
    if(path==='/_wire')return Response.json(await this.normal(x));
    if(path==='/_fault') {
      const sql=this.ctx.storage.sql;
      sql.exec('DROP TRIGGER IF EXISTS session_failure');
      if(x.mode==='update')sql.exec("CREATE TRIGGER session_failure BEFORE UPDATE OF expires ON sessions BEGIN SELECT RAISE(ABORT,'fixture update'); END");
      if(x.mode==='insert')sql.exec("CREATE TRIGGER session_failure BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT,'fixture insert'); END");
      return Response.json(true);
    }
    if(path==='/_advance'){this.now=epoch+x.offset;return Response.json(true);}
    if(path==='/_run'){
      const old=this.counters();let reply;
      if(x.alarm){await this.ctx.storage.deleteAlarm();await super.alarm();reply=true;}
      else reply=await this.normal(x);
      const after=this.counters();
      return Response.json({reply,rows:this.rows(),wakes:this.wakes.splice(0),pushes:this.pushes.splice(0),
        storedAlarm:await this.ctx.storage.getAlarm(),work:after.map((v,i)=>v-old[i])});
    }
    if(path==='/_quota'){
      const r=this.relay,b=r.budget,s=r.store,old=this.counters();
      b.budgets={requests:100000,writes:100000,reads:1000};
      b.usage={day:Math.floor(this.now/86400),requests:1,writes:1,reads:x.reads};
      b.readsAtLoad=s.reads;b.writesAtLoad=s.writes;
      b.saved={...b.usage,level:b.level()};
      const steps=[];
      for(let i=0;i<64;i++){
        const reply=await this.normal({},'quota-'+i);
        steps.push({status:reply.status,notice:Boolean(reply.body.notice),reads:b.usage.reads,
          requests:b.usage.requests,writes:b.usage.writes,level:b.level()});
      }
      return Response.json({steps,work:this.counters().map((n,i)=>n-old[i])});
    }
    if(path==='/_issue'){
      const before=this.counters(),s=this.relay.store;
      const result=s.issue('new-owner',x.role,this.now);const stored=s.one('SELECT role,owner,expires FROM sessions WHERE hash=?',digest(result.token));
      return Response.json({stored,expiresAt:result.expiresAt,opaque:typeof result.token==='string'&&result.token.length>0,
        work:this.counters().map((v,i)=>v-before[i])});
    }
    if(path==='/_burst'){
      const before=this.counters(),n=x.n,credentials=x.request??{};
      this.relay.rateLimits.clear();let sum=0;
      for(let i=0;i<n;i++){const result=await this.normal(x.batch?{...credentials,who:'batch-'+i}:credentials,'batch-'+i);sum+=result.status;}
      return Response.json({sum,work:this.counters().map((v,i)=>v-before[i])});
    }
    throw Error('Unknown fixture operation');
  }
}
