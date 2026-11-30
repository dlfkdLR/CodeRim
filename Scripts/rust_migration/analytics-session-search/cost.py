"""Paired search CPU on the same normal macOS presentation entry points."""

import argparse
import json
import statistics
from pathlib import Path
from check import run


def measure(out):
    measurements = {}
    for arch in ["arm64", "x86_64"]:
        for size, shape in [
            (1, "sparse"),
            (16, "sparse"),
            (1500, "shared"),
            (1500, "distinct"),
            (1500, "names"),
            (1500, "empty"),
        ]:
            rows = [
                dict(
                    id=f"chat-{i}",
                    title=f"Résumé group {i % 29}",
                    time=746754321 + (i % 17 if shape == "shared" else i * 301),
                    tokens=(i * 11) % 93,
                )
                for i in range(size)
            ]
            queries = {
                "names": ["resume", "group"],
                "empty": ["", "  "],
                "shared": ["no such chat", "2024", "T", "01:01", "65"],
                "distinct": ["not present", "10", "Dec", "2024-", "réSUMé 2"],
            }.get(shape, ["25", "absent", "Résumé", "Dec"])
            rounds = 100 if size == 1 else 12 if size < 100 else 2
            record = {}
            for sample in range(6):
                order = ["release", "previous", "candidate"]
                if sample % 2:
                    order.reverse()
                for side in order:
                    ns, checksum = map(
                        int,
                        run(
                            out,
                            arch,
                            side,
                            dict(rows=rows, queries=queries, limit=100, rounds=rounds),
                            "en_US",
                            "America/Los_Angeles",
                        ).split(),
                    )
                    record.setdefault(side, []).append(
                        [ns / 1e6 / rounds / len(queries), checksum]
                    )
            assert len({row[1] for samples in record.values() for row in samples}) == 1
            measurements[f"{arch}-{size}-{shape}"] = dict(
                samples=record,
                medianMs={
                    k: statistics.median(x[0] for x in v) for k, v in record.items()
                },
            )
            (out / "cost.json").write_text(json.dumps(measurements, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    measure(parser.parse_args().directory)
