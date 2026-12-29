import { readFileSync } from 'node:fs';
export default new WebAssembly.Module(readFileSync(new URL('./relay.wasm', import.meta.url)));
