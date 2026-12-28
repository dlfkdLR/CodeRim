"""Pair both isolated Rust runs with the historic references, then validate geometry."""
from pathlib import Path
from collections import defaultdict
import argparse
import csv
import json
import shutil
import struct
import subprocess
from ui import BEFORE, HERE, SCENES, read, sha, inputs
from ui_gallery import gallery


def table(path, header, rows):
    with path.open("w") as stream:
        output = csv.writer(stream, delimiter="\t", lineterminator="\n")
        names = header.split()
        output.writerow(names)
        for row in rows:
            assert len(row) == len(names), row
            output.writerow(row)


def dims(path):
    return struct.unpack(">II", path.read_bytes()[16:24])


def plates(work, target, originals):
    prior = read("captures")
    assert len(prior) == 67 and len(set(r["filename"] for r in prior)) == 67
    source_lines, provenance, repeated, refs = [], {}, {}, set()
    for row in prior:
        filename = row["filename"]
        before = BEFORE / filename
        assert sha(before) == row["output_sha256"]
        sides, again, hashes = [], [], []
        for side in ("left", "right"):
            source = inputs(row, side)
            crop = row[side + "_crop_pt"]
            density = 2
            if source:
                tag, basename = source
                path = work / "first" / tag / "images" / basename
                second = work / "second" / tag / "images" / basename
                repeated[(tag, basename)] = sha(path), sha(second)
                assert dims(path) == dims(second) == tuple(int(row[side + "_px_" + k]) for k in "wh")
                display = tag + "/" + basename
                again.append(second)
            else:
                assert side == "left"
                if originals:
                    path = originals / row["left_input"]
                    assert sha(path) == row["left_sha256"]
                    display = row["left_input"]
                    refs.add(display)
                else:
                    # The existing contact sheet already contains a cropped Swift image.
                    path = before
                    density = int(row["output_scale"])
                    coords = [int(v) for v in crop.split(",")]
                    w, h = (int(row["left_px_" + k]) // 2 for k in "wh")
                    w, h = coords[2:] if len(coords) == 4 else (w - coords[0], h - coords[1])
                    crop = f"0,44,{w},{h}"
                    display = "previous/" + filename
                again.append("-")
            legend = row[side + "_legend"].replace(" · 패키지 캡처", " · AppKit")
            sides.extend((legend, path, crop))
            hashes.extend((display, crop, sha(path)))
            if side == "left":
                left_scale = density
        source_lines.append([before.stem, row["label"], *sides, row["output_scale"], left_scale, *again, before])
        provenance[before.stem] = [filename, row["label"], *hashes, row["output_sha256"]]
    with (work / "shots.tsv").open("w") as stream:
        csv.writer(stream, delimiter="\t", lineterminator="\n").writerows(source_lines)
    builder = work / "plates"
    subprocess.run(["swiftc", "-O", HERE / "UIPlates.swift", "-o", builder], check=True)
    lines = subprocess.check_output([builder, work / "shots.tsv", target], text=True).splitlines()
    captures = []
    for line in lines:
        key, width, height, delta, previous = line.split("\t")
        name = provenance[key][0]
        path = target / name
        assert dims(path) == dims(BEFORE / name) == (int(width), int(height)), key
        captures.append([*provenance[key], width, height, delta, previous, sha(path)])
    assert len(captures) == 67 and {p.name for p in target.glob("*.png")} == {r[0] for r in captures}
    table(target / "captures.tsv",
          "filename label left_input left_crop_pt left_sha256 right_input right_crop_pt right_sha256 "
          "before_sha256 width_px height_px repeat_changed_px right_vs_before_changed_px output_sha256", captures)
    table(target / "repeat.tsv", "fixture input first_sha256 second_sha256 equal",
          [[*k, *v, int(v[0] == v[1])] for k,v in sorted(repeated.items())])
    byte_changes = [name for name, (a, b) in repeated.items() if a != b]
    pixel_changes = [row[0] for row in captures if int(row[-3]) != 0]
    assert len(repeated) == 72 and (not originals or len(refs) == 53)
    assert not byte_changes, f"Rust inputs varied across runs: {byte_changes}"
    assert not pixel_changes, f"Visible crops varied across runs: {pixel_changes}"
    return dict(pairs=len(captures), swiftReferencesChecked=len(refs), rustInputs=len(repeated),
                rustByteDifferences=len(byte_changes), pairPixelDifferences=sum(int(row[-3]) for row in captures),
                changedPairs=sum(int(r[-2]) > 0 for r in captures))


def measure(work, target):
    old = {(r["fixture"],r["view"]):r for r in read("measurements") if r["engine"] == "Rust"}
    views, controls, scroll, sheets, cards, sidebar = [], [], [], [], [], []
    geometry, content = {}, defaultdict(list)
    fields = defaultdict(list)
    old_side = {(r["view"],r["index"],r["engine"]):r for r in read("sidebar")}
    for tag in SCENES:
        first = work / "first" / tag / "run.tsv"
        second = work / "second" / tag / "run.tsv"
        assert first.read_bytes() == second.read_bytes(), f"Repeated AppKit measurements differ in {tag}"
        for row in csv.reader(first.open(), delimiter="\t", quoting=csv.QUOTE_NONE):
            if len(row) < 2:
                continue
            kind, view = row[:2]
            if kind == "VIEW":
                current = list(map(float,row[2:]))
                assert len(current) == 12
                prior = old.get((tag,view))
                before = [prior[key] for key in ("scroll_visible_w", "scroll_h", "document_h", "max_scroll")] if prior else [""]*4
                frame_w, frame_h, w, h, layout_h, x, y, sw, sh, vw, vh, dh = current
                geometry[(tag,view)] = (w,h)
                assert x+sw <= w+0.5 and y+sh <= layout_h+0.5
                delta = vh - float(before[1]) if prior else ""
                views.append([tag, view, frame_w, frame_h, w, h, layout_h, x, *before, vw, vh, dh, max(0,dh-vh), delta])
            elif kind == "ITEM":
                _, _, owner, item, x,y,w,h,need,button,label = row
                if item == "text":
                    fields[(tag,view)].append(float(need) - float(h))
                if owner == "sidebar" and item == "button" and tag == "A" and (view,"0","Swift") in old_side:
                    top = geometry[(tag,view)][1] - float(y) - float(h)
                    if top > 205:
                        continue
                    i = str(round(top/34))
                    base, previous = [old_side[(view,i,key)] for key in ("Swift","Rust")]
                    expected = float(base["y_from_top"]) + float(base["height"])/2
                    sidebar.append([view,i,label,expected,float(previous["y_from_top"])+float(previous["height"])/2,
                                    top+float(h)/2,top+float(h)/2-expected, x,w,h])
                if owner == "page":
                    content[(tag,view)].append(label)
                    if view.endswith("980-680-en-dark-100") or view.endswith("840-508-en-dark-100") or view.endswith("464-380-ko-light-150"):
                        if item in ("text","button") or (item=="other" and float(h) >= 24):
                            controls.append([tag,view,item,x,y,w,h,need,button,label])
            elif kind == "CARD":
                cards.append(row[1:])
            elif kind == "PANEL":
                sheets.append(row[1:])
            elif kind == "SCROLL":
                scroll.append([tag,*row[1:]])
    assert set(geometry) == set(old) | {("B", "seven-980-680-en-dark-100")}
    assert len(views) == len(old)+1 == 148
    assert all(gain == "" or gain >= 92 for gain in (view[-1] for view in views))
    assert len(sidebar) == 18 and max(abs(row[6]) for row in sidebar) <= 2
    assert all(float(row[2]) == float(row[3]) for row in scroll)
    assert all(max(fit) <= 1 for fit in fields.values())
    assert len([r for r in cards if r[0]=="picker-980-.png" and float(r[2])+float(r[4])<=420]) == 8
    def text(tag, name):
        return "\n".join(content[(tag,name + "-980-680-en-dark-100")])
    for scene in ("projects", "sessions"):
        assert all(label in text("B",scene) for label in ("Orion","Pegasus","Total 2,100 tokens","1.2K","900"))
    assert "1,200" in text("B","seven")
    assert all(x in text("A","usage") for x in ("600 · 50.0%", "400 · 33.3%", "200 · 16.7%", "40.0%"))
    assert all(x in text("A","nosearch") for x in ("No matching sessions","Orion","1,200"))
    private = text("A", "private-usage")
    assert "Sessions and search are hidden" in private and "Projects are hidden" in private
    assert "Orion" not in private and "No projects in this period." not in private
    table(target / "measurements.tsv", "fixture view frame_w frame_h content_w content_h layout_h sidebar_w "
          "before_visible_w before_visible_h before_doc_h before_max_scroll visible_w visible_h doc_h max_scroll height_gain", views)
    table(target / "controls.tsv", "fixture view kind x y width height text_fit_h button_fit_w label",controls)
    table(target / "text-fit.tsv", "fixture view labels over_1pt max_extra",
          [[*key,len(f),sum(x>1 for x in f),max(0,max(f))] for key,f in sorted(fields.items())])
    table(target / "sidebar.tsv", "view row label swift_mid_y before_mid_y after_mid_y delta_mid_y x width height", sidebar)
    table(target / "sheets.tsv", "image width height viewport_h document_h", sheets)
    table(target / "cards.tsv", "image x y width height action", cards)
    table(target / "scroll.tsv", "fixture image request_clamped actual maximum", scroll)
    return dict(rows=len(views), restored92pt=sum(row[-1] == 92 for row in views), textFields=sum(map(len,fields.values())),
                directTextClips=sum(x>1 for f in fields.values() for x in f), sidebarMaxCenterDelta=max(abs(row[6]) for row in sidebar))


if __name__=="__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path)
    parser.add_argument("--originals", type=Path, help="Read-only directory containing the original Swift off-screen images")
    args = parser.parse_args()
    work = args.work.resolve()
    destination = work / "results"
    destination.mkdir(exist_ok=True)
    data = measure(work,destination)
    data.update(plates(work,destination,args.originals))
    shutil.copyfile(work/"inputs.json", destination/"inputs.json")
    data.update(inputDigest=sha(work/"inputs.json"), probeSHA256=sha(work/"target/debug/coderim-desktop"),
                matrixSHA256=sha(BEFORE/"captures.tsv"))
    (destination / "provenance.json").write_text(json.dumps(data,indent=2)+"\n")
    gallery(destination)
    print(json.dumps(data,indent=2))
