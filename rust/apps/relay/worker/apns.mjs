import { Buffer } from 'node:buffer';
import { pure } from './bridge.mjs';

export function createAPNs({ teamID, keyID, privateKey, bundleID, environment, fetcher = fetch }) {
  if (!privateKey) throw Error('APNs configuration is required');
  const config = { teamID, keyID, bundleID, environment };
  pure.call('apns', config);
  let key, cache;
  async function providerToken(request) {
    if (cache && request.issuedAt >= cache.at && request.issuedAt < cache.at + request.refreshAfter) return cache.token;
    if (!key) {
      const der = Buffer.from(privateKey.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, ''), 'base64');
      try { key = await crypto.subtle.importKey('pkcs8', der, { name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign']); }
      finally { der.fill(0); }
    }
    const signature = await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, key, Buffer.from(request.input));
    cache = { at: request.issuedAt, token: request.input + '.' + Buffer.from(signature).toString('base64url') };
    return cache.token;
  }
  return async (token, payload, { priority = 5 } = {}) => {
    const request = pure.call('apns', { ...config, token, priority }, Date.now() / 1000);
    const authorization = 'bearer ' + await providerToken(request);
    const response = await fetcher(request.url, {
      method: 'POST', headers: { ...request.headers, authorization }, body: JSON.stringify(payload),
      signal: AbortSignal.timeout(request.timeout), redirect: 'error',
    });
    let reason;
    try { reason = (await response.json()).reason; } catch {}
    return { status: response.status, reason };
  };
}
