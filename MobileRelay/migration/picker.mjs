// A compiled WebAssembly.Module is provided by the Worker module loader, or by
// the local replay. Instantiate lazily on the first quick-picker request.
export function lazyExports(module) {
  let exports;
  return () => (exports ??= new WebAssembly.Instance(module).exports);
}

export function wasmQuickPicker(module, getExports = lazyExports(module)) {
  let engine;
  return (list, pinned, recent, current, sessions) => {
    if (list.length > 100 || sessions.length > 64 || pinned.length > 3 || recent.length > 3) return null;
    if (!engine) {
      const { memory, picker_buffer, quick_pick } = getExports();
      const start = picker_buffer();
      // repr(C) byte arrays from quick_picker.rs; the standalone module never grows memory.
      const view = (n, len) => new Uint8Array(memory.buffer, start + n, len);
      engine = { preferred: view(0, 7), provider: view(7, 64), phase: view(71, 64),
        selected: view(135, 3), activity: view(138, 3), quick_pick };
    }
    const index = new Map(list.map((p, i) => [p.id, i]));
    if (index.size !== list.length) return null; // Older/corrupt snapshots retain the JS first-match rule.
    let preferred = 0;
    for (const id of [...pinned, ...recent, current?.id]) {
      if (index.has(id)) engine.preferred[preferred++] = index.get(id);
    }
    for (let i = 0; i < sessions.length; i++) {
      const s = sessions[i];
      engine.provider[i] = index.get(s.providerID) ?? 255;
      engine.phase[i] = s.phase === 'waiting' ? 2 : s.phase === 'working' ? 1 : 0;
    }
    const count = engine.quick_pick(list.length, preferred, sessions.length);
    if (count < 0 || count > 3) throw new RangeError('Invalid Rust quick-picker result');
    const options = [];
    for (let i = 0; i < count; i++) {
      const p = list[engine.selected[i]], phase = engine.activity[i];
      options.push({ id: p.id, name: p.name, isPinned: pinned.includes(p.id),
        phase: phase === 2 ? 'waiting' : phase === 1 ? 'working' : undefined });
    }
    return options;
  };
}

// Encode bounded group ordinals in low-to-high order. Older persisted paths
// with JS property keys still use the original array lookup and coercion.
export function wasmCatalogRange(getExports) {
  let locate;
  return (count, path) => {
    if (count > 100 || !Array.isArray(path) || path.length > 8) return undefined;
    let packed = 0;
    for (let i = 0; i < path.length; i++) {
      const index = path[i];
      if (!Number.isInteger(index) || index < 0 || index > 2) return undefined;
      packed |= (index + 1) << (i * 2);
    }
    locate ??= getExports().catalog_range;
    const result = locate(count, packed) >>> 0;
    if (result === 0xffffffff) return undefined;
    return { start: result & 127, length: (result >>> 7) & 127, width: result >>> 14 };
  };
}
