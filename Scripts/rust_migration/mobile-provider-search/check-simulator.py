#!/usr/bin/env python3
"""Measure the app process while searching the actual iPhone provider screen in three builds."""
import argparse
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PREVIOUS = "e2b2d4ac"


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", required=True, help="Available iPhone Simulator UDID")
    parser.add_argument("--out", type=Path, required=True, help="New directory for source and results")
    parser.add_argument("--candidate", default="HEAD")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    for label, revision in [("previous", PREVIOUS), ("candidate", args.candidate), ("published", "v2.1.41")]:
        destination = out / label
        stage(revision, destination)
        result = out / (label + ".xcresult")
        command = [
            "xcodebuild", "test", "-project", "iOS/CodeRimMobile.xcodeproj", "-scheme", "CodeRimMobile",
            "-destination", "platform=iOS Simulator,id=" + args.device, "-parallel-testing-enabled", "NO",
            "-derivedDataPath", out / (label + "-build"), "-resultBundlePath", result,
            "-only-testing:CodeRimMobileUITests/ProviderSearchMeasurement/testSearch",
        ]
        with (out / (label + ".log")).open("w") as log:
            subprocess.run(command, cwd=destination, stdout=log, stderr=subprocess.STDOUT, check=True)
        with (out / (label + "-metrics.json")).open("w") as metrics:
            subprocess.run(["xcrun", "xcresulttool", "get", "test-results", "metrics", "--path", result],
                           stdout=metrics, check=True)


if __name__ == "__main__":
    main()
