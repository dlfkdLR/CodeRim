// Legacy fixture surface, excluded from the Worker artifact.
import { Store as WorkerStore } from './worker-store.mjs';
export class Store extends WorkerStore {
  run(query, ...args) { return this.sql.run(query, ...args); }
  one(query, ...args) { return this.sql.all(query, ...args)[0]; }
  transaction(action) { return this.sql.transaction(action); }
}
for (const name of ['meta', 'saveMeta', 'user', 'saveUser', 'issue', 'auth', 'devices', 'saveDevice',
  'view', 'saveView', 'activities', 'activity', 'saveActivity', 'deleteActivity', 'starters', 'starter',
  'saveStarter', 'revoke', 'prune', 'activeDeviceCount']) {
  Store.prototype[name] = function (...args) { return this.runtime.call('store', [name, args]) ?? undefined; };
}
