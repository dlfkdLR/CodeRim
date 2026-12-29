"""Publish local links to the historic and regenerated 67-panel contact sheets."""
from html import escape
from ui import read


def gallery(folder):
    headings = {
        1: "설정 창",
        10: "서비스와 한도",
        23: "분석과 검색",
        28: "서비스 추가와 계정",
        34: "창 외곽 기준",
        40: "한국어",
        44: "첫 실행과 작은 창",
        51: "기간과 목록",
        61: "공유·사이드바·계정",
        65: "빈 이력",
    }
    rows = read("captures")
    groups = []
    for i, row in enumerate(rows, 1):
        if i in headings:
            groups.append(f'<h2 id="group-{i}">{headings[i]}</h2>')
        src = row["filename"]
        old = "../../../macOS-recheck/ui/" + src
        key = src[:-4]
        caption = escape(row["label"])
        text = f'{row["left_legend"]} / {row["right_legend"].replace(" · 패키지 캡처", " · AppKit")}'
        alt = escape(f"{caption} — {text}")
        groups.append(f'''<article id="{key}">
<header><strong>{i:02d}　{caption}</strong>
<span><a href="{old}">이전 원본</a>　<a href="{src}">현재 원본</a></span></header>
<a class="after" href="{src}"><img loading="lazy" src="{src}" alt="변경 후 {alt}"></a>
<a class="before" href="{old}"><img loading="lazy" src="{old}" alt="변경 전 {caption}"></a>
</article>''')
    nav = "　".join(f'<a href="#group-{i}">{title}</a>' for i, title in headings.items())
    content = "\n".join(groups)
    page = '''<!doctype html>
<html lang="ko">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>CodeRim · macOS 화면 67쌍</title>
<style>
:root{color-scheme:light dark;font:16px/1.65 system-ui,sans-serif;--line:color-mix(in srgb,CanvasText 17%,Canvas)}
body{max-width:1200px;margin:0 auto;padding:1.4rem 4vw 6rem}
h1{font-size:clamp(1.8rem,4vw,2.9rem);line-height:1.2;letter-spacing:-.04em}
nav{line-height:2.15;margin-bottom:1rem} nav a{white-space:nowrap}
a{color:LinkText;text-underline-offset:3px}
div{position:sticky;top:0;z-index:1;padding:.65rem 0;background:Canvas;border-bottom:1px solid var(--line)}
label{display:inline-block;cursor:pointer;border:1px solid var(--line);border-radius:.6rem;padding:.4rem 1rem;margin-right:.5rem}
input{width:1rem;height:1rem;vertical-align:middle}
body:has(#previous:checked) .after,body:has(#current:checked) .before{display:none}
body:has(#previous:checked) label[for=previous],body:has(#current:checked) label[for=current]{background:Highlight;color:HighlightText}
h2,article{scroll-margin-top:6rem}
h2{font-size:1.4rem;margin:3rem 0 1rem}
article{margin:1rem 0 2rem;border:1px solid var(--line);border-radius:.75rem;overflow:hidden}
header{display:flex;flex-wrap:wrap;justify-content:space-between;gap:.5rem;padding:.65rem 1rem}
img{display:block;max-width:100%;height:auto;margin:auto}
</style>
<h1 id="top">CodeRim · macOS 화면 67쌍</h1>
<p>이전과 현재를 전환해 같은 위치에서 확인하세요. 그림의 좌우 설명은 각 비교 대상을 가리킵니다.
Swift 원본은 고정했습니다. Rust끼리 비교하는 장면에서는 양쪽 모두 다시 그렸습니다.</p>
<p><a href="../ui.md">검사 결과</a>　<a href="captures.tsv">비교판 기록</a>　<a href="measurements.tsv">창 치수</a>　<a href="readings.tsv">한도 181행</a></p>
<nav>__NAV__</nav>
<div role="radiogroup" aria-label="표시할 시점">
<input id="current" type="radio" name="version" checked><label for="current">현재</label>
<input id="previous" type="radio" name="version"><label for="previous">이전</label>
<a href="#top">맨 위로</a>
</div>
<main>
__CARDS__
</main>
</html>
'''
    (folder/"index.html").write_text(page.replace("__NAV__",nav).replace("__CARDS__",content))
