#!/usr/bin/env python3
"""Measure optimized synthetic one-provider macOS panels with live idle timers."""
import argparse
import ctypes
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import selectors
from statistics import median
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[4]
BUILD = ROOT / ".build/rust-rewrite"


def measure_machine():
    snapshot = subprocess.check_output(["top", "-l", "1", "-n", "0"], text=True)
    return {
        "utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "loadAverage": [round(n, 2) for n in os.getloadavg()],
        "cpu": next(s.strip() for s in snapshot.splitlines() if s.startswith("CPU usage:")),
        "memory": next(s.strip() for s in snapshot.splitlines() if s.startswith("PhysMem:")),
        "swap": sysctl("vm.swapusage"),
    }


def sysctl(name):
    return subprocess.check_output(["sysctl", "-n", name], text=True).strip()


def check(code):
    if code != 0:
        errno = ctypes.get_errno()
        raise OSError(errno, os.strerror(errno))


def clock_ratio(lib):
    timebase = (ctypes.c_uint32 * 2)()
    check(lib.mach_timebase_info(ctypes.byref(timebase)))
    return timebase[0] / timebase[1]


def stats(lib, process):
    if process.poll() is not None:
        raise RuntimeError("Panel exited during the idle measurement")
    # sys/resource.h, rusage_info_v4: 16-byte UUID then 35 uint64_t counters.
    buf = (ctypes.c_uint64 * 37)()
    check(lib.proc_pid_rusage(process.pid, 4, ctypes.byref(buf)))
    return dict(cpu_ticks=buf[2] + buf[3], packageIdleWakeups=buf[4],
                interruptWakeups=buf[5], residentBytes=buf[8], footprintBytes=buf[9],
                peakFootprintBytes=buf[30], at=time.monotonic_ns())


def launch(tool, home):
    home.mkdir()
    env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(home), "TMPDIR": str(home),
           "CFFIXED_USER_HOME": str(home), "TZ": "UTC", "LANG": "en_US.UTF-8",
           "CODERIM_SYNTHETIC_PANEL": "1"}
    started = time.monotonic_ns()
    p = subprocess.Popen([tool], env=env, cwd=home, stdout=subprocess.PIPE)
    try:
        with selectors.DefaultSelector() as ready:
            ready.register(p.stdout, selectors.EVENT_READ)
            if not ready.select(30) or p.stdout.readline() != b"READY\n":
                raise RuntimeError(f"Missing first frame: {tool.name}")
        return p, (time.monotonic_ns() - started) / 1e6
    except BaseException:
        p.kill()
        p.wait()
        raise


def reap(p):
    p.terminate()
    _, code, usage = os.wait4(p.pid, 0)
    p.returncode = os.waitstatus_to_exitcode(code)
    p.stdout.close()
    # ru_maxrss on Darwin uses bytes. proc_pid_rusage also exposes a different
    # peak, the physical footprint for the whole process lifetime.
    return usage.ru_maxrss


def run(seconds, pairs, tools):
    lib = ctypes.CDLL(None, use_errno=True)
    ratio = clock_ratio(lib)
    result = {
        "cpu": sysctl("machdep.cpu.brand_string"),
        "cores": int(sysctl("hw.logicalcpu")),
        "memoryBytes": int(sysctl("hw.memsize")),
        "macOS": platform.mac_ver()[0],
        "arch": platform.machine(),
        "machTimebaseNsPerTick": ratio,
        "idleSeconds": seconds,
        "pairs": pairs,
        "workload": ("One right Codex ring (60% used). Synthetic panel only. "
                     + ("Sequential starts, overlapping idle windows." if seconds else "Sequential starts and exits.")),
        "machine": [measure_machine()],
    }
    print("Before launch", result["machine"][0], flush=True)
    samples = result["samples"] = []
    processes = []
    with tempfile.TemporaryDirectory(prefix="coderim-synthetic-panel-") as tmp:
        try:
            for pair in range(1, pairs + 1):
                order = ("swift", "rust") if pair % 2 else ("rust", "swift")
                for name in order:
                    proc, ms = launch(tools[name], Path(tmp) / f"{name}-{pair}")
                    processes.append(proc)
                    samples.append({"pair": pair, "panel": name, "launchMs": round(ms, 3)})
                    print(name, pair, f"first frame {ms:.3f}ms", flush=True)
                    if not seconds:
                        samples[-1]["peakResidentBytes"] = reap(proc)
            if seconds:
                baseline, end = idle(lib, processes, seconds, result)
            else:
                baseline, end = [], []
            for sample, proc, start, finish in zip(samples, processes, baseline, end):
                elapsed = finish["at"] - start["at"]
                cpu = (finish["cpu_ticks"] - start["cpu_ticks"]) * ratio
                sample.update(durationSeconds=round(elapsed / 1e9, 6),
                              cpuMs=round(cpu / 1e6, 6),
                              cpuPercentOfOneCore=round(100 * cpu / elapsed, 6),
                              packageIdleWakeups=finish["packageIdleWakeups"] - start["packageIdleWakeups"],
                              interruptWakeups=finish["interruptWakeups"] - start["interruptWakeups"],
                              endResidentBytes=finish["residentBytes"],
                              endFootprintBytes=finish["footprintBytes"],
                              peakFootprintBytes=finish["peakFootprintBytes"],
                              peakResidentBytes=reap(proc))
        finally:
            for p in processes:
                if p.poll() is None:
                    p.kill()
                    p.wait()
    result["machine"].append(measure_machine())
    result["summary"] = {}
    for name in tools:
        metrics = {}
        for key in samples[0]:
            if key not in ("pair", "panel"):
                values = [v[key] for v in samples if v["panel"] == name]
                metrics[key] = dict(median=median(values), minimum=min(values), maximum=max(values))
        result["summary"][name] = metrics
    return result


def idle(lib, processes, seconds, result):
    time.sleep(2)
    baseline = [stats(lib, p) for p in processes]
    deadline = time.monotonic() + seconds
    while deadline - time.monotonic() > 65:
        time.sleep(60)
        result["machine"].append(measure_machine())
        print("Idle", result["machine"][-1], flush=True)
    time.sleep(max(deadline - time.monotonic(), 0))
    return baseline, [stats(lib, p) for p in processes]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--swift", type=Path, default=BUILD / "mac-baseline/swift-panel")
    target = {"arm64": "aarch64", "x86_64": "x86_64"}[platform.machine()] + "-apple-darwin"
    parser.add_argument("--rust", type=Path, default=ROOT / "rust/target" / target / "release/examples/idle")
    parser.add_argument("--pairs", type=int, default=5)
    parser.add_argument("--seconds", type=int, default=600, help="Set 0 for launch-only runs without overlap")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists() or not (0 <= args.seconds <= 1200 and 1 <= args.pairs <= 10):
        parser.error("Use a new output path, 0 to 1200 seconds and 1 to 10 paired samples")
    data = run(args.seconds, args.pairs,
               {"swift": args.swift.resolve(strict=True), "rust": args.rust.resolve(strict=True)})
    with args.output.open("x") as f:
        f.write(json.dumps(data, indent=2) + "\n")
    print(json.dumps(data["summary"], indent=2), flush=True)
