// The released comparison uses JSON.stringify, so the order of stored object
// members matters. Check that order before comparing a normal, sanitized row.
const snapshotFields = ['schemaVersion', 'generatedAt', 'providers', 'sessions'];
const providerFields = ['id', 'name', 'state', 'windows', 'todayTokens', 'localState', 'updatedAt'];
const windowFields = ['name', 'remainingPercent', 'resetsAt'];
const sessionFields = ['providerID', 'phase', 'title', 'since'];

function hasFields(object, fields) {
  if (!object || typeof object !== 'object' || Array.isArray(object)) return false;
  let index = 0;
  for (const key in object) {
    if (key !== fields[index++]) return false;
  }
  return index === fields.length;
}

// Only a positive result skips the original comparison. A restored object with
// other keys, values or orders goes through the release's serialization rules.
export function wasmSnapshotEquality(getExports) {
  let api, numbers, used;
  function flush() {
    const equal = api.report_equal_numbers(used / 2);
    used = 0;
    return equal;
  }
  function add(before, after) {
    if (before !== null && typeof before !== 'number') return false;
    numbers[used++] = before ?? NaN;
    numbers[used++] = after ?? NaN;
    return used < numbers.length || flush();
  }

  return (previous, next) => {
    if (!hasFields(previous, snapshotFields) || previous.schemaVersion !== next.schemaVersion
        || !Array.isArray(previous.providers) || previous.providers.length !== next.providers.length
        || !Array.isArray(previous.sessions) || previous.sessions.length !== next.sessions.length) return false;

    api ??= getExports();
    if (!numbers || numbers.buffer !== api.memory.buffer)
      numbers = new Float64Array(api.memory.buffer, api.report_equality_buffer(), 128);
    used = 0;
    for (let i = 0; i < next.providers.length; i++) {
      const before = previous.providers[i], after = next.providers[i];
      if (!hasFields(before, providerFields) || before.id !== after.id || before.name !== after.name
          || before.state !== after.state || before.localState !== after.localState
          || !Array.isArray(before.windows) || before.windows.length !== after.windows.length
          || !add(before.todayTokens, after.todayTokens) || !add(before.updatedAt, after.updatedAt)) return false;
      for (let j = 0; j < after.windows.length; j++) {
        const prior = before.windows[j], window = after.windows[j];
        if (!hasFields(prior, windowFields) || prior.name !== window.name
            || !add(prior.remainingPercent, window.remainingPercent) || !add(prior.resetsAt, window.resetsAt)) return false;
      }
    }
    for (let i = 0; i < next.sessions.length; i++) {
      const before = previous.sessions[i], after = next.sessions[i];
      if (!hasFields(before, sessionFields) || before.providerID !== after.providerID || before.phase !== after.phase
          || before.title !== after.title || !add(before.since, after.since)) return false;
    }
    return used === 0 || flush();
  };
}
