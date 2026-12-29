import { pure, limits } from './bridge.mjs';
export { HTTPError } from './bridge.mjs';
export const ONLINE_WINDOW = limits.online;
export const sanitizeSnapshot = (snapshot, now) => pure.call('sanitize', snapshot, now);
export const contentState = (snapshot, prefs, received, now, window) =>
  pure.call('content', [snapshot, prefs, received, window], now);
export const activityPayload = (state, now, event = 'update', opts) =>
  pure.call('payload', [state, event, opts], now);
export const desktopState = (devices, prefs, view, now) => pure.call('desktop', [devices, prefs, view], now);
export const navigate = (devices, prefs, view, axis, direction, now, opts) => pure.call('navigate',
  [devices, prefs, view, { axis, direction, expectedRevision: view.revision ?? 0, ...opts }], now);
export const selectProvider = (devices, prefs, view, providerID, deviceID, now) => pure.call('navigate',
  [devices, prefs, view, { axis: 'provider', expectedRevision: view.revision ?? 0, providerID, deviceID }], now);
