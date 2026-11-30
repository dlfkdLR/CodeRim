const capacity = 1600; // 16 paired devices with 100 providers each.
const empty = [];

// Copy bounded labels instead of retaining a substring's entire parsed SQLite
// row. charCodeAt/fromCharCode also preserve lone UTF-16 surrogates in backups.
function own(value) {
  const units = new Array(value.length);
  for (let i = 0; i < units.length; i++) units[i] = value.charCodeAt(i);
  return String.fromCharCode(...units);
}

function sameIDs(plan, devices) {
  if (plan.lengths.length !== devices.length) return false;
  let offset = 0;
  for (let i = 0; i < devices.length; i++) {
    const list = devices[i].snapshot?.providers ?? empty;
    if (list.length !== plan.lengths[i]) return false;
    for (const p of list) if (p?.id !== plan.ids[offset++]) return false;
  }
  return true;
}

function project(plan, devices) {
  let reorder = !plan.sorted;
  // Only the final occurrence of each ID supplies its label. Read those labels
  // afresh; a quota-only update and a renamed superseded device need no new sort.
  for (const item of plan.first) {
    const name = devices[item.device].snapshot.providers[item.row].name;
    if (typeof name !== 'string' || name.length > 32) return;
    if (item.name !== name) { item.name = own(name); reorder = true; }
  }
  if (reorder) {
    plan.sorted = plan.first.slice().sort((a, b) => a.name.localeCompare(b.name));
  }
  return plan.sorted.map(item => ({ id: item.id, name: item.name }));
}

export function wasmProviderUnion(getExports) {
  let memory, address, lengths, input, winners, collect, cached, previousOwner;
  return (owner, devices) => {
    // One object serves many accounts. Build a plan only when it can plausibly
    // serve a second read. Interleaved accounts use the ordinary one-pass map.
    if (previousOwner !== owner) {
      const first = previousOwner === undefined;
      previousOwner = owner;
      cached = undefined;
      if (!first) return;
    }
    let count = 0;
    for (const d of devices) {
      const list = d.snapshot?.providers;
      if (list == null) continue;
      if (!Array.isArray(list)) { cached = undefined; return; }
      count += list.length;
    }
    if (count < 32 || count > capacity || devices.length > 16) { cached = undefined; return; }
    if (cached) {
      const result = sameIDs(cached, devices) ? project(cached, devices) : undefined;
      if (!result) cached = undefined;
      return result;
    }
    if (!memory) {
      const exports = getExports();
      memory = exports.memory;
      address = exports.provider_union_buffer();
      collect = exports.provider_union;
    }
    if (input?.buffer !== memory.buffer) {
      lengths = new Uint16Array(memory.buffer, address, 16);
      input = new Uint16Array(memory.buffer, address + 32, capacity);
      winners = new Uint16Array(memory.buffer, address + 32 + capacity * 2, capacity);
    }
    const ids = new Array(count), slots = new Map(), uniqueIDs = [];
    let index = 0;
    for (let d = 0; d < devices.length; d++) {
      const list = devices[d].snapshot?.providers ?? empty;
      lengths[d] = list.length;
      for (const p of list) {
        if (typeof p?.id !== 'string' || p.id.length > 48) return;
        let slot = slots.get(p.id);
        if (slot === undefined) {
          slot = slots.size;
          uniqueIDs.push(own(p.id));
          slots.set(p.id, slot);
        }
        input[index] = slot;
        ids[index++] = uniqueIDs[slot];
      }
    }
    const unique = collect(devices.length), first = new Array(unique);
    for (let i = 0; i < unique; i++) {
      first[i] = { device: winners[i] >>> 11, row: winners[i] & 2047, id: uniqueIDs[i] };
    }
    const plan = { ids, first, lengths: lengths.slice(0, devices.length) };
    const result = project(plan, devices);
    if (result) cached = plan;
    return result;
  };
}
