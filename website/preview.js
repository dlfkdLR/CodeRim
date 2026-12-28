(() => {
  'use strict';
  const byId = id => document.getElementById(id);
  const root = document.documentElement;
  const original = root.lang;
  const rows = [...byId('catalog').children].map(node => ({
    node,
    label: node.querySelector('strong').textContent + ' ' + node.querySelector('code').textContent,
    paid: node.dataset.paid === '1',
  }));
  const translations = [...document.querySelectorAll('[data-alt]')].map(node => [node, node.textContent]);
  const params = new URL(location.href).searchParams;
  const read = name => {
    try { return localStorage.getItem('coderim-site-' + name); } catch { return null; }
  };
  const theme = read('theme');
  root.dataset.theme = theme || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
  let language = params.get('lang') || original;
  if (!['ko', 'en'].includes(language)) language = original;
  const t = (ko, en) => language === 'ko' ? ko : en;
  const field = byId('filter');
  const paid = byId('paid');
  let matcher;

  function filter() {
    const text = field.value.trim().toLowerCase();
    if (matcher) {
      matcher.coderim_query(Number(paid.checked));
      for (const c of text) matcher.coderim_key(c.codePointAt(0));
    }
    const result = rows.filter(row => {
      if (matcher) {
        for (const c of row.label) matcher.coderim_value(c.codePointAt(0));
        return matcher.coderim_matches(Number(row.paid));
      }
      return (!paid.checked || row.paid) && row.label.toLowerCase().includes(text);
    });
    byId('matches').textContent = result.length + ' / ' + rows.length;
    byId('empty').hidden = result.length > 0;
    byId('catalog').replaceChildren(...result.map(row => row.node));
  }

  function render() {
    root.lang = language;
    document.title = t('CodeRim · Rust 시험판 안내', 'CodeRim · Rust preview guide');
    for (const [node, first] of translations) {
      node.textContent = language === original ? first : node.dataset.alt;
    }
    byId('switch').textContent = t('English', '한국어');
    byId('switch').lang = t('en', 'ko');
    byId('switch').href = t('preview-en.html', 'preview.html');
    byId('stable').href = 'index.html?lang=' + language + '#download';
    field.placeholder = t('서비스 이름 또는 ID 검색', 'Search by name or ID');
    filter();
  }

  byId('switch').addEventListener('click', event => {
    if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey ||
        event.shiftKey || event.altKey) return;
    event.preventDefault();
    language = t('en', 'ko');
    const url = new URL(location.href);
    url.searchParams.set('lang', language);
    try { history.replaceState(null, '', url); } catch { /* file preview */ }
    render();
  });
  field.addEventListener('input', filter);
  paid.addEventListener('change', filter);
  byId('search').hidden = false;
  paid.parentElement.hidden = false;
  render();

  // A packaged preview includes the compiled Rust matcher. The checked-in
  // pages also work as local files and when Wasm is disabled by policy.
  root.dataset.filter = 'local';
  const module = document.body.dataset.matcher;
  if (module && location.protocol !== 'file:' && typeof WebAssembly === 'object') {
    window.coderimFilterReady = (async () => {
      try {
        const response = await fetch(module, { mode: 'same-origin', credentials: 'omit' });
        if (!response.ok) return;
        const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
        matcher = instance.exports;
        filter();
        root.dataset.filter = 'rust';
      } catch {
        matcher = undefined;
        filter();
      }
    })();
  }
})();
