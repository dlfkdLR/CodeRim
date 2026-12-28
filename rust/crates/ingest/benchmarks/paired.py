#!/usr/bin/env python3
"""Compare release collectors serially on the same disposable M0 input."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import sys
import tempfile

COMPAT = Path(__file__).resolve().parents[3] / "compat"
sys.path.insert(0, str(COMPAT / "baseline" / "macos"))
from benchmark import prepare


def digest(path):
    with path.open("rb") as stream:
        result = hashlib.sha256()
        for chunk in iter(lambda: stream.read(65536), b""):
            result.update(chunk)
    return result.hexdigest()


def compare(programs, count, repetitions):
    with tempfile.TemporaryDirectory(prefix="coderim-accounting-") as folder:
        root = Path(folder).resolve()
        source = prepare(root, count)
        size = source.stat().st_size
        append = (root / "append").stat().st_size
        samples = {key: [] for key in programs}
        order = list(programs)
        for run in range(repetitions):
            # Rotate first and last position. Do not run collectors concurrently.
            for key in order:
                work = root / "measurement"
                command = [sys.executable, "-B", COMPAT / "measure.py",
                           programs[key], "--sample", work, str(count)]
                result = json.loads(subprocess.check_output(command, timeout=260))
                assert result["replay_processed_bytes"] == 0
                assert result["replay_fingerprint_bytes"] == 0
                assert result["append_processed_bytes"] == append
                expected = size + append if key == "swift" else size
                assert result["append_fingerprint_bytes"] == expected
                samples[key].append(result)
                shutil.rmtree(work)
            order = order[1:] + order[:1]
        medians = {key: {name: median(item[name] for item in rows)
                         for name in rows[0]} for key, rows in samples.items()}
        return {"events": count, "size": size, "sha256": digest(source),
                "median": medians, "samples": samples}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rust", type=Path)
    parser.add_argument("--prior", type=Path, help="optional earlier Rust collector")
    parser.add_argument("--swift", type=Path, help="optional macOS 2.1.41 reference")
    parser.add_argument("--runs", type=int, choices=range(1, 11), default=5)
    args = parser.parse_args()
    programs = {name: binary.resolve(strict=True)
                for name, binary in [("rust", args.rust), ("prior", args.prior), ("swift", args.swift)]
                if binary is not None}
    report = {"platform": platform.system(), "arch": platform.machine(),
              "collector_sha256": {k: digest(v) for k, v in programs.items()},
              "runs_per_size": args.runs,
              "results": [compare(programs, n, args.runs) for n in [10_000, 100_000]]}
    print(json.dumps(report, indent=2, sort_keys=True))
