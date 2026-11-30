export const EXPLICIT = 0, OFFER = 1, SESSION = 2, ORPHAN = 3;
export const KEEP = 0, REMOVE = 1, READ_OWNER = 2, SAVE_FLOOR = 3, PRESERVE_DEVICE = 4;

// Older SQLite backups can contain strings or other JSON values for a stored
// generation. Preserve JavaScript's original comparison on that path.
export function retirementAction(reason, conflict, device, reported, sequence, ownerLoaded, floor) {
  if (conflict) {
    if (reason === OFFER || reason === ORPHAN) return KEEP;
    if (reason === SESSION) return PRESERVE_DEVICE;
  }
  if (reason === OFFER && (!device || reported)) return KEEP;
  if (device && sequence > 0) {
    if (!ownerLoaded) return READ_OWNER;
    if (sequence > floor) return SAVE_FLOOR;
  }
  return REMOVE;
}
export function wasmExpiryPolicy(getExports) {
  return {
    retire(reason, conflict, device, reported, sequence, ownerLoaded, floor) {
      if (typeof sequence !== 'number' || typeof floor !== 'number')
        return retirementAction(reason, conflict, device, reported, sequence, ownerLoaded, floor);
      return getExports().retirement_action(reason, conflict, device, reported, sequence, ownerLoaded, floor);
    },
    next(pair, session) {
      if ((pair !== null && typeof pair !== 'number') || (session !== null && typeof session !== 'number'))
        return undefined;
      return getExports().next_retirement(pair ?? Infinity, session ?? Infinity);
    },
  };
}
