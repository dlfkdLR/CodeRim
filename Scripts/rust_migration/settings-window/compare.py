#!/usr/bin/env python3
"""Compare every pixel and the visible accessibility hierarchy for each captured Settings pane."""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ui_comparison"))
from pixels import decode


def comparison(size, left, right):
    if left == right:
        return {"changedPixels": 0, "bounds": None}
    width, height = size
    xmin, xmax, ymin, ymax = width, -1, height, -1
    changed = 0
    for pos, (a, b) in enumerate(
        zip(memoryview(left).cast("I"), memoryview(right).cast("I"))
    ):
        if a != b:
            y, x = divmod(pos, width)
            xmin, xmax = min(xmin, x), max(xmax, x)
            ymin, ymax = min(ymin, y), max(ymax, y)
            changed += 1
    return {"changedPixels": changed, "bounds": [xmin, ymin, xmax, ymax]}


def median_channel(pixels):
    # Sample every 257th pixel. This distinguishes the actual bright and dark content backgrounds.
    freq = Counter(
        pixels[i] for i in range(0, len(pixels), 4 * 257) if pixels[i + 3] == 255
    )
    target = sum(freq.values()) // 2
    for value, count in sorted(freq.items()):
        target -= count
        if target <= 0:
            return value
    raise ValueError("No opaque sample")


def compare_pane(base, appearance, name, decoder, work):
    pane = base / "reference" / appearance / (name + ".ax.txt")
    other = base / "candidate" / appearance / pane.name
    old = pane.read_text().splitlines()
    new = other.read_text().splitlines()
    entry = {
        "appearanceRequested": appearance,
        "pane": name,
        "axEqual": old == new,
        "axLines": [len(old), len(new)],
        "axRemoved": list((Counter(old) - Counter(new)).elements()),
        "axAdded": list((Counter(new) - Counter(old)).elements()),
    }
    # Retain at most the four frames of this pane. Only byte-identical PNGs share a decode.
    frames = {}
    medians = {}
    decoded = {}
    images = {}
    size = None
    for kind in ["reference", "candidate"]:
        for suffix in ["", ".repeat"]:
            image = base / kind / appearance / (name + suffix + ".png")
            png = image.read_bytes()
            if png not in frames:
                shape, pixels = decode(decoder, image, work / "image.rgba")
                frames[png] = (shape, pixels, hashlib.sha256(png).hexdigest(), median_channel(pixels))
            shape, pixels, checksum, median = frames[png]
            if size and size != shape:
                raise ValueError(f"Dimensions changed for {name}")
            size = shape
            decoded[kind + suffix] = pixels
            images[kind + suffix] = checksum
            medians[kind + suffix] = median
    entry.update(
        size=size,
        sha256=images,
        medianOpaqueRed=medians,
    )
    entry["between"] = comparison(
        size, decoded["reference"], decoded["candidate"]
    )
    for kind in ["reference", "candidate"]:
        entry[kind + "Repeat"] = comparison(
            size, decoded[kind], decoded[kind + ".repeat"]
        )
    return entry


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    base = args.directory
    result = json.loads((base / "capture.json").read_text())
    required_categories = (
        ["Usage"]
        if result.get("chartAnchorUTC")
        else ["General", "Usage", "Providers", "Notch", "Diagnostics", "Information"]
    )
    if result["categories"] != required_categories:
        raise ValueError(f"Unexpected Settings categories: {result['categories']}")
    expected = {
        (mode, shape + "-" + category.lower())
        for mode in ("Light", "Dark")
        for shape in ("normal", "compact")
        for category in required_categories
    }
    for role in ("reference", "candidate"):
        observed = {
            (path.parent.name, path.name.removesuffix(".ax.txt"))
            for path in (base / role).glob("*/*.ax.txt")
        }
        if observed - expected:
            raise ValueError(f"Unexpected Settings panes for {role}: {sorted(observed - expected)}")
    entries = []
    missing = []
    invalid = {}
    with tempfile.TemporaryDirectory(prefix="coderim-settings-rgba-") as path:
        work = Path(path)
        decoder = work / "decode"
        flags = shlex.split(
            subprocess.check_output(
                ["pkg-config", "--cflags", "--libs", "libpng"], text=True
            )
        )
        subprocess.run(
            [
                "cc",
                "-O2",
                HERE.parent / "ui_comparison/decode_rgba.c",
                "-o",
                decoder,
                *flags,
            ],
            check=True,
        )
        for appearance, name in sorted(expected):
            paths = [
                base / role / appearance / (name + suffix)
                for role in ("reference", "candidate")
                for suffix in (".ax.txt", ".png", ".repeat.png")
            ]
            absent = [str(path.relative_to(base)) for path in paths if not path.is_file()]
            if absent:
                missing.extend(absent)
                continue
            try:
                entry = compare_pane(base, appearance, name, decoder, work)
            except (OSError, ValueError, subprocess.CalledProcessError) as error:
                invalid[f"{appearance}/{name}"] = str(error)
                continue
            entries.append(entry)
    wrong_appearance = [
        f"{entry['appearanceRequested']} {entry['pane']}"
        for entry in entries
        if any((red >= 140) != (entry["appearanceRequested"] == "Light")
               for red in entry["medianOpaqueRed"].values())
    ]
    result["wrongAppearance"] = wrong_appearance
    result["pairs"] = entries
    result["totalComparedPixels"] = sum(e["size"][0] * e["size"][1] for e in entries)
    if missing or invalid or result.get("captureFailures"):
        result["missingCaptureFiles"] = missing
        result["invalidPanes"] = invalid
        (base / "comparison-incomplete.json").write_text(json.dumps(result, indent=2) + "\n")
        raise SystemExit(f"Incomplete Settings capture: compared {len(entries)} of {len(expected)} panes")
    if result.get("requiresFocusedWindow"):
        for appearance in ("Light", "Dark"):
            focus = {
                role: json.loads((base / role / appearance / "focus.json").read_text())
                for role in ("reference", "candidate")
            }
            panes = {pane for mode, pane in expected if mode == appearance}
            for role, receipt in focus.items():
                if receipt["afterOpen"] != "focused" or set(receipt["panes"]) != panes:
                    raise ValueError(f"Incomplete foreground Settings opening for {role} {appearance}")
            for pane in panes:
                before = focus["reference"]["panes"][pane]["focus"]
                after = focus["candidate"]["panes"][pane]["focus"]
                if before not in ("retained", "restored") or before != after:
                    raise ValueError(f"Different foreground state before capture for {appearance} {pane}")
    (base / "comparison.json").write_text(json.dumps(result, indent=2) + "\n")
    if wrong_appearance:
        raise SystemExit("Observed background does not match requested appearance in " + ", ".join(wrong_appearance))
    differences = [
        f"{r['appearanceRequested']} {r['pane']}"
        for r in entries
        if not r["axEqual"] or r["between"]["changedPixels"]
        or r["referenceRepeat"]["changedPixels"] or r["candidateRepeat"]["changedPixels"]
    ]
    if differences:
        raise SystemExit("Settings parity differs in " + ", ".join(differences))


if __name__ == "__main__":
    main()
