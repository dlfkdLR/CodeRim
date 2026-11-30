#!/usr/bin/env python3
"""Pack the canonical Swift traced artwork as indexed, little-endian binary64 points."""

import argparse
import ast
from pathlib import Path
import re
import struct

ROOT = Path(__file__).resolve().parents[3]
SOURCE = ROOT / "Sources/CodeRim/Notch/GlyphOutline.swift"
ASSETS = ROOT / "Rust/bridge/src"
MARKS = (
    "claude",
    "openai",
    "cursor",
    "antigravity",
    "gemini",
    "glm",
    "grok",
    "opencode",
    "commandcode",
    "copilot",
    "ollama",
)


def pack(marks):
    source = SOURCE.read_text()
    glyphs, contours, points = [], [], []
    number = r"-?(?:\d+(?:\.\d*)?|\.\d+)"
    pair = re.compile(rf"CGPoint\(x:\s*({number}),\s*y:\s*({number})\)")
    for mark in marks:
        declaration = re.search(
            rf"static let {mark}: \[\[CGPoint\]\] = (\[.*?\n    \])", source, re.S
        )
        if not declaration:
            raise ValueError("Missing artwork for " + mark)
        loops = ast.literal_eval(pair.sub(r"(\1,\2)", declaration[1]))
        glyphs.append((len(contours), len(loops)))
        for loop in loops:
            if not loop:
                raise ValueError("Empty contour in " + mark)
            contours.append((len(points), len(loop)))
            points.extend(loop)
    table = b"".join(
        struct.pack("<HH", first, count) for first, count in glyphs + contours
    )
    start = (len(table) + 4 + 7) & ~7
    data = struct.pack("<I", start) + table
    return data.ljust(start, b"\0") + b"".join(
        struct.pack("<dd", x, y) for x, y in points
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    for filename, marks in [
        ("glyph_artwork_common.bin", MARKS[:2]),
        ("glyph_artwork_desktop.bin", MARKS[2:]),
    ]:
        asset = ASSETS / filename
        data = pack(marks)
        if args.write:
            asset.write_bytes(data)
        elif data != asset.read_bytes():
            raise SystemExit(f"{filename} is stale. Regenerate with pack.py --write.")
