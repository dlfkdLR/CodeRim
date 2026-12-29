#!/usr/bin/env python3
"""Make an offline viewer for the real 2x frame captures. No interpolation."""
import argparse
import csv
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
LABELS = {
    'A-1': '펼치기 1', 'A-2': '펼치기 2', 'A-3': '펼치기 3', 'B': '접기',
    'C': '카드 등장', 'D': '카드 교체', 'E': '도중에 다시 열기', 'F': '카드 해제',
    'G': '설정 호버', 'H': '90% 도착', 'I': '0% 도착', 'J': '새로고침', 'W': '반전 시간차'
}


def read(path):
    with path.open() as file:
        return {row['series']: row for row in csv.DictReader(file)}


def collect(reference, wall, target):
    images = target/'frames'
    images.mkdir(exist_ok=True, parents=True)

    def capture(path):
        data = path.read_bytes()
        assert data.startswith(b'\x89PNG\r\n\x1a\n')
        key = hashlib.sha256(data).hexdigest()[:24]
        dst = images/(key+'.png')
        if dst.exists():
            assert dst.read_bytes() == data
        else:
            dst.write_bytes(data)
        return 'frames/'+dst.name

    series = {}
    baseline = read(HERE.parents[2]/'macOS-recheck/motion/samples.csv')
    for root, table, previous in [(reference/'exact', read(reference/'results/timed.csv'), baseline),
                                  (wall/'live', read(wall/'results/wall.csv'), None)]:
        controlled = read(wall/'results/wall-clocked.csv')
        for case, row in table.items():
            if previous is None and row['stage'] != 'reopen':
                continue
            key = case.rsplit('-', 1)[0] if previous else 'W'
            group = series.setdefault(key, dict(name=LABELS[key], samples=[]))
            name = f"{case}-{row['stage']}-{row['requested_ms']}.png"
            prior = previous[case] if previous else controlled[case]
            assert row['swift_capture_ms'] == prior['swift_capture_ms']
            assert row['swift_capture_ms'] == row['rust_sample_ms']
            if previous is not None:
                old = root/'prior'/name
            else:
                old = wall/'wall_clocked/sw'/name
                assert (root/'rs'/name).read_bytes() == (wall/'wall_clocked/rs'/name).read_bytes()
            paths = [capture(file) for file in (root/'sw'/name, old, root/'rs'/name)]
            depth = ['본체 깊이 '+r[k]+'pt' for r,k in
                     ((row,'swift_depth'),(prior,'rust_depth' if previous else 'swift_depth'),(row,'rust_depth'))]
            if key in {'C','F'}:
                depth = ['카드 불투명도 '+(r[k] or '0') for r,k in
                         ((row,'swift_card_alpha'),(prior,'rust_card_alpha'),(row,'rust_card_alpha'))]
            if key in {'H','I'}:
                depth = ['확정값 '+row['rust_label'], '보간값 '+str(round(float(prior['rust_value']),1))+'%',
                         '확정값 '+row['rust_label']]
            values = [item.replace('.0000pt','pt').replace('.5000pt','.5pt') for item in depth]
            group['samples'].append(dict(id=key+'-'+row['requested_ms'], at=float(row['swift_capture_ms']),
                                         images=paths, labels=values))
    assert sum(len(v['samples']) for v in series.values()) == 98
    assert set(series) == set(LABELS)
    return series


PAGE = r'''<!doctype html>
<html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>노치 프레임 비교 · CodeRim</title>
<style>
*{box-sizing:border-box}
:root{font:16px/1.55 -apple-system,BlinkMacSystemFont,system-ui,sans-serif;color-scheme:light dark;--accent:#007869;--ink:#203036;--muted:#54656b;--paper:#f7f9f9;--line:#cbd6d7;--card:white}
@media(prefers-color-scheme:dark){:root{--accent:#64e2cd;--ink:#e3eded;--muted:#adc0c2;--paper:#161d20;--line:#35474b;--card:#1f292c}}
body{margin:0 auto;padding:clamp(12px,3vw,40px);max-width:1180px;background:var(--paper);color:var(--ink);word-break:keep-all}
header,.controls,nav,.time,footer{display:flex;align-items:center;gap:.6rem;flex-wrap:wrap}
header,footer{justify-content:space-between}
h1{margin:0;font-size:clamp(23px,3vw,34px);letter-spacing:-.04em}
h2{font-size:18px;margin:0}
p{margin:.45em 0 1em}
header small,.active,article:last-child h2,a{color:var(--accent)}
header small{font-weight:700;letter-spacing:.08em}
a{text-underline-offset:.2em}
nav{gap:.45em;margin:1.25em 0}
button{font:inherit;color:var(--ink);cursor:pointer;border:1px solid var(--line);border-radius:9px;padding:.4em .83em;background:var(--card)}
button[aria-pressed=true]{color:white;background:#046f62;border-color:#046f62}
button:disabled{opacity:.38;cursor:default}
button:focus-visible,a:focus-visible,input:focus-visible{outline:3px solid var(--accent);outline-offset:3px}
.controls{border-block:1px solid var(--line);padding:.95rem 0}
.time{min-width:10em;font-variant-numeric:tabular-nums;justify-content:space-between}
input{accent-color:var(--accent);flex:1;min-width:140px}
main{display:grid;gap:1rem;grid-template-columns:repeat(3,minmax(0,1fr));margin:1rem auto}
article{border-radius:16px;overflow:hidden;border:1px solid var(--line);background:var(--card)}
article>div{padding:.8rem 1.05rem}
.panel{position:relative;display:block;width:100%;aspect-ratio:1/1.39;overflow:hidden;background:#dce4e7}
img{position:absolute;right:0;top:50%;width:100%;height:auto;transform:translateY(-50%)}
footer,small,p,.hint{font-size:14px;color:var(--muted)}
.hint{font-variant-numeric:tabular-nums}
@media(max-width:700px){main{grid-template-columns:1fr}article{width:min(100%,365px);margin:auto}.time{width:100%}button{font-size:14px}}
</style>
<header><div><small>CODERIM　/　R5</small><h1>노치 프레임 비교</h1></div><a href="../ui/index.html">설정 화면 비교 ↗</a></header>
<nav aria-label="장면"></nav>
<div class="controls">
<button id="prev" aria-label="이전 표본">←</button>
<input type="range" min="0" max="7" step="1" id="frame" aria-label="프레임">
<button id="next" aria-label="다음 표본">→</button>
<div class="time" aria-live="polite"><b id="elapsed"></b><span id="counter" class="hint"></span></div>
</div>
<main></main>
<p id="note"></p>
<footer><span>캡처 시각을 기준으로 한 표본입니다. 각 프레임을 누르면 원본이 열립니다.</span><a href="timed.csv">90개 시각 측정표</a></footer>
<script>
"use strict";
const data = @SERIES@;
const get = id => document.getElementById(id);
const frame = get('frame'), buttons = {}, panels = [];
let key;
for (const [code, item] of Object.entries(data)) {
 const button = document.createElement('button');
 button.textContent = item.name;
 button.onclick = () => select(code,0);
 buttons[code] = button;
 document.querySelector('nav').append(button);
}
for (let i=0; i<3; i++){
 const panel = document.createElement('article');
 panel.innerHTML='<div><h2></h2><span class="hint"></span></div><a class="panel" target="_blank" rel="noopener"><img></a>';
 document.querySelector('main').append(panel);
 panels.push(panel);
}
function select(code, index) {
 if (!data[code]) return;
 key = code;
 const samples = data[key].samples;
 const previous = key !== "W";
 const titles = previous ? ["Swift", "이전 Rust", "현재 Rust"] : ["Swift 경과 시간", "Swift 고정 시계", "현재 Rust"];
 frame.max = String(samples.length-1);
 frame.value = index;
 const current = +frame.value;
 const point = samples[current];
 if (!point) return;
 for (const [k,b] of Object.entries(buttons)) b.setAttribute('aria-pressed', String(k === key));
 get('prev').disabled = current === 0;
 get('next').disabled = current === samples.length-1;
 get('counter').textContent = (current+1)+' / '+samples.length;
 get('elapsed').textContent = point.at.toFixed(1)+' ms';
 frame.setAttribute('aria-valuetext',data[key].name+' '+get('elapsed').textContent);
 for (const [i,p] of panels.entries()){
  p.querySelector('h2').textContent=titles[i];
  p.querySelector('.hint').textContent=point.labels[i];
  const img=p.querySelector('img');
  img.alt=titles[i]+' '+data[key].name+' '+get('elapsed').textContent;
  img.src=p.querySelector('a').href=point.images[i];
 }
 get('note').textContent = previous ?
  'Swift와 수정 전 Rust의 기록에 맞춰 현재 Rust를 다시 그렸습니다. 펼치기 1·2·3은 같은 조건에서 독립적으로 실행한 세 회차입니다.' :
  '반전 직후의 시간차를 확인하는 장면입니다. 같은 전환 간격과 캡처 시각에서 Swift의 실제 경과 시간과 고정 시계를 각각 비교합니다. 이 장면의 가운데 열에는 Swift 고정 시계 결과가 표시됩니다.';
 if (location.hash.slice(1)!==point.id) location.replace('#'+point.id);
}
function navigate(){
 for (const [k,g] of Object.entries(data)){
  const idx = g.samples.findIndex(p => p.id===location.hash.slice(1));
  if (idx>=0) { select(k,idx); return; }
 }
 select('H',2);
}
frame.oninput = () => select(key,+frame.value);
get('prev').onclick = () => select(key,+frame.value-1);
get('next').onclick = () => select(key,+frame.value+1);
window.addEventListener('hashchange',navigate);
navigate();
</script>
</html>'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=Path, help='motion.py run with --reference')
    parser.add_argument('wall', type=Path, help='motion.py run with --live')
    parser.add_argument('output', type=Path, help='results/visual containing timed.csv')
    args = parser.parse_args()
    if not __debug__:
        parser.error('Keep assertions enabled.')
    data = collect(args.reference, args.wall, args.output)
    payload = json.dumps(data, ensure_ascii=False, separators=(',',':')).replace('<', '\\u003c')
    (args.output/'index.html').write_text(PAGE.replace('@SERIES@', payload)+'\n')


if __name__ == '__main__':
    main()
