// This local Durable Object calls the ordinary shipping handler for every GET,
// desktop upload and view change. SQLite edits model replacement of a backup.
import { RelayObject } from 'ENTRY';
export { default } from 'ENTRY';
import { digest } from './src/crypto.mjs';

const fixed = 1804000000;
export class Fixture extends RelayObject {
  constructor(context, env) {
    super(context, env);
    this.now = fixed;
    this.relay.now = () => this.now;
    if (this.relay.budget) this.relay.budget.now = this.relay.now;
  }

  seedAccount(owner, phone, prefix, snapshots) {
    const store = this.relay.store, expires = this.now + 31536000;
    store.run('INSERT INTO sessions VALUES(?,?,?,?)', digest('fixture-' + phone), owner, 'mobile', expires);
    store.saveUser(owner, { preferences: { providerIDs: [] } });
    for (const [i, snapshot] of snapshots.entries()) {
      const id = prefix + i, session = digest('fixture-' + id);
      store.run('INSERT INTO sessions VALUES(?,?,?,?)', session, owner, 'desktop', expires);
      store.saveDevice(owner, { id, session, name: id, platform: 'macOS', receivedAt: this.now, seq: i + 1, snapshot });
    }
  }

  ordinary({ path = '/v1/snapshot', method = 'GET', body, who = 'mobile' }) {
    return super.fetch(new Request('https://owned.invalid' + path, {
      method, body: body === undefined ? undefined : JSON.stringify(body),
      headers: { authorization: 'Bearer fixture-' + who, 'content-type': 'application/json' },
    }));
  }

  async fetch(req) {
    const path = new URL(req.url).pathname;
    if (!path.startsWith('/_')) return super.fetch(req);
    const data = await req.json(), relay = this.relay, store = relay.store;
    if (path === '/_seed') {
      for (const table of ['devices','sessions','users','meta','views','limits']) store.run('DELETE FROM ' + table);
      relay.rateLimits.clear();
      this.now = data.time ?? fixed;
      this.seedAccount('owned', 'mobile', 'desk-', data.devices);
      if (data.twin) this.seedAccount('other', 'other', 'peer-', data.devices);
      return Response.json(true);
    }
    if (path === '/_ordinary') {
      const response = await this.ordinary(data);
      await relay.settle();
      return Response.json({ status: response.status, body: await response.json() });
    }
    if (path === '/_restore') {
      const row = store.one('SELECT data FROM devices WHERE id=?', data.id);
      const restored = { ...JSON.parse(row.data), ...data.row };
      store.run('UPDATE devices SET data=? WHERE id=?', JSON.stringify(restored), data.id);
      return Response.json(true);
    }
    if (path === '/_batch') {
      relay.rateLimits.clear();
      const reads = store.reads, writes = store.writes;
      let count = 0;
      for (let i = 0; i < data.times; i++) {
        const response = await this.ordinary({ who: data.mode === 'alternate' && i % 2 ? 'other' : 'mobile' });
        if (response.status !== 200) throw Error(response.status + ' ' + await response.text());
        count += (await response.json()).availableProviders.length;
      }
      return Response.json({ count, reads: store.reads - reads, writes: store.writes - writes });
    }
    if (path === '/_rows') {
      const tables = ['devices','sessions','users','views'];
      return Response.json(tables.map(table => store.sql.all('SELECT * FROM ' + table + ' ORDER BY rowid')));
    }
    throw Error('Unknown fixture request');
  }
}
