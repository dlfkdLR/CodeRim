#!/usr/bin/env python3
"""Compare the full RGBA screenshots from the two real iPhone provider journeys."""
import argparse
from collections import Counter
import hashlib
from itertools import combinations
import json
from pathlib import Path
import re
import shlex
import stat
import subprocess
import sys
import tempfile

PIXEL_TOOLS = Path(__file__).resolve().parent.parent / "ui_comparison"
sys.path.insert(0, str(PIXEL_TOOLS))
from pixels import color_signature, compare_rgba, decode

CAPTURES = {
    "ProviderSearchMeasurement/testSearch()": ("settled-provider-list", "settled-provider-match", "settled-no-provider"),
    "ProviderSearchMeasurement/testSelectionTraits()": ("before-provider-selection-screen",),
}


# xcresulttool appends the attachment ordinal and UUID to the original XCTest name.
ATTACHMENT_NAME = re.compile(r"(.+)_\d+_[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\.png")


def export_attachments(bundle, test, output):
    subprocess.run(["xcrun", "xcresulttool", "export", "attachments", "--path", bundle,
                    "--test-id", test, "--output-path", output], check=True, stdout=subprocess.DEVNULL)
    manifest = json.loads((output / "manifest.json").read_bytes())
    files = {}
    for path in output.glob("*.png"):
        info = path.lstat()
        if stat.S_ISREG(info.st_mode):
            files[path.name] = (info.st_dev, info.st_ino)
    return manifest, files


class MissingAttachmentSet(ValueError):
    """The suite export has no readable attachment set for one test."""


def attachment_paths(manifest, test, device, files):
    if not isinstance(manifest, list):
        raise MissingAttachmentSet("Expected an attachment manifest")
    entries = [entry for entry in manifest if isinstance(entry, dict) and entry.get("testIdentifier") == test]
    url = "test://com.apple.xcode/CodeRimMobile/CodeRimMobileUITests/" + test.removesuffix("()")
    if not entries:
        raise MissingAttachmentSet(f"Missing attachment set for {test}")
    if len(entries) != 1 or entries[0].get("testIdentifierURL") != url:
        raise ValueError(f"Expected one CodeRimMobileUITests attachment set for {test}")
    if not isinstance(entries[0].get("attachments"), list):
        raise MissingAttachmentSet(f"Missing attachments for {test}")
    # Attribute only a uniquely referenced, regular file with its actual directory entry name.
    references = Counter(
        files[item["exportedFileName"]] for entry in manifest
        if isinstance(entry, dict) and isinstance(entry.get("attachments"), list)
        for item in entry["attachments"] if isinstance(item, dict)
        and isinstance(item.get("exportedFileName"), str) and item["exportedFileName"] in files
    )
    paths = {}
    for item in entries[0]["attachments"]:
        if not isinstance(item, dict) or not isinstance(item.get("suggestedHumanReadableName"), str):
            continue
        match = ATTACHMENT_NAME.fullmatch(item["suggestedHumanReadableName"])
        if match and match[1] in CAPTURES[test]:
            filename = item.get("exportedFileName")
            if (item.get("deviceId") != device or not isinstance(filename, str) or filename not in files
                    or references[files[filename]] != 1):
                filename = None
            paths.setdefault(match[1], []).append(filename)
    return paths


def result_device(bundles):
    # Standalone replays use the simulator recorded by XCTest. CI supplies its requested device.
    for bundle in bundles:
        if bundle.is_dir():
            try:
                summary = json.loads(subprocess.check_output(
                    ["xcrun", "xcresulttool", "get", "test-results", "summary", "--path", bundle]))
                devices = {row["device"]["deviceId"] for row in summary["devicesAndConfigurations"]}
                if len(devices) == 1:
                    device = devices.pop()
                    if isinstance(device, str) and device:
                        return device
            except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError):
                continue
    raise ValueError("Could not identify the iPhone comparison simulator")


def comparison_inputs(results, require_published, original_four):
    sources = json.loads((results / "source-revisions.json").read_bytes())
    if not isinstance(sources, dict):
        raise ValueError("Invalid provider comparison source revisions")
    if original_four:
        sources = {key: sources[key] for key in ("previous", "candidate") if key in sources}
    has_published = "published" in sources
    expected = {"previous", "candidate", "published"} if has_published else {"previous", "candidate"}
    if (set(sources) != expected
            or not all(isinstance(sha, str) and re.fullmatch(r"[0-9a-f]{40}", sha) for sha in sources.values())):
        raise ValueError("Invalid provider comparison source revisions")
    if (require_published or has_published) and sources.get("published") != "14c332b30fd35cd266b40a4f9384b4b065b63707":
        raise ValueError("Expected the published v2.1.41 source revision")
    bundles = sorted(results.glob("[1-4]-*.xcresult" if original_four else "*.xcresult"))
    names = [p.stem for p in bundles]
    suffix = ["5-published"] if has_published else []
    orders = (["1-candidate", "2-previous", "3-previous", "4-candidate"] + suffix,
              ["1-previous", "2-candidate", "3-candidate", "4-previous"] + suffix)
    matching = [order for order in orders if set(names).issubset(order)]
    if len(matching) != 1:
        raise ValueError(f"Unexpected or ambiguous provider comparison runs: {names}")
    return sources, [results / (name + ".xcresult") for name in matching[0]]


def collect_frames(bundles, scratch, device):
    decoder = scratch / "decode-rgba"
    flags = shlex.split(subprocess.check_output(["pkg-config", "--cflags", "--libs", "libpng"], text=True))
    subprocess.run(["cc", "-O2", PIXEL_TOOLS / "decode_rgba.c", "-o", decoder, *flags], check=True)
    captures = {state: {} for states in CAPTURES.values() for state in states}
    errors = {}
    raw = scratch / "frame.rgba"
    for bundle in bundles:
        if not bundle.is_dir():
            errors[bundle.stem] = dict.fromkeys(captures, "Missing result bundle")
            continue
        with tempfile.TemporaryDirectory(dir=scratch) as directory:
            visit = Path(directory)
            try:
                manifest, files = export_attachments(bundle, "ProviderSearchMeasurement", visit)
            except (OSError, ValueError, subprocess.CalledProcessError):
                # Recover other tests when XCTest cannot export the entire suite.
                manifest, files = None, {}
            for test, states in CAPTURES.items():
                output = visit
                try:
                    try:
                        paths = attachment_paths(manifest, test, device, files)
                    except MissingAttachmentSet:
                        output = visit / test.split("/")[-1]
                        output.mkdir()
                        entries, case_files = export_attachments(bundle, test, output)
                        paths = attachment_paths(entries, test, device, case_files)
                except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
                    errors.setdefault(bundle.stem, {}).update(dict.fromkeys(states, str(error)))
                    continue
                for state in states:
                    try:
                        names = paths.get(state, [])
                        if len(names) != 1 or names[0] is None:
                            raise ValueError(f"Expected one PNG for {state}")
                        image = output / names[0]
                        size, data = decode(decoder, image, raw)
                        colors = color_signature(image)
                    except (OSError, ValueError, subprocess.CalledProcessError) as error:
                        errors.setdefault(bundle.stem, {})[state] = str(error)
                        continue
                    digest = hashlib.sha256(data).hexdigest()
                    del data
                    saved = scratch / digest
                    if not saved.exists():
                        raw.replace(saved)
                    captures[state][bundle.stem] = {"size": size, "sha256": digest, "colorSHA256": colors}
    return captures, errors


def frame_report(sources, names, captures, errors, scratch, compared):
    selected = {state: {n: frames[n] for n in names if n in frames} for state, frames in captures.items()}
    differences = {}
    bounds = {}
    exact = True
    for state, frames in selected.items():
        differences[state], bounds[state] = {}, {}
        for a, b in combinations(names, 2):
            first, second = frames.get(a), frames.get(b)
            region = None
            if first is None or second is None or first["size"] != second["size"]:
                count = None
            elif first["sha256"] == second["sha256"]:
                count = 0 if first.get("colorSHA256") == second.get("colorSHA256") else None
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
    report = {"sources": sources, "captures": selected, "differentPixels": differences,
              "differentPixelBounds": bounds, "exact": exact}
    missing = {name: errors[name] for name in names if name in errors}
    if missing:
        report["captureErrors"] = missing
    return report


def write_reports(results, scratch, require_published, original_four, preserve_four, device=None):
    full_error = None
    try:
        sources, bundles = comparison_inputs(results, require_published, original_four)
    except (ValueError, OSError) as error:
        if not preserve_four:
            raise
        # The published build can fail before its result bundle exists.
        # Validate the four original visits independently before exporting them.
        full_error = str(error)
        sources, bundles = comparison_inputs(results, False, True)

    names = [bundle.stem for bundle in bundles]
    captures, errors = collect_frames(bundles, scratch, device or result_device(bundles))
    compared = {}
    if preserve_four:
        original = {k: sources[k] for k in ("previous", "candidate")}
        four = frame_report(original, names[:4], captures, errors, scratch, compared)
        (results / "original-four-frame-comparison.json").write_text(json.dumps(four, indent=2) + "\n")
    if full_error is not None:
        raise SystemExit(full_error)
    report = frame_report(sources, names, captures, errors, scratch, compared)
    filename = "original-four-frame-comparison.json" if original_four else "frame-comparison.json"
    (results / filename).write_text(json.dumps(report, indent=2) + "\n")
    if errors:
        raise SystemExit(f"Incomplete iPhone screenshots. Inspect {filename} for the missing captures.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path, help="Directory containing the completed simulator comparisons")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--original-four", action="store_true", help="Save the completed four-run comparison after a later failure")
    mode.add_argument("--require-published", action="store_true", help="Require a fifth comparison against v2.1.41")
    parser.add_argument("--preserve-original-four", action="store_true",
                        help="Also save the four-visit report from the same exports")
    parser.add_argument("--device", help="Expected simulator UDID from the provider journey")
    args = parser.parse_args()
    if args.preserve_original_four and not args.require_published:
        parser.error("--preserve-original-four requires --require-published")
    with tempfile.TemporaryDirectory(prefix="coderim-provider-frames-") as directory:
        write_reports(args.results, Path(directory), args.require_published,
                      args.original_four, args.preserve_original_four, args.device)
