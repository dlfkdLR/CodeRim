#!/usr/bin/env python3
"""Measure complete SessionList updates in three mounted AppKit executables."""

import argparse
import itertools
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    modes = ("public", "previous", "candidate")
    orders = list(itertools.permutations(modes))
    samples = {count: {mode: [] for mode in modes} for count in (1, 12, 60)}
    with tempfile.TemporaryDirectory(prefix="coderim-session-render-") as directory:
        env = {
            **os.environ,
            "CFFIXED_USER_HOME": directory,
            "TZ": "UTC",
            "LANG": "en_US.UTF-8",
            "SWIFT_DETERMINISTIC_HASHING": "1",
        }
        for round_index, order in enumerate(orders):
            for count in list(samples) if round_index % 2 == 0 else reversed(samples):
                for mode in order:
                    line = subprocess.check_output(
                        [
                            args.binaries / mode / "session-list",
                            directory,
                            "bench",
                            str(count),
                        ],
                        text=True,
                        env=env,
                        timeout=25,
                    ).strip()
                    size, nanoseconds = line.split()
                    if int(size) != count or float(nanoseconds) <= 0:
                        raise ValueError(
                            f"Unexpected duration for {count} sessions in {mode}: {line}"
                        )
                    samples[count][mode].append(float(nanoseconds))
    medians = {
        count: {mode: median(values) for mode, values in groups.items()}
        for count, groups in samples.items()
    }
    receipt = {
        "unit": "process CPU nanoseconds per mounted view update",
        "updatesPerRun": 45,
        "order": orders,
        "samples": samples,
        "medians": medians,
    }
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(medians, indent=2))


if __name__ == "__main__":
    main()
