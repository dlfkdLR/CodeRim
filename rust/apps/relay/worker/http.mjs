import { HTTPError, pure, limits } from './bridge.mjs';

const headers = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff' };
const reply = (status, value) => new Response(JSON.stringify(value), { status, headers });

async function readBody(request) {
  if (!request.body || request.method === 'GET' || request.method === 'HEAD') return '';
  const reader = request.body.getReader(), decoder = new TextDecoder();
  let data = '', length = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return data + decoder.decode();
      length += value.byteLength;
      if (length > limits.body) {
        await reader.cancel();
        throw new HTTPError(413, 'payload_too_large');
      }
      data += decoder.decode(value, { stream: true });
    }
  } finally { reader.releaseLock(); }
}

export async function handle(relay, request) {
  try {
    const { pathname: path, search } = new URL(request.url), { method, headers } = request;
    const ip = headers.get('cf-connecting-ip') ?? 'unknown';
    relay.enter(method, path, ip);
    const length = Number(headers.get('content-length') ?? 0);
    if (length > limits.body) await request.body?.cancel();
    pure.call('wire', { method, path, query: Boolean(search), length: Math.min(length, Number.MAX_SAFE_INTEGER) });
    const { body, token } = pure.call('decode', { data: await readBody(request),
      mime: headers.get('content-type'), authorization: headers.get('authorization') });
    return reply(200, await relay.dispatch(method, path, body, token, ip));
  } catch (error) {
    return error instanceof HTTPError ? reply(error.status, { error: error.message }) : reply(500, { error: 'internal_error' });
  }
}
