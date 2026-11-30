import { ONLINE_WINDOW, READING_AGE } from '../src/model.mjs';

// A restored value with different coercion or array semantics takes the original
// host path. The normal wire format permits zero to two window reset timestamps.
export function wasmFocusedReading(getExports) {
  let project, times;
  return (device, provider, now) => {
    const received = device?.receivedAt ?? 0;
    const window = device?.onlineWindow === undefined ? ONLINE_WINDOW : device.onlineWindow;
    if (!Number.isFinite(received) || !Number.isFinite(window) || !Number.isFinite(now)) return;
    const tracking = provider?.state === 'ready' || provider?.state === 'partial';
    let updated = 0, first = Infinity, second = Infinity;
    if (tracking) {
      updated = provider.updatedAt ?? 0;
      const windows = provider.windows;
      if (!Number.isFinite(updated) || !Array.isArray(windows) || windows.length > 2) return;
      if (windows.length) {
        if (!windows[0]) return;
        first = windows[0].resetsAt ?? Infinity;
        if (typeof first !== 'number') return;
        if (windows.length === 2) {
          if (!windows[1]) return;
          second = windows[1].resetsAt ?? Infinity;
          if (typeof second !== 'number') return;
        }
      }
    }
    if (!project) {
      const wasm = getExports();
      project = wasm.focused_reading;
      times = new Float64Array(wasm.memory.buffer, wasm.reading_times(), 2);
    }
    const flags = project(Boolean(device?.snapshot), tracking, received, window, now, updated, first, second, READING_AGE);
    return { connection: flags & 1 ? 'connected' : 'offline', staleAt: times[0], nextChange: times[1],
      providers: provider ? [{ ...provider, state: flags & 2 ? 'stale' : provider.state }] : [] };
  };
}
