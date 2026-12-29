import { pure } from './bridge.mjs';
export const digest = value => pure.call('digest', value);
export const secret = () => pure.call('secret');
export const sealPairingGrant = (...args) => pure.call('seal', args);
export const openPairingGrant = (...args) => pure.call('open', args);
