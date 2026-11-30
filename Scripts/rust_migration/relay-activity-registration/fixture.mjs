// Loaded in workerd by check-worker.mjs. Every identity and every APNs reply is synthetic.
import { RelayObject } from 'WORKER_ENTRY';
export { default } from 'WORKER_ENTRY';
import { digest } from './src/crypto.mjs';

const epoch = 1803000000;
const owner = 'fixture-owner';
const hash = name => digest('fixture-' + name);
const id = (phone, name) => hash(phone) + ':' + name;
export class Fixture extends RelayObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.clock = epoch;
    this.wakes = [];
    this.queue = [];
    this.changes = [];
    this.delivery = [];
    this.times = [];
    this.status = 503;
    this.frozen = true;
    const relay = this.relay;
    this.background = relay.later.bind(relay);
    relay.now = () => this.clock;
    relay.budget.now = relay.now;
    relay.pushConfigured = true;
    relay.recovery = false;
    relay.schedule = at => { this.wakes.push(at); };
    relay.later = work => this.frozen ? this.queue.push(work) : this.background(work);
    relay.push = async (token, payload, options) => {
      this.delivery.push({token,payload,options});
      return {status:this.status};
    };
    for (const name of ['saveActivity','saveStarter']) {
      const original = relay.store[name].bind(relay.store);
      relay.store[name] = row => {
        const key = row.id ?? row.session;
        try {
          original(row);
          this.changes.push([name,key,'saved']);
        } catch (error) {
          this.changes.push([name,key,'failed']);
          throw error;
        }
      };
    }
  }
  snapshot() {
    const store = this.relay.store;
    const rows = (table, order) => store.sql.all('SELECT * FROM '+table+' ORDER BY '+order).map(r=>({
      ...r,data:typeof r.data === 'string' ? r.data : Array.from(new Uint8Array(r.data)),
    }));
    return {activities:rows('activities','id'),starters:rows('starters','session'),queued:this.queue.length,
      changes:this.changes.splice(0),delivery:this.delivery.splice(0),wakes:this.wakes.splice(0),cost:this.times.splice(0)};
  }
  seed(input) {
    const {store} = this.relay;
    this.relay.rateLimits.clear(); this.queue.length = 0; this.clock = epoch;
    for (const name of ['activity_failure','starter_failure']) store.run('DROP TRIGGER IF EXISTS '+name);
    for (const name of ['activities','starters','sessions','devices','users','views','meta']) store.run('DELETE FROM '+name);
    for (const [name,role] of [['a','mobile'],['b','mobile'],['desktop','desktop']]) {
      store.run('INSERT INTO sessions VALUES (?,?,?,?)',hash(name),owner,role,epoch+86400*300);
    }
    store.saveDevice(owner,{id:'desktop',session:hash('desktop'),platform:'macOS',name:'Synthetic desktop',
      receivedAt:epoch,seq:1,snapshot:{schemaVersion:1,generatedAt:epoch,
        providers:[{id:'demo',name:'Demo',state:'ready',updatedAt:epoch,windows:[]}],
        sessions:[{providerID:'demo',phase:'working',title:'Synthetic task',since:epoch-3}]}});
    for (const row of input.activities ?? []) {
      const phone=row.phone??'a';
      store.run('INSERT INTO activities VALUES (?,?,?,?)',id(phone,row.id),owner,hash(phone),
        row.raw ?? JSON.stringify({token:'b'.repeat(64),createdAt:epoch-900,sentAt:epoch-180,
          sentKey:'old',needsPush:false,ext:{old:true},...row.data}));
    }
    for (const row of input.starters ?? []) {
      store.run('INSERT INTO starters VALUES (?,?,?)',hash(row.phone??'a'),owner,row.raw ?? JSON.stringify(row.data));
    }
    this.relay.pushConfigured=input.push!==false;
    this.status=input.status??503;
    this.frozen=input.frozen!==false;
    this.changes.length=0; this.delivery.length=0; this.wakes.length=0; this.times.length=0;
  }
  async fetch(req) {
    const path=new URL(req.url).pathname;
    if(path==='/_seed') {this.seed(await req.json());return Response.json(true);}
    if(path==='/_burst') {
      const {mode,count}=await req.json();
      const addresses={rotation:'/v1/push-to-start',same:'/v1/push-to-start',health:'/health'};
      if(!Object.hasOwn(addresses,mode)||count>150) throw Error('Unknown burst fixture');
      const receipts=[];
      for(let i=0;i<count;i++) {
        const token=mode==='same'?'d':i%2?'e':'a';
        const request=new Request('https://example.invalid'+addresses[mode],{method:mode==='health'?'GET':'POST',
          headers:{authorization:'Bearer fixture-a','content-type':'application/json'},
          body:mode==='health'?undefined:JSON.stringify({pushToken:token.repeat(64)})});
        const response=await super.fetch(request);
        receipts.push([response.status,await response.text()]);
      }
      await this.relay.settle();
      return Response.json(receipts);
    }
    if(path==='/_metrics') {
      await this.relay.settle();
      return Response.json({reads:this.relay.store.reads,writes:this.relay.store.writes});
    }
    if(path==='/_state') return Response.json(this.snapshot());
    if(path==='/_fault') {
      const {action, target} = await req.json(),{store}=this.relay;
      store.run('DROP TRIGGER IF EXISTS activity_failure');store.run('DROP TRIGGER IF EXISTS starter_failure');
      if(action==='activity') {
        if(!['one','two','current','new'].includes(target)) throw Error('Invalid fixture activity');
        store.run("CREATE TRIGGER activity_failure BEFORE INSERT ON activities WHEN NEW.id='"+id('a',target)+"' BEGIN SELECT RAISE(ABORT,'fixture'); END");
      }
      if(action==='starter') store.run("CREATE TRIGGER starter_failure BEFORE INSERT ON starters BEGIN SELECT RAISE(ABORT,'fixture'); END");
      return Response.json(true);
    }
    if(path==='/_clock') {
      const {offset,status}=await req.json();this.clock=epoch+offset;this.status=status??503;
      return Response.json(true);
    }
    if(path==='/_flush') {
      while(this.queue.length) await this.queue.shift()();
      await this.relay.settle();
      return Response.json(true);
    }
    const store=this.relay.store,reads=store.reads,writes=store.writes;
    const res=await super.fetch(req);
    this.times.push([store.reads-reads,store.writes-writes]);
    return res;
  }
}
