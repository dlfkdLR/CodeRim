import { Runtime, limits } from './bridge.mjs';

export const HEARTBEAT = limits.heartbeat;

// Host async boundary. No transaction spans a timer, alarm write or APNs call.
export class Relay {
  constructor({ store, push = async () => ({ status: 200 }), now = () => Date.now() / 1000,
    budgets, pollWait = 20000, schedule = () => {}, pushConfigured = true }) {
    Object.assign(this, { store, push, now, pollWait, schedule });
    this.engine = new Runtime(store.sql);
    this.call('init', { budgets, pushConfigured });
    this.queues = new Map();
    this.inflight = new Set();
    this.waiters = new Map();
    this.recovery = true;
  }
  call(op, args) { return this.engine.call(op, args, this.now(), true); }
  get usage() { return this.engine.usage; }
  count(options) { this.call('count', options); }
  level() { return this.call('level'); }
  alarmSet() { this.count({ request: false, writes: 1 }); }
  async alarm() {
    this.count();
    this.recovery = false;
    try { await this.tick(); await this.settle(); } finally { this.count({ request: false }); }
  }
  get pending() { return this.inflight.size ? Promise.all(this.inflight) : undefined; }
  async settle() {
    while (this.inflight.size) await this.pending;
    this.count({ request: false });
  }
  later(work) {
    const run = Promise.resolve().then(work).catch(() => {});
    this.inflight.add(run);
    run.then(() => this.inflight.delete(run));
  }
  enter(method, path, ip) {
    this.call('enter', { method, path, ip });
    if (this.recovery) {
      this.recovery = false;
      this.later(() => this.tick(undefined, { queue: 'recovery' }));
    }
  }
  async route(method, path, body, token, ip) {
    this.enter(method, path, ip);
    return this.dispatch(method, path, body, token, ip);
  }
  async dispatch(method, path, body, token, ip) {
    const plan = this.call('dispatch', { method, path, body, token, ip });
    if (plan.wait) {
      await this.wait(plan.wait);
      return this.call('poll', body);
    }
    if (plan.wake) for (const callback of this.waiters.get(plan.wake) ?? []) callback();
    if (plan.tick) this.later(() => this.tick(plan.tick));
    if (plan.schedule != null) await this.schedule(plan.schedule);
    return plan.body;
  }
  wait(id) {
    return new Promise(resolve => {
      const callbacks = this.waiters.get(id) ?? new Set();
      const wake = () => {
        clearTimeout(timer);
        callbacks.delete(wake);
        if (!callbacks.size) this.waiters.delete(id);
        resolve();
      };
      const timer = setTimeout(wake, this.pollWait);
      callbacks.add(wake);
      this.waiters.set(id, callbacks);
    });
  }
  serial(key, action) {
    const task = (this.queues.get(key) ?? Promise.resolve()).then(action);
    const done = task.catch(() => {});
    this.queues.set(key, done);
    done.then(() => { if (this.queues.get(key) === done) this.queues.delete(key); });
    return task;
  }
  tick(owner, { queue } = {}) {
    return this.serial(queue ?? owner ?? '*', () => this.pass(owner));
  }
  async pass(owner) {
    let due = Infinity;
    try {
      const now = this.now(), pass = this.call('pass', owner);
      const work = pass.updates.map(row =>
        this.serial('activity:' + row.session, () => this.updateActivity(row)).catch(() => now + 60));
      const starts = pass.starts.map(start => this.deliver(start));
      due = Math.min(pass.due ?? Infinity, ...await Promise.all([...work, ...starts]));
    } finally {
      due = Math.min(due, this.store.nextExpiry());
      if (Number.isFinite(due)) {
        try { await this.schedule(due); }
        catch (error) { this.recovery = true; throw error; }
      }
    }
  }
  async updateActivity({ id }) {
    const job = this.call('activity', id);
    return job.receipt ? this.deliver(job) : job.due ?? Infinity;
  }
  async deliver({ token, payload, priority, receipt }) {
    let response;
    try { response = await this.push(token, payload, { priority }); } catch {}
    return this.call('finish', { receipt, token, status: response?.status, reason: response?.reason }) ?? Infinity;
  }
}
