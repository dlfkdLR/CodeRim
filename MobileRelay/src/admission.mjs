import { HTTPError } from './model.mjs';

export const INCREMENT = 0, DENIED = 1, RESET = 2;
const BUSY = 2;

// A restored SQLite value may use TEXT or BLOB storage. Preserve the original JS comparisons.
function durableWindow(row, now, maximum) {
  if (!row || !(now < row.until)) return RESET;
  return row.count >= maximum ? DENIED : INCREMENT;
}

export class JSRateWindows extends Map {
  durable(row, now, maximum) { return durableWindow(row, now, maximum); }

  limit(key, maximum, period, now) {
    const bucket = this.get(key);
    if (!bucket || now >= bucket.until) this.set(key, { count: 1, until: now + period });
    else if (++bucket.count > maximum) throw new HTTPError(429, 'try_again_later');
    if (this.size > 10000) {
      for (const [k, v] of this) if (v.until <= now) this.delete(k);
      if (this.size > 10000) throw new HTTPError(503, 'busy');
    }
  }
}

export function wasmAdmission(module) {
  let api;
  const keys = [], indices = new Map();
  function getExports() { return api ??= new WebAssembly.Instance(module).exports; }
  return {
    // Relay's window collection is reset when the object is recreated.
    clear() { keys.length = 0; indices.clear(); api = undefined; },
    set(key, bucket) {
      const slot = indices.get(key);
      getExports().assign_window(slot ?? -1, bucket.count, bucket.until);
      if (slot === undefined) { indices.set(key, keys.length); keys.push(key); }
    },
    limit(key, maximum, period, now) {
      const engine = getExports();
      const slot = indices.get(key);
      const decision = engine.admit(slot ?? -1, now, maximum, period);
      if (slot === undefined) {
        indices.set(key, keys.length);
        keys.push(key);
      }
      const count = decision >>> 2;
      if (count) {
        // Rust stores each removed slot number in the vacated slot at the tail.
        const swaps = new Float64Array(engine.memory.buffer, engine.admission_base() + (keys.length - count) * 16, count * 2);
        for (let i = count - 1; i >= 0; i--) {
          const index = swaps[i * 2];
          const discarded = keys[index];
          const last = keys.pop();
          indices.delete(discarded);
          if (index !== keys.length) {
            keys[index] = last;
            indices.set(last, index);
          }
        }
      }
      switch (decision & 3) {
        case DENIED: throw new HTTPError(429, 'try_again_later');
        case BUSY: throw new HTTPError(503, 'busy');
      }
    },
    durable(row, now, maximum) {
      if (row && (typeof row.count !== 'number' || typeof row.until !== 'number'))
        return durableWindow(row, now, maximum);
      return getExports().durable_window(Boolean(row), now, row?.until ?? 0, row?.count ?? 0, maximum);
    },
  };
}
