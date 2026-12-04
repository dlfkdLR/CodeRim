#!/usr/bin/env python3
"""Compare the full RGBA screenshots from the two real iPhone provider journeys."""
import argparse
import hashlib
from itertools import combinations
import json
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile

PIXEL_TOOLS = Path(__file__).resolve().parent.parent / "ui_comparison"
sys.path.insert(0, str(PIXEL_TOOLS))
from pixels import compare_rgba, decode

CAPTURES = {
    "ProviderSearchMeasurement/testSearch()": ("settled-provider-list", "settled-provider-match", "settled-no-provider"),
    "ProviderSearchMeasurement/testSelectionTraits()": ("before-provider-selection-screen",),
}


# xcresulttool appends the attachment ordinal and UUID to the original XCTest name.
ATTACHMENT_NAME = re.compile(r"(.+)_\d+_[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\.png")


def read_capture_paths(bundle, test, names, output):
    subprocess.run(["xcrun", "xcresulttool", "export", "attachments", "--path", bundle,
                    "--test-id", test, "--output-path", output], check=True, stdout=subprocess.DEVNULL)
    manifest = json.loads((output / "manifest.json").read_bytes())
    entries = [entry for entry in manifest if entry["testIdentifier"] == test]
    if len(entries) != 1:
        raise ValueError(f"{bundle.name}: expected one attachment set for {test}")
    paths = {}
    for item in entries[0]["attachments"]:
        match = ATTACHMENT_NAME.fullmatch(item["suggestedHumanReadableName"])
        if match:
            paths.setdefault(match[1], []).append(item["exportedFileName"])
    for name in names:
        files = paths.get(name, [])
        if len(files) != 1 or Path(files[0]).name != files[0] or Path(files[0]).suffix != ".png":
            raise ValueError(f"{bundle.name}: expected one PNG for {name}")
        yield name, output / files[0]


def compare(results, scratch):
    sources = json.loads((results / "source-revisions.json").read_bytes())
    if (set(sources) != {"previous", "candidate"}
            or not all(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{40}", sha) for sha in sources.values())):
        raise ValueError("Expected the two source revisions from the optimized comparison")
    bundles = sorted(results.glob("*.xcresult"))
    names = [p.stem for p in bundles]
    if names not in (["1-candidate", "2-previous", "3-previous", "4-candidate"],
                     ["1-previous", "2-candidate", "3-candidate", "4-previous"]):
        raise ValueError(f"Missing or unexpected provider comparison runs: {names}")

    decoder = scratch / "decode-rgba"
    flags = shlex.split(subprocess.check_output(["pkg-config", "--cflags", "--libs", "libpng"], text=True))
    subprocess.run(["cc", "-O2", PIXEL_TOOLS / "decode_rgba.c", "-o", decoder, *flags], check=True)
    captures = {}
    raw = scratch / "frame.rgba"
    for bundle in bundles:
        for test, states in CAPTURES.items():
            with tempfile.TemporaryDirectory(dir=scratch) as directory:
                for state, png in read_capture_paths(bundle, test, states, Path(directory)):
                    size, data = decode(decoder, png, raw)
                    digest = hashlib.sha256(data).hexdigest()
                    del data
                    saved = scratch / digest
                    if not saved.exists():
                        raw.replace(saved)
                    captures.setdefault(state, {})[bundle.stem] = {"size": size, "sha256": digest}

    differences = {}
    bounds = {}
    compared = {}
    exact = True
    for state, frames in captures.items():
        differences[state], bounds[state] = {}, {}
        for a, b in combinations(names, 2):
            first, second = frames[a], frames[b]
            region = None
            if first["size"] != second["size"]:
                count = None
            elif first["sha256"] == second["sha256"]:
                count = 0
            else:
                digests = tuple(sorted((first["sha256"], second["sha256"])))
                key = (first["size"], digests)
                if key not in compared:
                    left, right = ((scratch / digest).read_bytes() for digest in digests)
                    compared[key] = compare_rgba(first["size"], left, right)
                count = compared[key]["changedPixels"]
                region = compared[key]["bounds"]
            exact = exact and count == 0
            pair = f"{a} vs {b}"
            differences[state][pair] = count
            bounds[state][pair] = region
    return {"sources": sources, "captures": captures, "differentPixels": differences,
            "differentPixelBounds": bounds, "exact": exact}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path, help="Directory containing the four completed simulator comparisons")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-provider-frames-") as directory:
        report = compare(args.results, Path(directory))
    (args.results / "frame-comparison.json").write_text(json.dumps(report, indent=2) + "\n")
