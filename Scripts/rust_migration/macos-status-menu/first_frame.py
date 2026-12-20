"""Measure an ordering effect on two separate hosted Macs, outside the parity comparisons."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

import check
from paired_attempts import require, sha


def context():
    job = check.hosted_job()
    run = os.environ.get("GITHUB_RUN_ID", "")
    require(os.environ.get("GITHUB_ACTIONS") == "true" and job["environment"] == "github-hosted"
            and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REF") == "refs/heads/migration/full-rust"
            and job["job"] == "macos" and job["attempt"] == "1"
            and all(re.fullmatch("[1-9][0-9]*", v or "") for v in (run, job["checkRunId"])),
            "Expected an isolated hosted Mac fixture job")

    def revision(ref):
        return subprocess.check_output(["git", "rev-parse", "--verify", ref], cwd=check.ROOT, text=True).strip()

    head = revision("HEAD")
    release = revision("refs/tags/v2.1.41^{commit}")
    require(head == os.environ.get("GITHUB_SHA") and release == "14c332b30fd35cd266b40a4f9384b4b065b63707",
            "Unexpected source or release")
    build = subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()
    require(os.uname().machine == "arm64" and build and os.environ.get("ImageVersion", "").strip()
            and subprocess.check_output(["sw_vers", "-productVersion"], text=True).startswith("26."),
            "Expected a hosted Apple Silicon macOS 26 image")
    return {**job, "runId": run, "head": head, "releaseCommit": release, "runnerImage": os.environ["ImageVersion"],
            "machine": "arm64", "osBuild": build}


def record_panel(work):
    binary = work / "SolidWindow"
    path = work / "panel.png"
    subprocess.run(["xcrun", "swiftc", "-swift-version", "6", "-warnings-as-errors",
                    "-target", "arm64-apple-macos14.0", check.HERE / "SolidWindow.swift", "-o", binary], check=True, timeout=90)
    width, height = map(int, subprocess.check_output([binary, path], text=True, timeout=12).split())
    return {"size": [width, height], "sha256": sha(path), "binarySha256": sha(binary)}


def verify_menu(row, binary):
    window = check.popup_window(row["windows"])
    require(window["ownerPID"] == row["pid"] and Path(row["executable"]).samefile(binary)
            and (row["role"], row["visibleChildren"]) == ("AXMenu", 7)
            and row["menuTiming"]["trackingNs"] > 0,
            "Incomplete release menu observation")
    return window


def measure(mode, output, report):
    with tempfile.TemporaryDirectory(dir=output) as tmp:
        work = Path(tmp)
        binary = check.build("release", "arm64", None, work)
        report["releaseSha256"] = sha(binary)
        actions = report["actions"] = check.observe(binary)
        require(actions == check.observe(binary), "Release actions changed between processes")
        if mode == "display":
            # The normal timer dismisses the button menu. No recorder is launched.
            opening = report["unrecordedMenu"] = check.observe(binary, "--open", "--button")
            verify_menu(opening, binary)
        else:
            report["recordedPanel"] = record_panel(work)
        path = output / "first-popup.png"
        observed = report["menu"] = check.capture(binary, path, button=True)
        window = verify_menu(observed, binary)
        require("exitError" not in observed and "heldError" not in observed, "Incomplete first or held capture")
        if mode == "display":
            fields = ("rows", "appearance", "locale", "languages", "screens")
            require(all(opening[k] == observed[k] for k in fields) and opening["pid"] != observed["pid"],
                    "Unexpected release menu, display or process identity")
        decoder = work / "rgba"
        subprocess.run(["xcrun", "swiftc", check.HERE / "rgba.swift", "-o", decoder], check=True, timeout=90)
        result = report["firstToHeld"] = check.compare_rasters(decoder, [path, check.held_path(path)])
        require(any([round(window["bounds"][k] * screen["scale"]) for k in ("Width", "Height")] == result["size"]
                    for screen in observed["screens"]), "Capture does not cover the menu")
        notice = "warning" if result["differentPixels"] else "notice"
        print(f"::{notice}::Released menu after {mode}, {result['differentPixels']} changed pixels while open")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", required=True, choices=("display", "recording"))
    args = parser.parse_args()
    report = {"before": args.before, "captureContext": context()}
    output = Path(os.environ["RUNNER_TEMP"]) / "menu-order"
    output.mkdir(exist_ok=False)
    try:
        measure(args.before, output, report)
    except Exception as error:
        report["failure"] = type(error).__name__
        raise
    finally:
        (output / "order.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
