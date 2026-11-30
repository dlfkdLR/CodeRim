// Local workerd loads ESM modules separately. Include the same runtime source
// directory as the Wrangler entry without executing its Node build script.
import { readdir } from 'node:fs/promises';
import { join } from 'node:path';

export async function migrationWorkerModules(root) {
  const directory = join(root, 'migration');
  const entries = await readdir(directory, { withFileTypes: true });
  return entries.filter(entry => entry.isFile() && entry.name !== 'build.mjs'
    && (entry.name.endsWith('.mjs') || entry.name.endsWith('.wasm')))
    .map(({ name }) => ({
      path: join(directory, name),
      type: name.endsWith('.wasm') ? 'CompiledWasm' : 'ESModule',
    }));
}
