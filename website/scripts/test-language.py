#!/usr/bin/env python3
"""Run the actual site in installed headless Chrome; no package installation."""
import argparse
import functools
from html import unescape
import http.server
import json
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading


DEFAULT_SITE = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--site', type=Path, default=DEFAULT_SITE)
parser.add_argument('--require-wasm', action='store_true')
args = parser.parse_args()
SITE = args.site.resolve(strict=True)
FIXTURE = r'''<!doctype html><meta charset="utf-8"><pre id="result">RUNNING</pre>
<iframe src="/index.html?lang=ko" width="1400" height="1000"></iframe>
<script>
document.querySelector('iframe').onload = () => {
  try {
    const w = document.querySelector('iframe').contentWindow, d = w.document;
    const $ = selector => d.querySelector(selector);
    const all = selector => [...d.querySelectorAll(selector)];
    const assert = (condition, message) => { if (!condition) throw new Error(message); };
    const files = new Set();
    const prefix = 'https://github.com/dlfkdLR/CodeRim/blob/main/';
    function links(language, count) {
      assert(d.documentElement.lang === language, 'document language');
      assert($('#preview-guide').href.endsWith('preview.html?lang=' + language), 'preview language');
      assert(all('.download-direct').every(link => link.href.includes('/v2.1.41/')), 'keep stable download links');
      assert(all('.provider-card').length === count, 'provider count');
      assert(all('.featured-brand').length === 5, 'featured count');
      const guides = all('a[href^="' + prefix + 'docs/"], [data-en-href]');
      assert(all('[data-doc]').length === 16 && all('[data-en-href]').length === 2, 'static guide coverage');
      for (const link of guides) {
        const path = link.href.slice(prefix.length);
        const korean = path.startsWith('docs/ko/') || path.endsWith('.ko.md');
        assert(korean === (language === 'ko'), language + ' destination: ' + path);
        files.add(path);
      }
      assert($('.provider-card .icon use').getAttribute('href') === '#i-arrow', 'card icon');
      assert($('.featured-brand .brand-glyph').style.getPropertyValue('--brand-mark'), 'brand artwork');
    }
    links('ko', 12);
    $('#show-all-providers').click();
    links('ko', w.CODERIM_PROVIDERS.length);
    $('#theme-toggle').click();
    $('[data-platform="windows"]').click();
    $('#terminal-pause').click();
    const track = $('#feature-track');
    track.scrollTo({left: 500, behavior: 'instant'});
    const trackPosition = track.scrollLeft;
    const styles = () => ['.provider-card', '.featured-brand', '[data-doc]'].map(selector => {
      const node = $(selector), style = w.getComputedStyle(node);
      return [node.className, style.display, style.fontFamily, style.fontWeight, style.color];
    });
    const before = JSON.stringify(styles());
    function switchTo(language, count) {
      $('[data-language="' + language + '"]').click();
      links(language, count);
      assert(d.documentElement.dataset.theme === 'dark', 'theme retained');
      assert($('[data-platform="windows"]').getAttribute('aria-selected') === 'true', 'platform retained');
      assert($('#show-all-providers').getAttribute('aria-expanded') === 'true', 'expansion retained');
      assert($('#terminal-pause').getAttribute('aria-pressed') === 'true', 'terminal pause retained');
      assert(track.scrollLeft === trackPosition, 'carousel position retained');
      assert(JSON.stringify(styles()) === before, 'classes and computed styles retained');
    }
    switchTo('en', w.CODERIM_PROVIDERS.length);
    switchTo('ko', w.CODERIM_PROVIDERS.length);
    $('[data-filter="local"]').click();
    $('#provider-search').value = 'codex';
    $('#provider-search').dispatchEvent(new w.Event('input'));
    for (const language of ['en', 'ko']) {
      switchTo(language, 1);
      assert($('#provider-search').value === 'codex', 'search retained');
      assert($('[data-filter="local"]').getAttribute('aria-pressed') === 'true', 'filter retained');
    }
    $('#clear-search').click();
    links('ko', w.CODERIM_PROVIDERS.length);
    document.querySelector('#result').textContent = 'PASS ' + JSON.stringify([...files]);
  } catch (error) { document.querySelector('#result').textContent = 'FAIL ' + error.stack; }
};
</script>'''


PREVIEW = r'''<!doctype html><meta charset="utf-8"><pre id="result">RUNNING</pre>
<iframe src="/preview.html?lang=ko" width="390" height="844"></iframe>
<!-- Hold the outer load event until the frame finishes async Wasm startup.
     Chrome --dump-dom does not wait for promises returned by onload. -->
<img hidden alt="" src="/__preview_pending__">
<script>
document.querySelector('iframe').onload = async () => {
  try {
    const w = document.querySelector('iframe').contentWindow, d = w.document;
    await w.coderimFilterReady;
    const $ = x => d.querySelector(x), all = x => [...d.querySelectorAll(x)];
    const assert = (ok, name) => { if (!ok) throw Error(name); };
    const search = text => {
      $('#filter').value = text;
      $('#filter').dispatchEvent(new w.Event('input'));
    };
    const ids = () => all('#catalog code').map(n => n.textContent).sort().join(' ');
    const buildNames = all('#builds dd').map(dd => dd.textContent);
    assert(d.documentElement.dataset.filter === '__ENGINE__', 'active filtering engine');
    assert(buildNames.length === 3 && buildNames.every(b => b.includes($('#version').textContent)), 'version');
    assert(all('#catalog li').length === 70 && all('#catalog em').length === 3, 'catalog and charges');
    assert(new Set(all('#catalog code').map(c => c.textContent)).size === 70, 'unique IDs');
    assert(d.documentElement.lang === 'ko' && $('h1').textContent.includes('시험판'), 'initial language');
    all('details').forEach(row => row.open = true);
    assert(d.documentElement.scrollWidth <= 390, 'mobile width in Korean');
    assert($('#catalog').innerText.includes('OAuth 클라이언트 ID') && $('#catalog').innerText.includes('비밀 액세스 키'), 'Korean fields');
    $('#paid').click();
    assert(ids() === 'azureopenai bedrock doubao', 'billing only');
    search('bedrock');
    assert(ids() === 'bedrock', 'combined filters');
    $('#switch').click();
    assert($('#paid').checked && ids() === 'bedrock' && d.documentElement.lang === 'en', 'billing retained');
    $('#switch').click();
    $('#paid').click();
    search('OPENcode');
    assert(ids() === 'opencode opencode-zen', 'OpenCode variants');
    $('#switch').click();
    assert($('#filter').value === 'OPENcode' && ids() === 'opencode opencode-zen', 'filter retained');
    assert($('h1').textContent.includes('preview') && $('#stable').href.endsWith('index.html?lang=en#download'), 'English');
    assert(all('details[open]').length === 4, 'disclosures retained');
    assert(d.documentElement.scrollWidth <= 390, 'mobile width in English');
    search('GeMiNi');
    assert(ids() === 'gemini gemini-cli' && $('#catalog').innerText.includes('Antigravity'), 'Gemini compatibility');
    assert($('#catalog').innerText.includes('OAuth client secret'), 'English fields');
    search('<unknown>');
    assert(!$('#empty').hidden && $('#matches').textContent === '0 / 70', 'empty results');
    search('');
    assert(all('#catalog li').length === 70 && $('#empty').hidden, 'restore full catalog');
    assert(all('script[src], link[href], img[src], a[href]').every(el =>
      new URL(el.src || el.href, w.location.href).origin === location.origin), 'local assets only');
    $('#switch').click();
    assert(d.documentElement.lang === 'ko' && $('#stable').href.endsWith('index.html?lang=ko#download'), 'back to Korean');
    document.querySelector('#result').textContent = 'PASS';
  } catch (error) { document.querySelector('#result').textContent = 'FAIL ' + error.stack; }
  finally { await fetch('/__preview_complete__'); }
};
</script>'''


PREVIEW = PREVIEW.replace('__ENGINE__', 'rust' if args.require_wasm else 'local')


STATIC = r'''<!doctype html><meta charset="utf-8"><pre id="result">RUNNING</pre>
<iframe src="/preview.html" sandbox="allow-same-origin" width="360" height="844"></iframe>
<iframe src="/preview-en.html" sandbox="allow-same-origin" width="360" height="844"></iframe>
<script>
window.onload = () => {
  for (const [i, frame] of [...document.querySelectorAll('iframe')].entries()) {
    const d = frame.contentDocument;
    if (d.documentElement.lang !== ['ko','en'][i] || d.documentElement.dataset.filter ||
        d.documentElement.scrollWidth > 360 ||
        !d.querySelector('h1').textContent.includes(['시험판','preview'][i]) ||
        !d.querySelector('#search').hidden ||
        !d.querySelector('#stable[href*="#download"]') ||
        d.querySelectorAll('#catalog li').length !== 70 ||
        d.querySelectorAll('#catalog em').length !== 3 ||
        d.querySelectorAll('#builds dd').length !== 3 ||
        !d.querySelector('#switch').href.endsWith(['preview-en.html','preview.html'][i]) ||
        !d.querySelector('#recovery').textContent.includes('Contents/MacOS/coderim-desktop" --recover') ||
        !d.querySelector('#recovery').textContent.includes('.\\CodeRim.exe --recover | Out-Host') ||
        !d.body.textContent.includes('Contents/Helpers/coderim-preview" doctor') ||
        !d.body.textContent.includes('.\\CodeRimCLI.exe doctor')) {
      document.querySelector('#result').textContent = 'FAIL static ' + i;
      return;
    }
  }
  document.querySelector('#result').textContent = 'PASS';
};
</script>'''
FIXTURES = {'/__language_test__': FIXTURE, '/__preview_test__': PREVIEW, '/__static_test__': STATIC}
preview_complete = threading.Event()


class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path in ('/__preview_pending__', '/__preview_complete__'):
            if self.path == '/__preview_complete__':
                preview_complete.set()
            else:
                # A hung frame must still fail the normal PASS assertion.
                preview_complete.wait(timeout=15)
            self.send_response(204)
            self.end_headers()
        elif self.path in FIXTURES:
            self.send_response(200)
            self.send_header('Content-Type', 'text/html; charset=utf-8')
            self.end_headers()
            self.wfile.write(FIXTURES[self.path].encode())
        else:
            super().do_GET()

    def log_message(self, *_):
        pass


chrome = shutil.which('google-chrome') or shutil.which('chromium')
if not chrome:
    chrome = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
assert Path(chrome).is_file(), 'Install Chrome/Chromium to run this browser regression'
with http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Handler, directory=SITE)) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    def run_fixture(name):
        with tempfile.TemporaryDirectory(prefix='coderim-site-test-') as profile:
            result = subprocess.run([
                chrome, '--headless', '--disable-gpu', '--no-first-run',
                f'--user-data-dir={profile}', '--dump-dom',
                *([] if name == 'preview' else ['--virtual-time-budget=3000']),
                f'http://127.0.0.1:{server.server_port}/__{name}_test__',
            ], capture_output=True, text=True, timeout=30, check=True)
        outcome = re.search(r'<pre id="result">(.*?)</pre>', result.stdout, flags=re.S)
        assert outcome, result.stdout
        return unescape(outcome.group(1))

    try:
        outcome = run_fixture('language')
        assert outcome.startswith('PASS '), outcome
        paths = json.loads(outcome[5:])
        for path in paths:
            assert (DEFAULT_SITE.parent / path).is_file(), f'Missing local guide: {path}'
        print(f'PASS: ko → en → ko, {len(paths)} guide paths, expanded/search/filter/theme/platform/pause/carousel/styles retained')
        outcome = run_fixture('preview')
        assert outcome == 'PASS', outcome
        print('PASS: preview at 390px, all 70 providers, 3 billing notices, 3 archives, aliases and language switch',
              'Rust Wasm' if args.require_wasm else 'local filter')
        outcome = run_fixture('static')
        assert outcome == 'PASS', outcome
        print('PASS: Korean and English at 360px with scripts disabled, offline recovery guide')
    finally:
        server.shutdown()
