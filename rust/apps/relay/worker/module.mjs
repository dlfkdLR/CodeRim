// Wrangler loads this as a precompiled Wasm module. Node tests substitute
// a filesystem loader for this file only.
import module from './relay.wasm';
export default module;
