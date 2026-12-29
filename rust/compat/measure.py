#!/usr/bin/env python3
"""Collect isolated samples using the Swift runner's exact synthetic bytes."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parent
sys.path.insert(0, str(BASE / "baseline/macos"))
from benchmark import prepare


def measure(binary, work, count):
    command = [binary, work, str(count)]
    if sys.platform == "darwin":
        # The parent owns no other children. ru_maxrss is bytes on macOS.
        import resource
        result = json.loads(subprocess.check_output(command, timeout=240))
        result["peak_rss_bytes"] = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        return result
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        class Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD),
                        ("peak", ctypes.c_size_t), ("rest", ctypes.c_size_t * 7)]
        with subprocess.Popen(command, stdout=subprocess.PIPE) as child:
            data, _ = child.communicate(timeout=240)
            if child.returncode != 0:
                raise RuntimeError("benchmark failed")
            result = json.loads(data)
            counters = Counters()
            counters.cb = ctypes.sizeof(counters)
            if not ctypes.windll.psapi.GetProcessMemoryInfo(
                    wintypes.HANDLE(int(child._handle)), ctypes.byref(counters), counters.cb):
                raise ctypes.WinError()
            result["peak_rss_bytes"] = counters.peak
            return result
    return json.loads(subprocess.check_output(command, timeout=240))


def collect(binary, count, runs):
    with tempfile.TemporaryDirectory(prefix="coderim-rust-perf-") as tmp:
        root = Path(tmp).resolve()
        source = prepare(root, count)
        samples = [json.loads(subprocess.check_output(
            [sys.executable, "-B", __file__, binary, "--sample", root / str(i), str(count)],
            timeout=250)) for i in range(runs)]
        return {"events": count, "size": source.stat().st_size,
                "sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
                "samples": samples, "median": {k: median(item[k] for item in samples) for k in samples[0]}}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--runs", type=int, default=5, choices=range(1, 11))
    parser.add_argument("--sample", nargs=2, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.sample:
        print(json.dumps(measure(args.binary.resolve(), *args.sample)))
    else:
        print(json.dumps([collect(args.binary.resolve(), count, args.runs)
                          for count in (10000, 100000)], indent=2, sort_keys=True))
