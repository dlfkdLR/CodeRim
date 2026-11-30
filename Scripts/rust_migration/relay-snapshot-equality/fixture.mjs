import { RelayObject } from 'ENTRY';
export { default } from 'ENTRY';
import { digest } from './src/crypto.mjs';
import { sanitizeSnapshot } from './src/model.mjs';

const epoch = 1804000000;
const desktop = 'fixture-desktop-snapshot', mobile = 'fixture-mobile-snapshot';

export class Fixture extends RelayObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.clock = epoch;
    this.relay.now = () => this.clock;
    if (this.relay.budget) this.relay.budget.now = this.relay.now;
    this.notifications = [];
    this.deadlines = [];
    const schedule = this.relay.schedule;
    this.relay.schedule = at => {
      this.deadlines.push(at);
      return schedule(at);
    };
    this.relay.pushConfigured = true;
    this.relay.push = async (token, payload, options) => {
      this.notifications.push({ token, payload, options });
      return { status: 200 };
    };
  }
  async seed(q) {
    const r = this.relay, s = r.store;
    await this.ctx.storage.deleteAlarm();
    s.run('DROP TRIGGER IF EXISTS snapshot_write_failure');
    for (const table of ['sessions','users','devices','views','activities','pairs','limits','starters','meta'])
      s.run('DELETE FROM ' + table);
    r.rateLimits.clear();
    r.seen.clear();
    r.recovery = false;
    this.notifications = [];
    this.deadlines = [];
    this.clock = epoch;
    for (const [token, role] of [[desktop,'desktop'],[mobile,'mobile']])
      s.run('INSERT INTO sessions VALUES (?,?,?,?)', digest(token), 'fixture-owner', role, epoch + 365 * 86400);
    s.saveUser('fixture-owner', { preferences: { providerIDs: [] }, dataFloor: 1 });
    s.saveDevice('fixture-owner', {
      id: 'desk', session: digest(desktop), platform: 'macOS', name: 'Synthetic Mac',
      snapshot: sanitizeSnapshot(q.body, epoch), receivedAt: q.receivedAt ?? epoch, seq: 5, onlineWindow: q.window ?? 660,
    });
    if (q.storedRaw !== undefined) {
      const data = JSON.parse(s.one("SELECT data FROM devices WHERE id='desk'").data);
      delete data.snapshot;
      // Keep restored numeric spellings, duplicate keys or member order exactly as supplied.
      s.run("UPDATE devices SET data=? WHERE id='desk'", JSON.stringify(data).slice(0, -1) + ',"snapshot":' + q.storedRaw + '}');
    }
    if (q.conflict) s.run("UPDATE devices SET data=json_set(data,'$.id','collision') WHERE id='desk'");
    if (q.active) s.run('INSERT INTO activities VALUES (?,?,?,?)', digest(mobile)+':activity', 'fixture-owner', digest(mobile),
      JSON.stringify({token:'e'.repeat(64),createdAt:epoch-20,manualUntil:epoch+1000,needsPush:true}));
  }
  state() {
    const sql = this.ctx.storage.sql;
    const tables = {};
    for (const table of ['devices','users','sessions','activities','views','pairs','starters'])
      tables[table] = sql.exec('SELECT * FROM '+table+' ORDER BY rowid').toArray();
    return tables;
  }
  counters() {
    const sql = this.relay.store.sql;
    return [sql.reads ?? 0, sql.writes];
  }
  async report(q, index = 0) {
    const get = q.method === 'GET';
    const res = await super.fetch(new Request('https://fixture.invalid/v1/snapshot', {
      headers: {authorization:'Bearer '+(get ? mobile : desktop), 'content-type':'application/json','CF-Connecting-IP':'fixture-'+index},
      method: get ? 'GET' : 'POST', body: get ? undefined : q.wire ?? JSON.stringify(q.body),
    }));
    await this.relay.settle();
    return { status: res.status, body: await res.json() };
  }
  async fetch(request) {
    const path = new URL(request.url).pathname;
    if (!path.startsWith('/_')) return super.fetch(request);
    const q = await request.json();
    if (path === '/_seed') { await this.seed(q); return Response.json(true); }
    if (path === '/_state') return Response.json({tables:this.state(), alarm:await this.ctx.storage.getAlarm()});
    if (path === '/_clock') { this.clock = epoch + q.offset; return Response.json(true); }
    if (path === '/_fault') {
      this.relay.store.run('DROP TRIGGER IF EXISTS snapshot_write_failure');
      if (q.enabled) this.relay.store.run("CREATE TRIGGER snapshot_write_failure BEFORE UPDATE OF data ON devices BEGIN SELECT RAISE(ABORT,'synthetic failed update'); END");
      return Response.json(true);
    }
    const before = this.counters();
    if (path === '/_burst') {
      this.relay.rateLimits.clear();
      let ok = 0;
      for (let i = 0; i < q.count; i++) {
        const input = q.alternate && i % 2 === 0 ? { ...q, wire:q.alternate } : q;
        if ((await this.report(input, i)).status === 200) ok++;
      }
      return Response.json({ok,work:this.counters().map((n,i)=>n-before[i])});
    }
    if (path === '/_report') {
      const result = await this.report(q);
      return Response.json({result,work:this.counters().map((n,i)=>n-before[i]),tables:this.state(),
        deadlines:this.deadlines.splice(0),notifications:this.notifications.splice(0),alarm:await this.ctx.storage.getAlarm()});
    }
    throw Error('Unknown fixture operation');
  }
}
