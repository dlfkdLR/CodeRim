#!/usr/bin/env python3
"""Compare two first button captures of the same signed v2.1.41 probe on a fresh Mac."""
import argparse
import json
import os
import re
from pathlib import Path
import subprocess

import check
import paired_attempts as paired


def build_release(output, report):
    report.update(mode="independent-release-build", referencePositionComparison="unverified: no reference capture")
    job = check.hosted_job()
    run_id = os.environ.get("GITHUB_RUN_ID", "")
    image = os.environ.get("ImageVersion", "")
    paired.require(os.environ.get("GITHUB_ACTIONS") == "true" and job["environment"] == "github-hosted"
                   and job["job"] == "macos-menu-release-control" and job["attempt"] == "1"
                   and os.environ.get("REFERENCE_ID") == "" and image.strip()
                   and all(re.fullmatch(r"[1-9][0-9]*", value or "") for value in (run_id, job["checkRunId"])),
                   "Expected an independent first hosted control without a reference artifact")

    def revision(ref):
        return subprocess.check_output(["git", "rev-parse", "--verify", ref], cwd=check.ROOT, text=True).strip()

    head = revision("HEAD")
    release = revision("refs/tags/v2.1.41^{commit}")
    paired.require(re.fullmatch(r"[0-9a-f]{40}", head) and head == os.environ.get("GITHUB_SHA")
                   and release == "14c332b30fd35cd266b40a4f9384b4b065b63707", "Unexpected checkout or release tag")
    version = subprocess.check_output(["sw_vers", "-productVersion"], text=True).strip()
    build = subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()
    paired.require(os.uname().machine == "arm64" and version.split(".")[0] == "26" and build,
                   "Expected an Apple Silicon macOS 26 host")
    report["captureContext"] = {**job, "runId": run_id, "head": head, "releaseCommit": release,
                                "machine": "arm64", "osBuild": build, "runnerImage": image}
    binary = check.build("release", "arm64", None, output)
    report["captureContext"]["releaseSha256"] = paired.sha(binary)
    return binary


def run(source, output, report):
    if source is None:
        binary = build_release(output, report)
        expected_actions = None
    else:
        reference = paired.checked_reference(source, check.ROOT, release_control=True)
        context = reference["captureContext"]
        binary = paired.copy_bundles(source, output, reference, sides=("release",))["release"]
        report.update(
            captureContext={**{key: context[key] for key in ("head", "runId", "machine", "osBuild", "runnerImage")},
                            **check.hosted_job(), "releaseSha256": paired.sha(binary)},
            referenceCheckRunId=context["checkRunId"], referenceFailures=reference.get("failures", []),
            referenceOrder=reference["popupCaptureOrder"],
        )
        expected_actions = reference["release"]["actions"]
    failures = report["failures"]
    # Mirror both pre-popup action processes without launching the candidate.
    for position in (1, 2):
        actions = check.observe(binary)
        if expected_actions is None:
            expected_actions = actions
        elif actions != expected_actions:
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
        if source is not None:
            side = report["referenceOrder"][index]
            row["againstReferencePosition"] = check.compare_rasters(decoder, [path, source / f"{side}-button-popup.png"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--reference-capture", type=Path)
    source.add_argument("--build-release", action="store_true",
                        help="independent diagnostic only when the original capture could not be saved")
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
