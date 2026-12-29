import { Runtime } from './bridge.mjs';

export class Store {
  constructor(sql) {
    this.sql = sql;
    this.runtime = new Runtime(sql);
    this.runtime.call('store', ['schema', []], 0, true);
  }
  get writes() { return this.sql.writes; }
  get reads() { return this.sql.reads; }
  nextExpiry() { return this.runtime.call('store', ['nextExpiry', []]) ?? Infinity; }
}
