"""Check the archived comparison on disk. Does not launch either app."""
import csv
import hashlib
import itertools
import json
import re
import struct
import sys
from datetime import date
from html.parser import HTMLParser
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE.parent
MANIFEST = json.loads((HERE / "provenance.json").read_text(encoding="utf-8"))
REPORT = (BASE / "ui.md").read_text(encoding="utf-8")


def rows(name):
    with (HERE / (name + ".tsv")).open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


class Gallery(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.images = []
        self.anchors = set()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            assert attrs["id"] not in self.anchors, attrs["id"]
            self.anchors.add(attrs["id"])
        if "href" in attrs:
            self.links.append(attrs["href"])
        if tag == "img":
            assert attrs["alt"].strip(), attrs["src"]
            self.images.append(attrs["src"])
            self.links.append(attrs["src"])


def links_and_captures():
    gallery = Gallery()
    gallery.feed((HERE / "index.html").read_text(encoding="utf-8"))
    gallery.close()
    links = re.findall(r"\]\(([^()]+)\)", REPORT)
    for folder, urls in ((BASE, links), (HERE, gallery.links)):
        for url in urls:
            filename, _, target = url.partition("#")
            if not filename:
                assert target in gallery.anchors, url
                continue
            location = folder / filename
            assert location.exists(), url
            if target:
                assert re.fullmatch("L[0-9]+", target), url
                size = len(location.read_text(encoding="utf-8").splitlines())
                assert 0 < int(target[1:]) <= size, url
    for table, lines in itertools.groupby(REPORT.splitlines(), lambda line: line.startswith("|")):
        if table:
            assert len(set(line.count("|") for line in lines)) == 1
    files = {p.name for p in HERE.glob("*.png")}
    captures = rows("captures")
    assert len(captures) == len(files) == MANIFEST["pairedPNGs"] == 67
    assert files == set(gallery.images) == {r["filename"] for r in captures}
    assert files == {Path(link).name for link in links if link.endswith(".png")}
    for item in captures:
        name = item["filename"]
        raw = (HERE / name).read_bytes()
        assert raw.startswith(b"\x89PNG\r\n\x1a\n"), name
        assert hashlib.sha256(raw).hexdigest() == item["output_sha256"], name
        width, height = struct.unpack(">II", raw[16:24])
        assert (width, height) == (int(item["output_px_w"]), int(item["output_px_h"])), name
        panels = []
        for side in ("left", "right"):
            # Original NSView bitmaps were captured at 2x, with crops in points.
            w = int(item[side + "_px_w"]) // 2
            h = int(item[side + "_px_h"]) // 2
            x, y, *crop = map(int, item[side + "_crop_pt"].split(","))
            pw, ph = crop or [w - x, h - y]
            assert 0 <= x < x + pw <= w and 0 <= y < y + ph <= h, name
            panels.append((pw, ph))
        scale = int(item["output_scale"])
        assert width == (10 + sum(p[0] for p in panels)) * scale, name
        assert height == (44 + max(p[1] for p in panels)) * scale, name
    print(f"PNG {len(files)}, Markdown links {len(links)}, gallery links {len(gallery.links)}")


def synthetic_inputs():
    for label, total in [("A", 1200), ("B", 2100)]:
        folder = HERE / "fixtures" / label
        values = {}
        for source in (folder / "codex/sessions").glob("*.jsonl"):
            data = [json.loads(line) for line in source.read_text(encoding="utf-8").splitlines()]
            day = date.fromisoformat(data[0]["timestamp"][:10])
            usage = data[-1]["payload"]["info"]["total_token_usage"]
            assert usage["input_tokens"] >= usage["cached_input_tokens"]
            assert day not in values
            values[day] = usage["input_tokens"] + usage["output_tokens"]
        assert sum(values.values()) == total
        assert values[max(values)] == 1200
        assert (max(values) - min(values)).days == (0 if label == "A" else 10)
        assert sum(n for d, n in values.items() if (max(values) - d).days < 7) == 1200
        source = folder / "claude/projects/Example/claude-sample.jsonl"
        claude = json.loads(source.read_text(encoding="utf-8"))["message"]["usage"]
        assert sum(claude.values()) == 200
    print("A and B synthetic totals, calendar separation and 7-day subset verified")


def measurements():
    views = rows("measurements")
    assert len(views) == 255
    index = {(r["fixture"], r["engine"], r["view"]): r for r in views}
    assert len(index) == len(views)
    for row in views:
        extent = float(row["document_h"]) + float(row["top_inset"]) - float(row["scroll_h"])
        assert float(row["max_scroll"]) == max(0, extent), row
    for w, h in [(980, 680), (840, 560)]:
        for engine, content, inset in [("Swift", h, 0), ("Rust", h - 52, 92)]:
            row = index["A", engine, f"usage-{w}-{content}-en-dark-100"]
            assert (float(row["frame_w"]), float(row["frame_h"])) == (w, h)
            assert float(row["scroll_h"]) - float(row["top_inset"]) == h - 52 - inset
    controls = rows("controls")

    def coordinate(fixture, view, kind, label):
        matches = [r for r in controls if
                   (r["fixture"], r["view"], r["kind"], r["label"]) == (fixture, view, kind, label)]
        assert len(matches) == 1, (fixture, view, label)
        return float(matches[0]["y_from_top"])

    for screen, y in [("projects30", 1044), ("sessionsall", 1045)]:
        assert coordinate("B", screen + "-980-680-en-dark-100", "text", "Orion") == y
    for label in ("Projects", "Sessions", "Usage"):
        assert coordinate("A", "overview-840-508-en-dark-100", "button", label) == 451
    charts = [float(c["y_from_top"]) for c in controls
              if c["view"] == "today-840-508-en-dark-100" and c["fixture"] == "A"
              and c["kind"] == "other" and float(c["height"]) == 84]
    assert charts == [261, 400]
    assert float(index["A", "Rust", "today-840-508-en-dark-100"]["scroll_h"]) - charts[-1] == 16
    heights = rows("text-fit")
    assert len(heights) == 147
    assert sum(int(r["direct_text_count"]) for r in heights) == 8138
    assert not any(int(r["count_needing_over_1pt"]) for r in heights)
    assert sum(MANIFEST["fixturePNGs"].values()) == 443
    print(f"Window states {len(views)}, control frames {len(controls)}, text-fit runs {len(heights)}")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run without -O to enable assertions")
    links_and_captures()
    synthetic_inputs()
    measurements()
