import {RelayObject} from 'ENTRY';
export {default} from 'ENTRY';
import {digest} from './src/crypto.mjs';

const epoch=1810000000, tables=['pairs','limits','sessions','devices','users','views','starters','activities'];
const token=id=>'owned-expiry-fixture-'+id;
const value=x=>x?.blob ? new Uint8Array(x.blob).buffer : x;
function encode(x) {return JSON.stringify(x);}

export class Fixture extends RelayObject {
  constructor(ctx,env) {
    super(ctx,env);
    const r=this.relay;
    this.clock=epoch;r.now=()=>this.clock;if(r.budget)r.budget.now=r.now;
    this.pushes=[];r.push=async(t,p,o)=>{this.pushes.push([t,p,o]);return {status:200};};
  }
  seed(input) {
    const s=this.relay.store, db=this.ctx.storage.sql;
    for(const trig of ['fail_session','new_limit','expire_another','log_retire'])db.exec('DROP TRIGGER IF EXISTS '+trig);
    for(const table of tables)db.exec('DELETE FROM '+table);
    this.relay.rateLimits.clear();this.relay.seen.clear();this.relay.recovery=false;this.clock=epoch;this.pushes=[];
    this.ctx.storage.transactionSync(()=>{
      for(const [id,data] of input.users??[['u',{preferences:{providerIDs:[]},dataFloor:2}]])db.exec('INSERT INTO users VALUES (?,?)',id,typeof data==='string'?data:encode(data));
      for(const [id,exp,role='desktop',owner='u'] of input.sessions??[])db.exec('INSERT INTO sessions VALUES (?,?,?,?)',digest(token(id)),owner,role,value(exp));
      for(const [id,dat,owner='u'] of input.devices??[])db.exec('INSERT INTO devices VALUES (?,?,?,?)','d-'+id,owner,digest(token(id)),typeof dat==='string'?dat:encode({name:'Private fixture',platform:'macOS',snapshot:null,...dat}));
      for(const [id,exp,owner,session,raw] of input.pairs??[])db.exec('INSERT INTO pairs VALUES (?,?,?,?,?)',id,'no-network',owner,raw===undefined?encode(session?{session:digest(token(session))}:{}):raw,value(exp));
      for(const [id,exp]of input.limits??[])db.exec('INSERT INTO limits VALUES (?,?,?)',id,1,value(exp));
      if(input.fault)db.exec("CREATE TRIGGER fail_session BEFORE DELETE ON sessions WHEN old.owner='fail' BEGIN SELECT RAISE(ABORT,'fixture failure'); END");
      if(input.trigger) {
        db.exec("CREATE TRIGGER new_limit AFTER DELETE ON pairs BEGIN INSERT OR REPLACE INTO limits VALUES ('from-pair',3,0); END");
        db.exec("CREATE TRIGGER expire_another AFTER DELETE ON limits WHEN old.key='from-pair' BEGIN UPDATE sessions SET expires=0 WHERE owner='induced'; END");
      }
      if(input.index)db.exec('CREATE INDEX IF NOT EXISTS fixture_session_expiry ON sessions(expires)');
      else db.exec('DROP INDEX IF EXISTS fixture_session_expiry');
      if(input.count) {
        const n=input.count;
        for(let i=0;i<n;i++){
          const who='catalog-'+i;
          let time=input.backlog&&i>=n-4?epoch-1:epoch+i+1;
          if(input.bench)time=input.expiring && i>=n-input.expiring?epoch+Math.floor((i-(n-input.expiring))/4)+1:epoch+365*86400+i;
          db.exec('INSERT INTO sessions VALUES (?,?,?,?)',digest(token(who)),'u','mobile',time);
          db.exec('INSERT INTO pairs VALUES (?,?,?,?,?)','catalog-'+i,'none',null,'{}',time);
          db.exec('INSERT INTO limits VALUES (?,?,?)','catalog-'+i,1,time);
        }
      }
    });
  }
  snapshot(){
    return Object.fromEntries(tables.map(t=>[t,this.ctx.storage.sql.exec('SELECT * FROM '+t+' ORDER BY rowid').toArray().map(row=>Object.fromEntries(Object.entries(row).map(([k,v])=>[k,v instanceof ArrayBuffer?{blob:[...new Uint8Array(v)]}:v])))]));
  }
  async fetch(req) {
    const path=new URL(req.url).pathname;
    if(!path.startsWith('/_')) return super.fetch(req);
    const q=await req.json(),r=this.relay,s=r.store;
    if(path==='/_seed'){await this.ctx.storage.deleteAlarm();this.seed(q);return Response.json(true);}
    if(path==='/_bench'){
      const amounts=()=>[s.reads,s.writes],before=amounts();
      const actual=s.expiryPolicy;
      if(q.releaseMinimum)s.expiryPolicy=undefined;
      const b=r.budget;b.usage={day:Math.floor(epoch/86400),requests:0,reads:0,writes:0};b.saved={...b.usage,level:'normal'};b.readsAtLoad=s.reads;b.writesAtLoad=s.writes;
      let successes=0;
      for(let i=0;i<q.count;i++){
        if(q.mode==='alarm'||q.mode==='backlog'){if(q.mode==='backlog')this.clock++;await super.alarm();successes++;}
        else{
          const headers={'content-type':'application/json','CF-Connecting-IP':'bench-'+i};
          const route=q.mode==='account'?'/v1/accounts':'/v1/pairing/start';
          const out=await super.fetch(new Request('https://fixture.invalid'+route,{method:'POST',headers,body:'{"name":"Test Computer","platform":"macOS"}'}));
          const body=await out.json();await r.settle();if(out.status===200&&(body.token||body.secret))successes++;
        }
      }
      s.expiryPolicy=actual;
      return Response.json({successes,level:r.level(),work:amounts().map((x,i)=>x-before[i])});
    }
    if(path==='/_state')return Response.json({tables:this.snapshot(),alarm:await this.ctx.storage.getAlarm()});
    if(path==='/_unfault'){this.ctx.storage.sql.exec('DROP TRIGGER IF EXISTS fail_session');return Response.json(true);}
    if(path==='/_time'){this.clock=q.at;return Response.json(true);}
    const counts=()=>[s.sql.reads??0,s.sql.writes];
    const before=counts();let response;
    try {
      if(q.action==='alarm'){await super.alarm();response={ok:true};}
      else if(q.action==='prune'){s.prune(this.clock);response={ok:true};}
      else if(q.action==='next'){
        const v=s.nextExpiry();response=v instanceof ArrayBuffer?{blob:[...new Uint8Array(v)]}:{type:typeof v,value:String(v)};
      } else if(q.action==='revoke'){s.revoke(digest(token(q.id)));response={ok:true};}
      else if(q.action==='http'){
        const method=q.method??'GET',headers={'content-type':'application/json','CF-Connecting-IP':'fixture-'+(q.ip??'one')};
        if(q.id||q.bearer)headers.authorization='Bearer '+(q.bearer??token(q.id));
        const out=await super.fetch(new Request('https://fixture.invalid'+q.path,{method,headers,body:method==='GET'?undefined:encode(q.body??{})}));
        await r.settle();const body=await out.json();
        if(body.token&&!q.keepSyntheticIDs)body.token='fixture-issued';
        if(body.secret&&!q.keepSyntheticIDs){body.id='fixture-offer';body.secret='fixture-random';}
        response={status:out.status,body};
      }else throw Error('unknown fixture operation');
    }catch(err){response={error:err.name,message:err.message};}
    return Response.json({response,counts:counts().map((v,i)=>v-before[i]),alarm:await this.ctx.storage.getAlarm(),pushes:this.pushes});
  }
}
