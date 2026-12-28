#!/usr/bin/env python3
"""Measure only a disposable Swift 2.1.41 collector, separate from UI launch/idle."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def row(index):
    counter = {"input_tokens": index, "cached_input_tokens": index // 2,
               "output_tokens": index // 4}
    last = {"input_tokens": 1, "cached_input_tokens": int(index % 2 == 0),
            "output_tokens": int(index % 4 == 0)}
    event = {"timestamp": "2026-01-15T00:01:00Z", "type": "event_msg",
             "ordinal": index, "payload": {"type": "token_count", "info": {
                 "total_token_usage": counter, "last_token_usage": last}}}
    return (json.dumps(event, separators=(",", ":")) + "\n").encode()


def prepare(root, count):
    folder = root / "codex"
    folder.mkdir()
    file = folder / "stress.jsonl"
    with file.open("wb") as f:
        f.write(b'{"timestamp":"2026-01-15T00:00:00Z","type":"session_meta","payload":{"id":"stress","cwd":"/synthetic/Stress","model":"gpt-5.5"}}\n')
        for index in range(1, count + 1):
            f.write(row(index))
    (root / "append").write_bytes(row(count + 1))
    return file


def measure(binary, count, repetitions):
    with tempfile.TemporaryDirectory(prefix="coderim-perf-") as tmp:
        root = Path(tmp).resolve()
        file = prepare(root, count)
        records = []
        for index in range(repetitions):
            result = subprocess.run([binary, root / str(index), str(count)], capture_output=True,
                                    text=True, check=True, timeout=180)
            records.append(json.loads(result.stdout))
        return {
            "events": count,
            "size": file.stat().st_size,
            "sha256": hashlib.sha256(file.read_bytes()).hexdigest(),
            "samples": records,
            "median": {key: median(sample[key] for sample in records) for key in records[0]},
        }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("--runs", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    print(json.dumps([measure(args.reference.resolve(), size, args.runs)
                      for size in (10_000, 100_000)], sort_keys=True, indent=2))
