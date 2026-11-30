export class HTTPError extends Error {
  constructor(status, code) { super(code); this.status = status; }
}
export function requireValue(condition, code = 'invalid_request') {
  if (!condition) throw new HTTPError(400, code);
}
const states = new Set(['ready', 'partial', 'stale', 'loading', 'disabled', 'unavailable', 'needsAuth', 'accessDenied', 'unsupported']);
const phases = new Set(['working', 'waiting', 'idle', 'unavailable']);
const needsTextCleanup = /[\p{Cc}\p{Cf}\p{Cs}]/u;
function text(value, maximum) {
  if (typeof value !== 'string') return '';
  if (value.length <= maximum && value.trim() === value && !needsTextCleanup.test(value)) return value;
  return value.replace(/[\p{Cc}\p{Cf}]/gu, '').trim().slice(0, maximum).toWellFormed();
}
const timestamp = v => Number.isFinite(v) && v >= 0 && v <= 4102444800 ? v : null;
const percent = v => Number.isFinite(v) && v >= 0 && v <= 100 ? v : null;
const tokens = v => Number.isSafeInteger(v) && v >= 0 ? v : null;
// Desktops post on change and send a heartbeat every five minutes (longer when the
// relay is busy). The default allows two missed normal heartbeats; each desktop
// also retains the longer window advertised during critical mode.
export const ONLINE_WINDOW = 660;
// A provider reading older than this shows as stale.
export const READING_AGE = 300;
export const defaultPreferences = () => ({ providerIDs: [] });
export function preferences(input) {
  requireValue(Array.isArray(input?.providerIDs) && input.providerIDs.length <= 100);
  requireValue(input.providerIDs.every(id => typeof id === 'string' && /^[a-z0-9-]{1,48}$/.test(id)));
  requireValue(new Set(input.providerIDs).size === input.providerIDs.length);
  return { providerIDs: input.providerIDs };
}
const jsSnapshotSanitizer = {
  header(version, providers, generated, now) {
    if (version !== 1 || !Array.isArray(providers) || providers.length > 100) return 0;
    return timestamp(generated) !== null && Math.abs(now - generated) <= 120 ? 2 : 1;
  },
  provider(validID, knownState, windows, today, updated) {
    if (!validID || !knownState || !Array.isArray(windows) || windows.length > 2) return 0;
    const a = windows[0], b = windows[1];
    return 1 | ((tokens(today) !== null) << 1) | ((timestamp(updated) !== null) << 2)
      | ((percent(a?.remainingPercent) !== null) << 3) | ((timestamp(a?.resetsAt) !== null) << 4)
      | ((percent(b?.remainingPercent) !== null) << 5) | ((timestamp(b?.resetsAt) !== null) << 6);
  },
  session(knownProvider, knownPhase, since) {
    return knownProvider && knownPhase ? 1 | ((timestamp(since) !== null) << 1) : 0;
  },
};

// Desktop reports repeat the same one or two quota-window labels across
// providers. Reuse only normalized strings from this report.
function windowName(value, index, cache) {
  if (!cache) return text(value, 32);
  const slot = 2 * index;
  if (cache[slot] !== value) {
    cache[slot] = value;
    cache[slot + 1] = text(value, 32);
  }
  return cache[slot + 1];
}

// Reconstruct the allowlisted wire format; never forward prompts, paths or credentials.
export function sanitizeSnapshot(input, now, policy = jsSnapshotSanitizer) {
  const header = policy.header(input?.schemaVersion, input?.providers, input?.generatedAt, now);
  requireValue(header !== 0);
  requireValue(header === 2, 'invalid_timestamp');
  const ids = new Set();
  const windowNames = input.providers.length > 1 ? [undefined, '', undefined, ''] : undefined;
  const providers = input.providers.map(p => {
    const validID = typeof p.id === 'string' && /^[a-z0-9-]{1,48}$/.test(p.id) && !ids.has(p.id);
    const fields = policy.provider(validID, states.has(p.state), p.windows, p.todayTokens, p.updatedAt);
    requireValue(fields !== 0);
    ids.add(p.id);
    return {
      id: p.id, name: text(p.name, 32), state: p.state,
      windows: p.windows.map((w,i) => ({ name: windowName(w.name, i, windowNames),
        remainingPercent: fields & (8 << (2*i)) ? w.remainingPercent : null,
        resetsAt: fields & (16 << (2*i)) ? w.resetsAt : null })),
      todayTokens: fields & 2 ? p.todayTokens : null, localState: states.has(p.localState) ? p.localState : 'unavailable',
      updatedAt: fields & 4 ? p.updatedAt : null,
    };
  });
  requireValue(Array.isArray(input.sessions) && input.sessions.length <= 64);
  const sessions = input.sessions.map(s => {
    const fields = policy.session(ids.has(s.providerID), phases.has(s.phase), s.since);
    requireValue(fields !== 0);
    return { providerID: s.providerID, phase: s.phase, title: text(s.title, 60), since: fields & 2 ? s.since : null };
  });
  return { schemaVersion: 1, generatedAt: input.generatedAt, providers, sessions };
}
export function contentState(snapshot, prefs, receivedAt, now, onlineWindow = ONLINE_WINDOW, activitySessions) {
  const staleAt = receivedAt ? receivedAt + onlineWindow : now;
  const connection = !snapshot || now >= staleAt ? 'offline' : 'connected';
  const providers = prefs.providerIDs.map(id => snapshot?.providers.find(p => p.id === id)).filter(Boolean).map(p => ({
    ...p,
    state: (p.state === 'ready' || p.state === 'partial') && (!p.updatedAt || now - p.updatedAt > READING_AGE || p.windows.some(w => w.resetsAt && w.resetsAt <= now)) ? 'stale' : p.state,
  }));
  return sessionContent(snapshot, prefs, now, connection, staleAt, providers, activitySessions);
}

function sessionContent(snapshot, prefs, now, connection, staleAt, providers, activitySessions) {
  const rows = snapshot?.sessions ?? [];
  const state = { connection, updatedAt: snapshot?.generatedAt ?? now, staleAt, providers,
    sessions: [], additionalSessionCount: 0, workingCount: 0, waitingCount: 0, unavailableCount: 0 };
  if (Array.isArray(rows) && rows.length <= 1) {
    if (!(0 in rows)) return state;
    const row = rows[0];
    if (prefs.providerIDs.includes(row.providerID)) {
      state.sessions.push(row);
      state.workingCount = Number(row.phase === 'working');
      state.waitingCount = Number(row.phase === 'waiting');
      state.unavailableCount = Number(row.phase === 'unavailable');
    }
    return state;
  }
  if (prefs.providerIDs.length === 1 && activitySessions?.(rows, prefs.providerIDs[0], state)) return state;
  const rank = { waiting: 0, working: 1, idle: 2, unavailable: 3 };
  const all = rows.filter(s => prefs.providerIDs.includes(s.providerID))
    .sort((a,b) => rank[a.phase] - rank[b.phase] || (b.since ?? 0) - (a.since ?? 0));
  state.sessions = all.slice(0,2);
  state.additionalSessionCount = Math.max(0, all.length - 2);
  state.workingCount = all.filter(s => s.phase === 'working').length;
  state.waitingCount = all.filter(s => s.phase === 'waiting').length;
  state.unavailableCount = all.filter(s => s.phase === 'unavailable').length;
  return state;
}
export function activityPayload(state, now, event = 'update', { alert, attributes } = {}) {
  const payload = { aps: { timestamp: Math.floor(now), event, 'content-state': state, 'stale-date': Math.floor(state.staleAt) } };
  if (event === 'end') payload.aps['dismissal-date'] = Math.floor(now);
  // push-to-start (iOS 17.2+) needs the attributes type and an alert.
  if (attributes) { payload.aps['attributes-type'] = 'CodeRimActivityAttributes'; payload.aps.attributes = attributes; }
  if (alert) payload.aps.alert = { title: text(alert.title, 60), body: text(alert.body, 160) };
  // Reserve space for the ActivityAttributes and APNs envelope under the 4 KB ceiling.
  requireValue(new TextEncoder().encode(JSON.stringify(payload)).length <= 3800, 'activity_too_large');
  return payload;
}

// The full catalog stays in the relay. Each drilldown level has at most three choices.
const nameOrder = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });
const compareProviderNames = (a, b) => nameOrder.compare(a.name, b.name) || a.id.localeCompare(b.id);
export function eligibleProviders(device, prefs) {
  const list = device?.snapshot?.providers ?? [];
  // A large saved selection otherwise scans the entire preference list once per provider.
  if (Array.isArray(list) && list.length >= 32 && Array.isArray(prefs.providerIDs) && prefs.providerIDs.length >= 32) {
    const selected = new Set(prefs.providerIDs);
    return list.filter(p => selected.has(p.id));
  }
  return list.filter(p => !prefs.providerIDs.length || prefs.providerIDs.includes(p.id));
}
function splitCatalog(list) {
  const size = Math.ceil(list.length / 3);
  return Array.from({ length: Math.ceil(list.length / size) }, (_, i) => list.slice(i * size, (i + 1) * size));
}
function historyFor(view, deviceID) {
  return view?.providerHistory?.[deviceID] ?? { pinned: [], recent: [] };
}
function advancedView(devices, view, deviceID, providerID, remember = false) {
  const history = Object.fromEntries(devices.filter(d => view?.providerHistory?.[d.id]).map(d => [d.id, view.providerHistory[d.id]]));
  if (remember && providerID) {
    const previous = historyFor(view, deviceID);
    history[deviceID] = { pinned: previous.pinned, recent: [providerID, ...previous.recent.filter(id => id !== providerID)].slice(0, 3) };
  }
  return { deviceID, providerID, providerHistory: history, pickerVersion: view?.pickerVersion,
    revision: (view?.revision ?? 0) + 1 };
}
function catalogPicker(device, list, view, current, now, quickPicker, catalogRange, groupIDsOnly, pickerTap) {
  const history = historyFor(view, device.id);
  const pinned = history.pinned.filter(id => list.some(p => p.id === id));
  const phase = id => {
    if (now >= device.receivedAt + (device.onlineWindow ?? ONLINE_WINDOW)) return undefined;
    const sessions = (device.snapshot?.sessions ?? []).filter(s => s.providerID === id);
    return sessions.some(s => s.phase === 'waiting') ? 'waiting' : sessions.some(s => s.phase === 'working') ? 'working' : undefined;
  };
  const option = p => ({ id: p.id, name: p.name, isPinned: pinned.includes(p.id), phase: phase(p.id) });
  const result = { mode: view?.pickerMode === 'all' ? 'all' : 'quick', groups: [], canGoBack: false,
    isCurrentPinned: pinned.includes(current?.id), canPinCurrent: Boolean(current && (pinned.includes(current.id) || pinned.length < 3)) };
  if (result.mode === 'quick') {
    // A tap consumes the open state and group IDs. Its response builds the new visible
    // shortcuts after the view is saved. Avoid ranking the old screen's shortcuts twice.
    // Irregular restored rows still pass through the ordinary projection and its errors.
    const sessions = device.snapshot?.sessions ?? [];
    if (pickerTap && Array.isArray(history.recent) && Array.isArray(sessions)
        && typeof device.receivedAt === 'number' && typeof (device.onlineWindow ?? ONLINE_WINDOW) === 'number'
        && !list.includes(null) && !list.includes(undefined) && !sessions.includes(null) && !sessions.includes(undefined)) return result;
    if (quickPicker) {
      const online = !(now >= device.receivedAt + (device.onlineWindow ?? ONLINE_WINDOW));
      const options = quickPicker(list, pinned, history.recent, current, online ? (device.snapshot?.sessions ?? []) : []);
      if (options) return { ...result, options };
    }
    const active = [...list].sort((a, b) => (phase(a.id) === 'waiting' ? 0 : phase(a.id) === 'working' ? 1 : 2) - (phase(b.id) === 'waiting' ? 0 : phase(b.id) === 'working' ? 1 : 2));
    const ids = [...new Set([...pinned, ...history.recent, current?.id, ...active.map(p => p.id)])];
    result.options = ids.map(id => list.find(p => p.id === id)).filter(Boolean).slice(0, 3).map(option);
    return result;
  }
  result.canGoBack = true;
  const path = view?.pickerPath ?? [];
  const sortByName = () => [...list].sort(compareProviderNames);
  // A small catalog is already a leaf even if an older view still has a group path.
  if (list.length <= 3 && Array.isArray(path)) {
    result.options = sortByName().map(option);
    return result;
  }
  const range = catalogRange?.(list.length, path);
  if (range) {
    const order = !groupIDsOnly && catalogRange.order?.(device.id, list, compareProviderNames);
    if (range.width === 0) {
      const leaf = order
        ? Array.from(order.subarray(range.start, range.start + range.length), i => list[i])
        : sortByName().slice(range.start, range.start + range.length);
      result.options = leaf.map(option);
      return result;
    }
    // A navigation action only checks group IDs. Sorting display names cannot
    // change these IDs. Keep the normal collation for unusual restored records.
    const onlyIDs = groupIDsOnly && list.every(p => typeof p?.id === 'string' && typeof p.name === 'string');
    const sorted = order || onlyIDs ? undefined : sortByName();
    result.options = [];
    for (let offset = 0; offset < range.length; offset += range.width) {
      const id = [...path, result.groups.length].join('.');
      const count = Math.min(range.width, range.length - offset);
      const first = range.start + offset;
      if (onlyIDs) { result.groups.push({ id }); continue; }
      const last = first + count - 1;
      result.groups.push({ id, firstName: (order ? list[order[first]] : sorted[first]).name,
        lastName: (order ? list[order[last]] : sorted[last]).name, count });
    }
    return result;
  }
  let catalog = sortByName();
  for (const index of path) {
    if (catalog.length <= 3) break;
    catalog = splitCatalog(catalog)[index] ?? [];
  }
  if (catalog.length > 3) {
    result.options = [];
    result.groups = splitCatalog(catalog).map((items, i) => ({ id: [...path, i].join('.'),
      firstName: items[0].name, lastName: items.at(-1).name, count: items.length }));
  } else result.options = catalog.map(option);
  return result;
}
// Each display has one source. Matching provider names never imply matching accounts.
export function desktopState(devices, prefs, view, now, quickPicker, focusedIndex, activitySessions, catalogRange, readingPolicy, details) {
  return displayState(devices, prefs, view, now, { quickPicker, focusedIndex, activitySessions, catalogRange, readingPolicy, details });
}
function displayState(devices, prefs, view, now, { quickPicker, focusedIndex, activitySessions, catalogRange, groupIDsOnly, pickerTap, readingPolicy, details }) {
  const device = focusedIndex !== undefined ? devices[focusedIndex]
    : devices.find(d => d.id === view?.deviceID) ?? devices.find(d => d.receivedAt + (d.onlineWindow ?? ONLINE_WINDOW) > now) ?? devices[0];
  const list = eligibleProviders(device, prefs);
  const provider = list.find(p => p.id === view?.providerID) ?? list[0];
  const selection = { providerIDs: provider ? [provider.id] : [] };
  const reading = readingPolicy?.(device, provider, now);
  if (details) {
    details.eligible = list;
    details.nextChange = reading?.nextChange;
  }
  const state = reading
    ? sessionContent(device?.snapshot, selection, now, reading.connection, reading.staleAt, reading.providers, activitySessions)
    : contentState(device?.snapshot, selection, device?.receivedAt ?? 0, now, device?.onlineWindow, activitySessions);
  state.focus = { deviceID: device?.id ?? '', deviceName: device?.name ?? 'No device', platform: device?.platform ?? 'macOS',
    deviceIndex: device ? devices.indexOf(device) + 1 : 0, deviceCount: devices.length,
    providerIndex: provider ? list.indexOf(provider) + 1 : 0, providerCount: list.length };
  const pageCount = Math.ceil(list.length / 3);
  const focusedPage = Math.floor(Math.max(0, state.focus.providerIndex - 1) / 3);
  const page = Math.min(Math.max(0, pageCount - 1), Math.max(0, view?.deviceID === device?.id && Number.isSafeInteger(view?.pickerPage) ? view.pickerPage : focusedPage));
  state.providerPicker = { isOpen: Boolean(view?.pickerOpen && view?.deviceID === device?.id && list.length > 1), page, pageCount,
    options: list.slice(page * 3, page * 3 + 3).map(p => ({ id: p.id, name: p.name })) };
  // An explicit capability prevents an older app from labeling shortcuts as catalog pages.
  if (view?.pickerVersion === 2 && view?.pickerMode !== 'legacy' && device) {
    Object.assign(state.providerPicker, catalogPicker(device, list, view?.deviceID === device.id ? view : {}, provider, now, quickPicker, catalogRange, groupIDsOnly, pickerTap));
  }
  state.viewRevision = view?.revision ?? 0;
  return state;
}
const TOGGLE = 0, PAGE = 1, ALL = 2, BACK = 3, GROUP = 4, PIN = 5;
const OPEN_QUICK = 0, CLOSE_QUICK = 1, LEGACY_PAGE = 2, CATALOG_ROOT = 3,
  CATALOG_PARENT = 4, QUICK_PARENT = 5, CHILD_GROUP = 6, ADD_PIN = 7, REMOVE_PIN = 8;
const pickerAxes = ['provider-picker', 'provider-page', 'provider-all', 'provider-back', 'provider-group', 'provider-pin'];
const pickerErrors = ['picker_closed', 'group_unavailable', 'provider_unavailable', 'pin_limit'];

// The portable JS entry point and the shipping Wasm module share the same decision interface.
// Access is 0 when closed, 1 for the legacy pager, and 2 for an open version-2 picker.
function jsPickerAction(action, access, position, count, direction) {
  if (action === TOGGLE) return Math.floor(Math.max(0, position - 1) / 3) * 16 + (access ? CLOSE_QUICK : OPEN_QUICK);
  if (action === PAGE && access) return Math.min(count - 1, Math.max(0, position + direction)) * 16 + LEGACY_PAGE;
  if (access < 2) return -1;
  if (action === ALL) return CATALOG_ROOT;
  if (action === BACK) return position ? CATALOG_PARENT : QUICK_PARENT;
  if (action === GROUP) return position ? CHILD_GROUP : -2;
  if (!position) return -3;
  if (position === 2) return REMOVE_PIN;
  return count < 3 ? ADD_PIN : -4;
}

function changePicker(action, decide, current, view, next, devices, prefs, direction, pickerVersion, groupID) {
  const picker = current.providerPicker;
  const access = picker.isOpen ? (view?.pickerVersion === 2 ? 2 : 1) : 0;
  const path = view?.pickerPath ?? [];
  let position = 0, count = 0, history, pinned;
  switch (action) {
    case TOGGLE: position = current.focus.providerIndex; break;
    case PAGE: position = picker.page; count = picker.pageCount; break;
    case BACK: if (access === 2) position = Number(Boolean(path.length)); break;
    case GROUP: if (access === 2) position = Number(picker.groups?.some(group => group.id === groupID) ?? false); break;
    case PIN:
      if (access === 2 && next.providerID) {
        history = historyFor(view, next.deviceID);
        const allowed = eligibleProviders(devices.find(d => d.id === next.deviceID), prefs);
        pinned = history.pinned.filter(id => allowed.some(p => p.id === id));
        position = pinned.includes(next.providerID) ? 2 : 1;
        count = pinned.length;
      }
      break;
  }
  // The high bits carry an optional page, the low four bits identify the view edit.
  // A historical oversized collection can exceed the signed Wasm result.
  const select = Math.max(position, count) <= 0x07ffffff ? decide : jsPickerAction;
  const plan = select(action, access, position, count, direction);
  if (plan < 0) throw new HTTPError(400, pickerErrors[-plan - 1]);
  const edit = plan % 16, page = Math.floor(plan / 16);
  if (edit === OPEN_QUICK || edit === CLOSE_QUICK) return { ...next, pickerVersion, pickerOpen: edit === OPEN_QUICK,
    pickerMode: 'quick', pickerPath: [], pickerPage: page };
  if (edit === LEGACY_PAGE) return { ...next, pickerOpen: true, pickerMode: 'legacy', pickerPage: page };
  const opened = { ...next, pickerOpen: true, pickerMode: view.pickerMode, pickerPath: path };
  if (edit === CATALOG_ROOT) return { ...opened, pickerMode: 'all', pickerPath: [] };
  if (edit === CATALOG_PARENT || edit === QUICK_PARENT) {
    return { ...opened, pickerMode: edit === CATALOG_PARENT ? 'all' : 'quick', pickerPath: path.slice(0, -1) };
  }
  if (edit === CHILD_GROUP) return { ...opened, pickerMode: 'all', pickerPath: groupID.split('.').map(Number) };
  opened.providerHistory[next.deviceID] = { recent: history.recent,
    pinned: edit === ADD_PIN ? [...pinned, next.providerID] : pinned.filter(id => id !== next.providerID) };
  return opened;
}

export function navigate(devices, prefs, view, axis, direction, now,
    { groupID, pickerVersion, quickPicker, catalogRange, pickerAction = jsPickerAction } = {}) {
  const action = pickerAxes.indexOf(axis);
  requireValue((axis === 'provider' || axis === 'device' || action >= 0) && [-1, 1].includes(direction));
  const current = displayState(devices, prefs, view, now, { quickPicker, catalogRange, groupIDsOnly: true, pickerTap: action >= 0 && pickerAction !== jsPickerAction });
  let deviceID = current.focus.deviceID, providerID = current.providers[0]?.id;
  const next = advancedView(devices, view, deviceID, providerID);
  if (action >= 0) return changePicker(action, pickerAction, current, view, next, devices, prefs, direction, pickerVersion, groupID);
  if (axis === 'device' && devices.length) {
    const index = (current.focus.deviceIndex - 1 + direction + devices.length) % devices.length;
    deviceID = devices[index].id;
    // Remember the last chosen service on that computer independently.
    const list = eligibleProviders(devices[index], prefs), recent = historyFor(view, deviceID).recent;
    providerID = recent.find(id => list.some(p => p.id === id)) ?? (list.some(p => p.id === providerID) ? providerID : list[0]?.id);
  } else if (axis === 'provider') {
    const providers = eligibleProviders(devices.find(d => d.id === deviceID), prefs);
    if (providers.length) providerID = providers[(current.focus.providerIndex - 1 + direction + providers.length) % providers.length].id;
  }
  return advancedView(devices, view, deviceID, providerID, axis === 'provider');
}
// Direct selection is tied to the computer and revision the phone actually showed.
export function selectProvider(devices, prefs, view, providerID, deviceID, now, quickPicker, catalogRange) {
  const current = displayState(devices, prefs, view, now, { quickPicker, catalogRange, groupIDsOnly: true });
  requireValue(typeof providerID === 'string' && deviceID === current.focus.deviceID, 'display_changed');
  const device = devices.find(d => d.id === deviceID);
  requireValue(eligibleProviders(device, prefs).some(p => p.id === providerID), 'provider_unavailable');
  return advancedView(devices, view, deviceID, providerID, true);
}
// Direct computer selection is bound to the phone's view revision by the route. Never accept an
// arbitrary computer ID from another account, and remember the last service on each computer.
export function selectDevice(devices, prefs, view, deviceID, now, quickPicker, catalogRange) {
  requireValue(typeof deviceID === 'string' && deviceID.length <= 64, 'device_unavailable');
  const device = devices.find(d => d.id === deviceID);
  requireValue(device, 'device_unavailable');
  const current = displayState(devices, prefs, view, now, { quickPicker, catalogRange, groupIDsOnly: true });
  const list = eligibleProviders(device, prefs);
  const recent = historyFor(view, deviceID).recent;
  const providerID = recent.find(id => list.some(p => p.id === id))
    ?? (list.some(p => p.id === current.providers[0]?.id) ? current.providers[0].id : list[0]?.id);
  return advancedView(devices, view, deviceID, providerID);
}
export function deviceLabel(body) {
  requireValue(body.platform === undefined || ['macOS', 'windows'].includes(body.platform));
  const platform = body.platform ?? 'macOS';
  return { platform, name: text(body.name, 24) || (platform === 'windows' ? 'Windows PC' : 'Mac') };
}
