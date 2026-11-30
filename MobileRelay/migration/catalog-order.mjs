// The host's ICU rules are authoritative, including ties between distinct IDs.
// Keep the last two device orderings per Durable Object. Every displayed object still comes
// from the current snapshot, including quota values and activity phases.
const maximum = 100, nameBytes = 64;
const simpleName = /^[A-Za-z0-9 ]{1,64}$/;
export function wasmCatalogOrder(getExports) {
  let latest, previous, buffer, keys, lengths, ordinals;

  function naturalOrder(list, compare) {
    if (!list.every(p => simpleName.test(p.name))) return;
    const wasm = getExports();
    if (buffer !== wasm.memory.buffer) {
      buffer = wasm.memory.buffer;
      const base = wasm.catalog_names_buffer();
      keys = new Uint8Array(buffer, base, maximum * nameBytes);
      lengths = new Uint8Array(buffer, base + keys.length, maximum);
      ordinals = new Uint8Array(buffer, base + keys.length + lengths.length, maximum);
    }
    for (let i = 0; i < list.length; i++) {
      const text = list[i].name, offset = i * nameBytes;
      lengths[i] = text.length;
      for (let j = 0; j < text.length; j++) keys[offset + j] = text.charCodeAt(j);
    }
    if (!wasm.catalog_names_order(list.length)) return;
    for (let i = 1; i < list.length; i++) {
      const a = ordinals[i - 1], b = ordinals[i];
      const order = compare(list[a], list[b]);
      if (order > 0 || (order === 0 && a > b)) return;
    }
    return ordinals.slice(0, list.length);
  }

  return (deviceID, list, compare) => {
    if (list.length < 16 || list.length > maximum || typeof deviceID !== 'string' || deviceID.length > 64) return;
    if (latest?.scope !== deviceID) {
      if (previous?.scope !== deviceID) {
        previous = latest;
        latest = {scope: deviceID};
        return;
      }
      [latest, previous] = [previous, latest];
    }
    const held = latest.index;
    if (held?.ids.length === list.length && list.every((p, i) =>
      p?.id === held.ids[i] && p.name === held.names[i])) return held.order;
    if (!list.every(p => typeof p?.id === 'string' && p.id.length <= 64 && typeof p.name === 'string' && p.name.length <= 128)) {
      latest.index = undefined;
      return;
    }
    let order = naturalOrder(list, compare);
    if (!order) {
      // Keep the exact object-array sort used by the public worker. ICU comparisons
      // involving mixed numeric scripts can produce a different traversal in
      // TypedArray.prototype.sort even when both algorithms are stable.
      const original = new Map(list.map((p, i) => [p, i]));
      if (original.size !== list.length) { latest.index = undefined; return; }
      order = Uint8Array.from([...list].sort(compare), p => original.get(p));
    }
    latest.index = { ids: list.map(p => p.id), names: list.map(p => p.name), order };
    return order;
  };
}
