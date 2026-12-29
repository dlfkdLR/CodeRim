import { Buffer } from 'node:buffer';
import { createCipheriv, createDecipheriv, hkdfSync, randomBytes } from 'node:crypto';
import module from './module.mjs';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });
const catalog = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });

export class HTTPError extends Error {
  constructor(status, code) { super(code); this.status = status; }
}
const failure = () => new HTTPError(500, 'internal_error');

// Crypto primitives only. Rust specifies and verifies material, lengths,
// nonces, context, byte encoding and the grant envelope.
function crypt(op, [material, nonce, input, ciphertext]) {
  const key = Buffer.from(hkdfSync('sha256', Buffer.from(material.secret), Buffer.from(material.salt),
    Buffer.from(material.info), 32));
  try {
    const iv = Buffer.from(nonce, 'base64url');
    const cipher = (op === 'seal' ? createCipheriv : createDecipheriv)('aes-256-gcm', key, iv);
    cipher.setAAD(Buffer.from(material.aad));
    if (op === 'seal') {
      const data = Buffer.concat([cipher.update(input, 'utf8'), cipher.final()]);
      return { ciphertext: data.toString('base64url'), tag: cipher.getAuthTag().toString('base64url') };
    }
    cipher.setAuthTag(Buffer.from(input, 'base64url'));
    const data = Buffer.concat([cipher.update(Buffer.from(ciphertext, 'base64url')), cipher.final()]);
    try { return decoder.decode(data); } finally { data.fill(0); }
  } finally { key.fill(0); }
}

function platform(sql, [op, args]) {
  switch (op) {
    case 'exec': sql.exec(args); return null;
    case 'all': return sql.all(args[0], ...args[1]);
    case 'run': sql.run(args[0], ...args[1]); return null;
    case 'counters': return [sql.writes, sql.reads];
    case 'random': return [...randomBytes(args)];
    case 'open': case 'seal': return crypt(op, args);
    case 'collate': {
      const [keys, natural] = args;
      return keys.map((_, i) => i).sort((i, j) => natural
        ? catalog.compare(keys[i][0], keys[j][0]) || keys[i][1].localeCompare(keys[j][1])
        : keys[i][0].localeCompare(keys[j][0]));
    }
    default: throw failure();
  }
}

export class Runtime {
  constructor(sql) {
    const { exports } = new WebAssembly.Instance(module, { platform: {
      invoke: (ptr, len) => {
        try { write(platform(sql, read(ptr, len))); return 1; }
        catch { return 0; } // Never report SQL text, keys or binding failures to requests.
      },
    } });
    const read = (ptr, len) => JSON.parse(decoder.decode(new Uint8Array(exports.memory.buffer, ptr, len)));
    function write(value) {
      const bytes = encoder.encode(JSON.stringify(value));
      const address = exports.reserve(bytes.length);
      if (!address) throw failure();
      // reserve may grow memory so take a fresh view each time.
      new Uint8Array(exports.memory.buffer, address, bytes.length).set(bytes);
      bytes.fill(0);
    }
    this.run = command => {
      write(command);
      const result = exports.execute();
      if (!result) throw failure();
      const reply = read(Number(result >> 32n), Number(result & 0xffffffffn));
      exports.reserve(0);
      if (reply.error?.status === 500) throw failure();
      return reply;
    };
    this.sql = sql;
  }

  call(op, args, now, atomic = false) {
    const action = () => this.run({ op, args, now, usage: this.usage });
    // Client errors still commit consumed rate limits. Storage exceptions
    // cross this transaction boundary and roll the whole transition back.
    const reply = atomic ? this.sql.transaction(action) : action();
    this.usage = reply.usage;
    if (reply.error) throw new HTTPError(reply.error.status, reply.error.code);
    return reply.result;
  }
}

export const pure = new Runtime();
export const limits = pure.call('limits');
