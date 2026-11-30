// Offer state is shared by the receive and approval requests. The host keeps all
// QR material, bearer verification, cryptography, waiters and database writes.
export const POLL = 0, AFTER_WAIT = 1, CLAIM = 2;
export const EXPIRED = 0, WAIT = 1, PENDING = 2, DELIVER = 3, CHECK_SLOTS = 4, USED = 5;
export const INVALID = 0, KEEP = 1, WRAP = 2, STRIP = 3;

export const OPEN = 0, FULL = 1, INSPECT = 2;

export const jsPairing = {
  slots(usable, possible, limit) {
    return usable < limit ? OPEN : usable - possible >= limit ? FULL : INSPECT;
  },
  offer(command, verified, expires, now, owned) {
    if (!verified || expires <= now) return EXPIRED;
    if (command === CLAIM) return owned ? USED : CHECK_SLOTS;
    return owned ? DELIVER : command === POLL ? WAIT : PENDING;
  },
  grant(verified, sealed, hasPlain, samePlain) {
    if (!verified || (sealed && hasPlain && !samePlain)) return INVALID;
    return !sealed ? WRAP : hasPlain ? STRIP : KEEP;
  },
};

export function wasmPairing(getExports) {
  return {
    offer: (command, verified, expires, now, owned) => getExports().pairing_offer(command, verified, expires, now, owned),
    grant: (verified, sealed, hasPlain, samePlain) => getExports().pairing_grant(verified, sealed, hasPlain, samePlain),
    slots: (usable, possible, limit) => getExports().pairing_slots(usable, possible, limit),
  };
}
