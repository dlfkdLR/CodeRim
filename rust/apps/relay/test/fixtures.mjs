import assert from 'node:assert/strict';
import { nodeSQL } from '../src/node-sql.mjs';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

export const now = 1768478400;
export const origin = 'https://relay.test';
globalThis.fetch = async () => { throw new Error('Test suite forbids network access'); };

async function implementation(base) {
  const { Store } = await import(base + '/store.mjs');
  const { Relay } = await import(base + '/relay.mjs');
  const { handle } = await import(base + '/http.mjs');
  return { Store, Relay, handle };
}

export const versions = {
  legacy: await implementation(process.env.RELAY_V1),
  rust: await implementation(new URL('../src', import.meta.url).href),
};

export function host(version, options = {}, db = ':memory:') {
  const { Store, Relay, handle } = versions[version];
  const sql = nodeSQL(db);
  const store = new Store(sql);
  const sent = [], scheduled = [];
  let clock = now, count = 0;
  const relay = new Relay({ store, now: () => clock, pollWait: 0, schedule: at => scheduled.push(at),
    push: async (token, payload, info) => { sent.push({ token, payload, info }); return { status: 200 }; },
    ...options });
  async function wire({ method, url, bearer, body }) {
    assert.equal(new URL(url).origin, origin);
    const headers = { 'content-type': 'application/json', 'cf-connecting-ip': 'synthetic-' + count++ };
    if (bearer) headers.authorization = 'Bearer ' + bearer;
    const request = new Request(url, { method, headers, body });
    const response = await handle(relay, request);
    assert.equal(response.headers.get('cache-control'), 'no-store');
    return { status: response.status, body: await response.json() };
  }
  async function route(method, path, input, bearer, expected = 200) {
    const body = input == null || method === 'GET' ? null : JSON.stringify(input);
    const response = await wire({ method, url: origin + path, bearer, body });
    assert.equal(response.status, expected, method + ' ' + path + ' returned ' + response.status);
    return response.body;
  }
  return { store, relay, sql, wire, route, sent, scheduled,
    set: n => { clock = n; }, advance: n => { clock += n; }, time: () => clock,
    close: async () => { await relay.settle(); sql.close(); } };
}

export function fixture(profile, name = 'snapshot') {
  return JSON.parse(readFileSync(join(process.env.RELAY_CLIENTS, profile + '-' + name + '.json'), 'utf8'));
}

export async function paired(c, label = 'Fixture') {
  const phone = (await c.route('POST', '/v1/accounts', {})).token;
  const pair = await c.route('POST', '/v1/pairing/start', { platform: 'macOS', name: label });
  const claim = await c.route('POST', '/v1/pairing/claim', pair, phone);
  const desktop = await c.route('POST', '/v1/pairing/poll', pair);
  assert.equal(claim.deviceID, desktop.deviceID);
  return { phone, pair, desktop };
}
