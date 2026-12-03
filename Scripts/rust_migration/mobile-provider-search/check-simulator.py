#!/usr/bin/env python3
"""Measure the app process while searching the actual iPhone provider screen in three builds."""
import argparse
import json
import math
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PREVIOUS = "e2b2d4ac"
BRIDGE_CONTROL = "68adbbaede03385ca2e2953b671199ee60fbd1cd"


def stage(revision, destination):
    destination.mkdir(parents=True)
    paths = ["iOS", "Sources/CodeRimShared"]
    for path in ["Rust/bridge", "Tests/Fixtures"]:
        if subprocess.run(["git", "cat-file", "-e", f"{revision}:{path}"], cwd=ROOT,
                          stderr=subprocess.DEVNULL).returncode == 0:
            paths.append(path)
    with subprocess.Popen(["git", "archive", revision, *paths], cwd=ROOT,
                          stdout=subprocess.PIPE) as archive:
        subprocess.run(["tar", "-x", "-C", destination], stdin=archive.stdout, check=True)
        if archive.wait() != 0:
            raise RuntimeError(f"Could not export {revision}")

    # The extra XCTest lives only in this temporary test runner. The app and
    # widget are compiled from the selected revision without injecting code.
    source = destination / "iOS/CodeRimMobileUITests/MobileUITests.swift"
    with source.open("a") as target:
        target.write("\n" + (HERE / "SimulatorMeasurement.swift").read_text())


def record_results(result, directory, run, device):
    def export(kind):
        payload = subprocess.check_output(
            ["xcrun", "xcresulttool", "get", "test-results", kind, "--path", result]
        )
        (directory / (run + "-" + kind + ".json")).write_bytes(payload)
        return json.loads(payload)

    nodes = list(export("tests")["testNodes"])
    performance = export("metrics")
    cases = {}
    while nodes:
        node = nodes.pop()
        nodes.extend(node.get("children", []))
        if node["nodeType"] == "Test Case":
            cases.setdefault(node["nodeIdentifier"], []).append(node.get("result"))
    search = "ProviderSearchMeasurement/testSearch()"
    traits = "ProviderSearchMeasurement/testSelectionTraits()"
    if any(cases.get(case) != ["Passed"] for case in (search, traits)):
        raise ValueError(f"Provider UI journeys did not both pass: {cases}")

    metrics = {
        metric["identifier"]: metric["measurements"]
        for case in performance if case["testIdentifier"] == search
        for sample in case["testRuns"] if sample["device"]["deviceId"] == device
        for metric in sample["metrics"]
    }
    for name in ["com.apple.dt.XCTMetric_CPU-dev.coderim.mobile.time", "com.apple.dt.XCTMetric_Clock.time.monotonic"]:
        values = metrics.get(name, [])
        if len(values) != 7 or not all(math.isfinite(value) and value > 0 for value in values):
            raise ValueError(f"Missing seven measured provider searches for {name} on {device}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", required=True, help="Available iPhone Simulator UDID")
    parser.add_argument("--out", type=Path, required=True, help="New directory for source and results")
    parser.add_argument("--candidate", default="HEAD")
    parser.add_argument("--previous", help="Override the previous implementation (optimized runs use the pinned Rust search bridge)")
    parser.add_argument("--optimized", action="store_true",
                        help="Measure Release code with the synthetic debug fixture, in reversed pairs")
    parser.add_argument("--first", choices=("previous", "candidate"),
                        help="Build that occupies the first and last optimized measurements (default: candidate)")
    args = parser.parse_args()
    if args.first and not args.optimized:
        parser.error("--first requires --optimized")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    previous = args.previous or (BRIDGE_CONTROL if args.optimized else PREVIOUS)
    builds = {"previous": previous, "candidate": args.candidate, "published": "v2.1.41"}
    order = list(builds)
    if args.optimized:
        first = args.first or "candidate"
        second = "candidate" if first == "previous" else "previous"
        order = [first, second, second, first]
    print("Provider comparison order:", " / ".join(order), flush=True)
    revisions = {label: subprocess.check_output(
        ["git", "rev-parse", "--verify", builds[label] + "^{commit}"], cwd=ROOT, text=True
    ).strip() for label in dict.fromkeys(order)}
    (out / "source-revisions.json").write_text(json.dumps(revisions, indent=2) + "\n")
    completed_builds = set()
    for index, label in enumerate(order, 1):
        destination = out / label
        if not destination.exists():
            stage(revisions[label], destination)
        run = f"{index}-{label}"
        result = out / (run + ".xcresult")
        action = "test-without-building" if label in completed_builds else "test"
        command = [
            "xcodebuild", action, "-project", "iOS/CodeRimMobile.xcodeproj", "-scheme", "CodeRimMobile",
            "-destination", "platform=iOS Simulator,id=" + args.device, "-parallel-testing-enabled", "NO",
            "-derivedDataPath", out / (label + "-build"), "-resultBundlePath", result,
            "-only-testing:CodeRimMobileUITests/ProviderSearchMeasurement",
        ]
        if args.optimized:
            # DEBUG supplies the existing synthetic relay; the optimized target and
            # the application code under measurement otherwise use Release settings.
            command.extend(["-configuration", "Release", "SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) DEBUG",
                            "ENABLE_TESTABILITY=YES", "ARCHS=arm64", "ONLY_ACTIVE_ARCH=YES"])
        with (out / (run + ".log")).open("w") as log:
            process = subprocess.run(command, cwd=destination, stdout=log, stderr=subprocess.STDOUT)
        if process.returncode:
            print(f"{run}: xcodebuild exited with {process.returncode}, see {run}.log", file=sys.stderr)
            if not (result / "Info.plist").is_file():
                process.check_returncode()
        record_results(result, out, run, args.device)
        process.check_returncode()
        completed_builds.add(label)


if __name__ == "__main__":
    main()
