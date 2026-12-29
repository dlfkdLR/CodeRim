import { DurableObject } from 'cloudflare:workers';
import { Relay } from './relay.mjs';
import { Store } from './store.mjs';
import { durableSQL } from './sql.mjs';
import { createAPNs } from './apns.mjs';
import { handle } from './http.mjs';
import { alarmScheduler } from './alarms.mjs';

export class RelayObject extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const enabled = Boolean(env.APPLE_TEAM_ID && env.APNS_KEY_ID && env.APNS_PRIVATE_KEY);
    const push = enabled ? createAPNs({
      teamID: env.APPLE_TEAM_ID, keyID: env.APNS_KEY_ID, privateKey: env.APNS_PRIVATE_KEY,
      bundleID: env.APPLE_BUNDLE_ID, environment: env.APNS_ENVIRONMENT,
    }) : async () => ({ status: 0 });
    this.relay = new Relay({
      store: new Store(durableSQL(ctx.storage)),
      pushConfigured: enabled, push,
      schedule: alarmScheduler(ctx.storage, { onSet: () => this.relay.alarmSet() }),
    });
  }
  async fetch(request) {
    const response = await handle(this.relay, request);
    if (this.relay.pending) this.ctx.waitUntil(this.relay.settle());
    else this.relay.count({ request: false });
    return response;
  }
  async alarm() { await this.relay.alarm(); }
}

export default {
  fetch(request, env) {
    if (new URL(request.url).protocol !== 'https:') return Response.json({ error: 'https_required' }, { status: 400 });
    return env.RELAY.get(env.RELAY.idFromName('relay')).fetch(request);
  },
};
