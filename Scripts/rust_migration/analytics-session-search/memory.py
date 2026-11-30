"""Allocator deltas after OS formatter warmup, live search, and clearing the view's rows."""

import argparse
import json
from pathlib import Path
from check import run


def analyze(out):
    results = []
    for arch in ["arm64", "x86_64"]:
        for distinct in [1, 64, 12000]:
            rows = [
                dict(
                    id=f"ID-{i}",
                    title=f"Fixture {i % 31}",
                    tokens=i % 5,
                    time=754234234 + (i % distinct) * 299,
                )
                for i in range(12000)
            ]
            job = dict(
                rows=rows,
                queries=["no such row", "searching again", "not here"],
                limit=100,
                memory=True,
            )
            for side in ["release", "previous", "candidate"]:
                values = json.loads(run(out, arch, side, job, "en_US", "Asia/Seoul"))
                results.append(
                    dict(
                        arch=arch,
                        side=side,
                        rows=len(rows),
                        distinctInstants=distinct,
                        outstandingHeapBytesAfterQueries=values[:3],
                        outstandingHeapBytesAfterClearingInputs=values[3],
                    )
                )
    (out / "memory.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    analyze(parser.parse_args().directory)
