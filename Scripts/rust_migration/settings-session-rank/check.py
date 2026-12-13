#!/usr/bin/env python3
"""Compare the actual Usage settings session ranking against v2.1.41 under Foundation locales."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"
PRESENTATION = "Sources/CodeRim/Settings/Panes/UsageAnalyticsPresentation.swift"


def build(work, variant, arch, archive):
    work.mkdir()
    def stage(path, end=None):
        raw = (subprocess.check_output(["git", "show", f"{RELEASE}:{path}"], cwd=ROOT) if variant == "release"
               else (ROOT / path).read_bytes())
        result = work / Path(path).name
        result.write_bytes(raw[:raw.index(end)] if end else raw)
        return result

    flags = ["swiftc", "-target", arch + "-apple-macos14.0", "-O", "-whole-module-optimization",
             "-swift-version", "6", "-warnings-as-errors", "-package-name", "CodeRim"]
    core = [stage("Sources/CodeRimUsageCore/" + file + ".swift") for file in ("TokenUsage", "UsageSnapshot")]
    subprocess.run([*flags, "-parse-as-library", "-static", "-emit-library", "-emit-module",
                    "-module-name", "CodeRimUsageCore", "-emit-module-path", work / "CodeRimUsageCore.swiftmodule",
                    *core, "-o", work / "libCodeRimUsageCore.a"], check=True)
    extra = (["-D", "RELEASE_RANKING"] if variant == "release" else
             ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive, "-lsqlite3"])
    exe = work / "reader"
    subprocess.run([*flags, "-I", work, "-L", work, "-lCodeRimUsageCore",
                    stage("Sources/CodeRim/Domain/AnalyticsModels.swift"), stage(PRESENTATION, b"struct SettingsUsageActivityKey:"),
                    HERE / "main.swift", *extra, "-o", exe], check=True)
    return exe


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--archive", required=True, type=Path)
    p.add_argument("--arch", default=platform.machine())
    p.add_argument("--benchmark-output", type=Path)
    args = p.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        bins = {label: build(root / label, label, args.arch, args.archive.resolve(strict=True))
                for label in ("release", "candidate")}
        for locale, timezone in [("en_US", "America/Los_Angeles"), ("ko_KR", "Asia/Seoul"), ("de_DE", "Europe/Berlin")]:
            run = lambda exe: subprocess.check_output([exe, "-AppleLocale", locale], env={**os.environ, "TZ": timezone})
            baseline, candidate = [run(exe) for exe in bins.values()]
            assert candidate == baseline, f"{locale}: session rows, order or match count differed"
            print(args.arch, locale, len(json.loads(candidate)), hashlib.sha256(candidate).hexdigest())
        if args.benchmark_output:
            samples = {}
            for n, limit, shape, rounds in [(5, 5, "mixed", 3000), (100, 100, "ties", 280),
                    (1000, 5, "mixed", 200), (3000, 100, "mixed", 80), (3000, 100, "ties", 80),
                    (3000, 5, "ascii-mixed", 80), (3000, 5, "ascii-ties", 80)]:
                row = {label: [] for label in bins}
                for i in range(5):
                    checksum = set()
                    for label in list(row)[::1 if i % 2 == 0 else -1]:
                        output = subprocess.check_output([bins[label], "measure", str(n), str(limit), shape, str(rounds)])
                        ns, total = map(int, output.split())
                        row[label].append(ns)
                        checksum.add(total)
                    assert len(checksum) == 1
                samples[f"{n}-{limit}-{shape}"] = {"samplesNs": row, "medianNs": {k: statistics.median(v) for k, v in row.items()}}
            args.benchmark_output.write_text(json.dumps(samples, indent=2) + "\n")


if __name__ == "__main__":
    main()
