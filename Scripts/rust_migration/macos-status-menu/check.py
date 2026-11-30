#!/usr/bin/env python3
"""Compare the production macOS status item controllers on the active desktop."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import plistlib
import select
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SIDES = ("release", "rust")


def build(side, arch, archive, output):
    directory = output / side
    app = directory / "MenuProbe.app"
    binary = app / "Contents/MacOS/MenuProbe"
    binary.parent.mkdir(parents=True, exist_ok=True)
    metadata = {
        "CFBundleIdentifier": f"dev.coderim.migration.menu-probe.{side}",
        "CFBundleName": "MenuProbe", "CFBundleExecutable": binary.name,
        "CFBundlePackageType": "APPL", "LSUIElement": True,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(metadata))
    sources = []
    for name in ("StatusItemController.swift", "CodeRimMark.swift"):
        relative = Path("Sources/CodeRim/App") / name
        source = directory / name
        data = subprocess.check_output(["git", "show", f"v2.1.41:{relative}"], cwd=ROOT) if side == "release" else (ROOT / relative).read_bytes()
        source.write_bytes(data)
        sources.append(source)
    options = []
    if side == "rust":
        options.extend(["-DCODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive, "-lsqlite3"])
    subprocess.run(["xcrun", "swiftc", "-O", "-whole-module-optimization", "-warnings-as-errors",
                    "-swift-version", "6", "-target", f"{arch}-apple-macos14.0", *sources,
                    HERE / "AppServices.swift", HERE / "main.swift", *options, "-o", binary], check=True)
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", app], check=True)
    subprocess.run(["codesign", "--verify", "--strict", app], check=True)
    return binary


def observe(binary, *args):
    return json.loads(subprocess.check_output([binary, *args], timeout=12))


def capture(binary, path):
    with subprocess.Popen([binary, "--open"], stdout=subprocess.PIPE) as process:
        try:
            if not select.select([process.stdout], [], [], 8)[0]:
                raise RuntimeError("Timed out waiting for the probe's menu")
            observation = json.loads(process.stdout.readline())
            windows = [w for w in observation["windows"] if w["layer"] > 0 and w["bounds"]["Height"] >= 100]
            if len(windows) != 1:
                raise RuntimeError(f"Expected one owned menu window, got {windows}")
            window = windows[0]
            subprocess.run(["/usr/sbin/screencapture", "-x", "-o", f"-l{window['id']}", path],
                           check=True, timeout=4)
            return {"window": window, "role": observation["role"], "visibleChildren": observation["visibleChildren"],
                    "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
        finally:
            try:
                process.wait(timeout=6)
            except subprocess.TimeoutExpired:
                process.kill()


def compare_rasters(decoder, paths):
    rasters = [subprocess.check_output([decoder, path]).split(b"\n", 1) for path in paths]
    (size_a, a), (size_b, b) = rasters
    if size_a != size_b or len(a) != len(b):
        raise RuntimeError("The two popup sizes differ")
    return {
        "size": list(map(int, size_a.split())),
        "differentPixels": sum(a[i:i + 4] != b[i:i + 4] for i in range(0, len(a), 4)),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path, help="matching macOS Rust bridge static library")
    parser.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    parser.add_argument("--output", required=True, type=Path, help="new directory for probes and observations")
    parser.add_argument("--capture", action="store_true", help="compare the live, owned popup windows (screen capture access required)")
    parser.add_argument("--samples", default=0, type=int, help="number of interleaved startup and 400-update samples per executable")
    args = parser.parse_args()
    if args.samples < 0:
        parser.error("--samples must be nonnegative")
    args.output.mkdir(parents=True, exist_ok=False)
    with ThreadPoolExecutor(2) as pool:
        binaries = dict(zip(SIDES, pool.map(lambda side: build(side, args.arch, args.archive.resolve(strict=True), args.output), SIDES)))
    observations = {side: {"actions": observe(binary), "timings": []} for side, binary in binaries.items()}
    if observations["release"]["actions"] != observations["rust"]["actions"]:
        raise RuntimeError("Candidate menu properties or action dispatch differed from v2.1.41")
    if args.capture:
        decoder = args.output / "rgba"
        subprocess.run(["xcrun", "swiftc", HERE / "rgba.swift", "-o", decoder], check=True)
        paths = []
        for side, binary in binaries.items():
            path = args.output / f"{side}-popup.png"
            observations[side]["popup"] = capture(binary, path)
            observations[side]["statusButton"] = observe(binary, "--open", "--button")
            paths.append(path)
        observations["visual"] = compare_rasters(decoder, paths)
    for index in range(args.samples):
        for side in (SIDES if index % 2 else reversed(SIDES)):
            start = time.perf_counter_ns()
            sample = observe(binaries[side], "--bench")
            sample["processNs"] = time.perf_counter_ns() - start
            observations[side]["timings"].append(sample)
    (args.output / "observations.json").write_text(json.dumps(observations, indent=2) + "\n")
    if args.capture and observations["visual"]["differentPixels"]:
        raise RuntimeError("The captured popup pixels differ; inspect the two PNGs")


if __name__ == "__main__":
    main()
