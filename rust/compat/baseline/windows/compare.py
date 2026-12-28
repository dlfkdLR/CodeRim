#!/usr/bin/env python3
"""Alternate fresh 2.1.41 .NET and Rust collectors on the exact shared bytes."""
import argparse
from contextlib import closing
import hashlib
import json
import math
from pathlib import Path
import platform
import sqlite3
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
COMPAT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent / "macos"))
from benchmark import prepare


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stored_totals(path, legacy):
    # Windows v2 stores net input, Rust stores input including cache reads/writes.
    inputs = "input + cached + coalesce(written, 0)" if legacy else "input"
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        result = db.execute(
            f"SELECT count(*), sum({inputs}), sum(cached), sum(output) FROM events"
        ).fetchone()
    return dict(zip(("events", "input", "cached", "output"), result))


def summarize(samples):
    return {
        "samples": samples,
        "median": {k: median(s[k] for s in samples) for k in samples[0]},
        "range": {k: [min(s[k] for s in samples), max(s[k] for s in samples)]
                  for k in samples[0]},
    }


def compare(binaries, baseline, runs):
    count = baseline["events"]
    with tempfile.TemporaryDirectory(prefix="coderim-win-measure-") as tmp:
        root = Path(tmp).resolve()
        source = prepare(root, count)
        size = source.stat().st_size
        extra = (root / "append").stat().st_size
        if digest(source) != baseline["sha256"] or size != baseline["size"]:
            raise ValueError("The input differs from the Swift release sample")
        samples = {label: [] for label in binaries}
        order = list(binaries)
        n = count + 1
        expected = {"events": n, "input": n, "cached": n // 2, "output": n // 4}
        for i in range(runs):
            for label in order:
                output = root / f"{label}-{i}"
                command = [sys.executable, "-B", COMPAT / "measure.py", binaries[label],
                           "--sample", output, str(count)]
                sample = json.loads(subprocess.check_output(command, timeout=260))
                legacy = label == "dotnet"
                if stored_totals(output / "usage.sqlite", legacy) != expected:
                    raise ValueError("Reopened SQLite totals differ from fixture")
                if (sample["peak_rss_bytes"] <= 0 or sample["replay_processed_bytes"]
                        or sample["replay_fingerprint_bytes"]
                        or sample["append_processed_bytes"] != extra + (size if legacy else 0)
                        or sample["append_fingerprint_bytes"] != (0 if legacy else size)):
                    raise ValueError("Unexpected memory or logical bytes read")
                if any(not math.isfinite(sample[step + "_seconds"]) or sample[step + "_seconds"] <= 0
                       for step in ("initial", "replay", "append")):
                    raise ValueError("Missing elapsed time")
                samples[label].append(sample)
            order.reverse()
        return {"events": count, "size": size, "sha256": digest(source),
                "appendSize": extra, "appendSha256": digest(root / "append"),
                "reopenedTotals": expected, **{k: summarize(v) for k, v in samples.items()}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dotnet", type=Path, help="2.1.41 collector adapter executable")
    parser.add_argument("rust", type=Path, help="release examples/collect executable")
    parser.add_argument("--runs", type=int, default=5, choices=range(5, 11))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.exists() or sys.platform not in ("darwin", "win32"):
        parser.error("Expected a new file on Windows or macOS")
    binaries = {"dotnet": args.dotnet.resolve(strict=True), "rust": args.rust.resolve(strict=True)}
    baseline = json.loads((HERE.parent / "macos/release-samples.json").read_text(encoding="utf-8"))
    if [item["events"] for item in baseline] != [10000, 100000]:
        raise ValueError("Both required sample sizes must be supplied")
    report = {
        "scope": "collector-only",
        "os": platform.system(), "architecture": platform.machine(), "version": platform.version(),
        "runs": args.runs,
        "executables": {k: digest(v) for k, v in binaries.items()},
        "adapter": digest(binaries["dotnet"].with_name("CodeRim.Core.Tests.dll")),
        "core": digest(binaries["dotnet"].with_name("CodeRim.Core.dll")),
        "usageCore": digest(binaries["dotnet"].with_name("CodeRim.UsageCore.dll")),
        "cases": [compare(binaries, b, args.runs) for b in baseline],
    }
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(report, out, sort_keys=True, indent=2)
        out.write("\n")
    for case in report["cases"]:
        print(case["events"], "events. Verified both persisted totals.", case["reopenedTotals"])
