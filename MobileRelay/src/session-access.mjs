// Decisions are ordered so background reads can check validity without extending a session.
export const SIGN_IN = 0, WRONG_ROLE = 1, CURRENT = 2, RENEW = 3, CHECK_DESKTOP = 4;
const YEAR = 365 * 86400, RENEW_WITHIN = 30 * 86400;

export const jsSessionAccess = {
  expiresAt: now => now + YEAR,
  access(row, required, now) {
    if (!row || row.expires <= now) return SIGN_IN;
    if (required && row.role !== required) return WRONG_ROLE;
    if (row.expires - now < RENEW_WITHIN) return row.role === 'desktop' ? CHECK_DESKTOP : RENEW;
    return CURRENT;
  },
};

function roleCode(role) {
  if (!role) return 0;
  if (role === 'mobile') return 1;
  if (role === 'desktop') return 2;
  return 3;
}

export function wasmSessionAccess(getExports) {
  return {
    expiresAt(now) {
      return typeof now === 'number' ? getExports().session_expires_at(now) : jsSessionAccess.expiresAt(now);
    },
    access(row, required, now) {
      if (!row) return SIGN_IN;
      const wanted = roleCode(required);
      // SQLite REAL columns in restored files may still contain TEXT or BLOBs.
      // The direct Store API also accepts arbitrary legacy role names.
      if (typeof row.expires !== 'number' || typeof now !== 'number' || wanted === 3)
        return jsSessionAccess.access(row, required, now);
      return getExports().session_access(row.expires, now, roleCode(row.role), wanted);
    },
  };
}
