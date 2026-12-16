#!/usr/bin/env python3
"""Compare two first button captures of the same signed v2.1.41 probe on a fresh Mac."""
import argparse
import json
from pathlib import Path
import subprocess

import check
import paired_attempts as paired


def run(source, output, report):
    reference = paired.checked_reference(source, check.ROOT, release_control=True)
    context = reference["captureContext"]
    binary = paired.copy_bundles(source, output, reference, sides=("release",))["release"]
    report.update(
        captureContext={**{key: context[key] for key in ("head", "runId", "machine", "osBuild", "runnerImage")},
                        **check.hosted_job(), "releaseSha256": paired.sha(binary)},
        referenceCheckRunId=context["checkRunId"], referenceFailures=reference.get("failures", []),
        referenceOrder=reference["popupCaptureOrder"],
    )
    failures = report["failures"]
    # Mirror both pre-popup action processes without launching the candidate.
    for position in (1, 2):
        if check.observe(binary) != reference["release"]["actions"]:
            failures.append(f"Release actions differ at position {position}")

    paths = [output / f"release-{position}-button-popup.png" for position in (1, 2)]
    captures = report["captures"] = []
    for path in paths:
        # Use the live recorder unchanged, including ownership checks, deadlines and held frame.
        captures.append(check.capture(binary, path, button=True))
    first, second = captures
    paired.require(first["pid"] != second["pid"], "Expected two distinct release processes")
    windows = [check.popup_window(row["windows"]) for row in captures]
    fields = ("appearance", "locale", "languages", "screens", "rows")
    changed = [key for key in fields if first[key] != second[key]]
    changed.extend(key for key in ("layer", "bounds") if windows[0][key] != windows[1][key])
    for key in ("atClick", "atObservation"):
        placements = [row["buttonPlacement"][key] for row in captures]
        if placements[0] != placements[1] or not all(p["inMenuBar"] is True for p in placements):
            changed.append(key)
    if changed:
        failures.append("Release button observations differ in " + ", ".join(changed))

    decoder = output / "rgba"
    subprocess.run(["xcrun", "swiftc", check.HERE / "rgba.swift", "-o", decoder], check=True)
    visual = report["statusButtonVisual"] = check.compare_rasters(decoder, paths)
    if visual["differentPixels"]:
        failures.append("The two release status button menu frames differ")
    for index, (path, row, window) in enumerate(zip(paths, captures, windows)):
        label = f"Release position {index + 1}"
        if (row["role"], row["visibleChildren"]) != ("AXMenu", 7):
            failures.append(f"{label}: expected an AXMenu with seven children")
        bounds = window["bounds"]
        if not any([round(bounds[k] * screen["scale"]) for k in ("Width", "Height")] == visual["size"]
                   for screen in row["screens"]):
            failures.append(f"{label}: capture does not cover the menu window")
        for issue in ("heldError", "exitError"):
            if issue in row:
                failures.append(f"{label}: {row[issue]}")
        if "heldError" not in row:
            held = row["heldAgainstFirst"] = check.compare_rasters(decoder, [path, check.held_path(path)])
            if held["differentPixels"]:
                failures.append(f"{label}: menu changed while open")
        # Keep the same-position comparison separate from the release-only result.
        side = reference["popupCaptureOrder"][index]
        row["againstReferencePosition"] = check.compare_rasters(decoder, [path, source / f"{side}-button-popup.png"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-capture", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    report = {"mode": "release-control", "failures": []}
    try:
        run(args.reference_capture, args.output, report)
    except (KeyError, TypeError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        report["failures"].append(str(error))
        raise
    finally:
        (args.output / "control.json").write_text(json.dumps(report, indent=2) + "\n")
    if report["failures"]:
        raise RuntimeError("\n".join(report["failures"]))


if __name__ == "__main__":
    main()
