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

// Only decide for complete records with primitive fields. A different layout
// or value type keeps the release's serialization order and error behavior.
export function wasmSnapshotEquality(getExports) {
  let api, numbers, used, matched;
  function flush() {
    if (matched) matched = Boolean(api.report_equal_numbers(used / 2));
    used = 0;
  }
  function add(before, after) {
    if (before !== null && typeof before !== 'number') return false;
    if (!matched) return true;
    // JSON.stringify renders nonfinite numbers from restored rows as null.
    numbers[used++] = Number.isFinite(before) ? before : NaN;
    numbers[used++] = after ?? NaN;
    if (used === numbers.length) flush();
    return true;
  }

  return (previous, next) => {
    if (!hasFields(previous, snapshotFields) || previous.schemaVersion !== next.schemaVersion
        || !Array.isArray(previous.providers) || previous.providers.length !== next.providers.length
        || !Array.isArray(previous.sessions) || previous.sessions.length !== next.sessions.length) return undefined;

    api ??= getExports();
    if (!numbers || numbers.buffer !== api.memory.buffer)
      numbers = new Float64Array(api.memory.buffer, api.report_equality_buffer(), 128);
    used = 0;
    matched = true;
    for (let i = 0; i < next.providers.length; i++) {
      const before = previous.providers[i], after = next.providers[i];
      if (!hasFields(before, providerFields) || !Array.isArray(before.windows) || before.windows.length !== after.windows.length
          || !add(before.todayTokens, after.todayTokens) || !add(before.updatedAt, after.updatedAt)) return undefined;
      if (before.id !== after.id || before.name !== after.name || before.state !== after.state || before.localState !== after.localState) {
        if (typeof before.id !== 'string' || typeof before.name !== 'string' || typeof before.state !== 'string'
            || typeof before.localState !== 'string') return undefined;
        matched = false;
      }
      for (let j = 0; j < after.windows.length; j++) {
        const prior = before.windows[j], window = after.windows[j];
        if (!hasFields(prior, windowFields) || !add(prior.remainingPercent, window.remainingPercent)
            || !add(prior.resetsAt, window.resetsAt)) return undefined;
        if (prior.name !== window.name) {
          if (typeof prior.name !== 'string') return undefined;
          matched = false;
        }
      }
    }
    for (let i = 0; i < next.sessions.length; i++) {
      const before = previous.sessions[i], after = next.sessions[i];
      if (!hasFields(before, sessionFields) || !add(before.since, after.since)) return undefined;
      if (before.providerID !== after.providerID || before.phase !== after.phase || before.title !== after.title) {
        if (typeof before.providerID !== 'string' || typeof before.phase !== 'string' || typeof before.title !== 'string') return undefined;
        matched = false;
      }
    }
    if (used) flush();
    return matched;
  };
}
