// JSON fields keep their JavaScript type. An invalid numeric input becomes a
// nonnumeric sentinel at the Wasm boundary and projects to null in the report.
const number = value => typeof value === 'number' ? value : NaN;

export function wasmSnapshotSanitizer(getExports) {
  let exports;
  return {
    header(version, providers, generated, now) {
      exports ??= getExports();
      return exports.sanitize_header(version === 1, Array.isArray(providers) ? providers.length : -1, number(generated), now);
    },
    provider(validID, knownState, windows, today, updated) {
      const count = Array.isArray(windows) ? windows.length : -1;
      const a = count > 0 ? windows[0] : undefined;
      const b = count > 1 ? windows[1] : undefined;
      return exports.sanitize_provider(validID, knownState, count, number(today), number(updated),
        number(a?.remainingPercent), number(a?.resetsAt), number(b?.remainingPercent), number(b?.resetsAt));
    },
    session(knownProvider, knownPhase, since) {
      return exports.sanitize_session(knownProvider, knownPhase, number(since));
    },
  };
}
