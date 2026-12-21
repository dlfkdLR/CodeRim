#!/usr/bin/env python3
"""Compare process-level resource use in two isolated, folded, empty macOS app windows."""
import argparse
from contextlib import contextmanager
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import socket
import statistics
import subprocess
import tempfile
import time

from check_macos_data_rollback import PROFILE

COUNTERS = ("cpu_ms", "energy_nj", "disk_read_bytes", "disk_written_bytes",
            "interrupt_wakeups", "package_idle_wakeups", "logical_writes")


@contextmanager
def isolated_process(executable, directory, policy, launch_options=()):
    home, tmp = directory / "home", directory / "tmp"
    (home / ".codex/sessions").mkdir(parents=True, exist_ok=True)
    (home / "Library/Application Support").mkdir(parents=True, exist_ok=True)
    tmp.mkdir(exist_ok=True)
    bundle = executable.parents[2]
    build = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())["CFBundleVersion"]
    args = ["/usr/bin/sandbox-exec", "-D", "PERSONAL=" + str(Path.home().resolve()),
            "-D", "FIXTURE=" + str(directory), "-D", "APP=" + str(executable), "-f", policy,
            executable, "-registeredApplicationIdentity", f"{bundle}|{build}|CodeRimOpenRim",
            "-showEdgeNotch", "YES", "-notchVisibility", "onHover",
            "-SUEnableAutomaticChecks", "NO", "-SUAutomaticallyUpdate", "NO", *launch_options]
    environment = {"PATH": "/usr/bin:/bin", "CFFIXED_USER_HOME": str(home),
                   "TMPDIR": str(tmp) + "/", "LANG": "en_US.UTF-8"}
    started = time.monotonic()
    app = subprocess.Popen(args, env=environment, cwd=home, stdout=subprocess.DEVNULL)
    try:
        yield app, home, started
    finally:
        if app.poll() is None:
            app.terminate()
            try:
                app.wait(timeout=10)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait(timeout=5)


def measure(executable, directory, policy, observer, warmup, interval):
    with isolated_process(executable, directory, policy) as (app, home, _):
        deadline = time.monotonic() + 20
        initialized = home / "Library/Application Support/CodexMeter/CodexMeter.sqlite"
        while not initialized.is_file():
            if app.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("The isolated app did not open its usage database")
            time.sleep(0.05)
        time.sleep(warmup)
        def sample():
            if app.poll() is not None:
                raise RuntimeError("App exited before resource counters were sampled")
            return json.loads(subprocess.check_output([observer, str(app.pid)], timeout=30))
        begin = sample()
        start = time.monotonic()
        time.sleep(interval)
        end = sample()
        seconds = time.monotonic() - start
        if begin["visible_notches"] < 1 or begin["visible_notches"] != end["visible_notches"]:
            raise RuntimeError("The visible layer-25 notch count changed during sampling")
        difference = {key: end[key] - begin[key] for key in COUNTERS}
        if any(v < 0 for v in difference.values()):
            raise RuntimeError("A cumulative resource counter moved backwards")
        return {"start": begin, "end": end, "delta": difference, "seconds": seconds,
                "cpu_percent": difference["cpu_ms"] / (seconds * 10)}


@contextmanager
def observer_session(command, record_limit=4096):
    """Exchange one newline-delimited JSON response per request under its absolute deadline."""
    client, server = socket.socketpair()
    with client, server, subprocess.Popen(command, stdin=server, stdout=server) as process:
        server.close()

        def request(message, deadline):
            def remaining():
                seconds = deadline - time.monotonic()
                if seconds <= 0:
                    raise TimeoutError("Timed out waiting for the observer")
                return seconds

            client.settimeout(remaining())
            client.sendall(message)
            record = bytearray()
            while not record.endswith(b"\n"):
                client.settimeout(remaining())
                chunk = client.recv(4096)
                if not chunk:
                    raise RuntimeError("Observer exited before returning a record")
                record.extend(chunk)
                if len(record) > record_limit:
                    raise ValueError("Oversized observer record")
            return json.loads(record)

        try:
            yield request
        finally:
            if process.poll() is None:
                process.kill()


@contextmanager
def launch_sampler(observer, pid):
    with observer_session([observer, "--stream", str(pid)]) as request:
        yield lambda deadline: request(b"\n", deadline)


def launch_counters(sample):
    return {key: sample[key] for key in ("user_cpu_ms", "system_cpu_ms", "runnable_ms", "pageins", "disk_read_bytes")}



def launch_activity(events, observation):
    """Compare thread identity only within this launch, never across processes or reports."""
    absent = observation["notch_probe"]["last_absent_ms"]
    visible = observation["visible_window_ms"]
    # Use the full clock drift limit plus timestamp precision, not the measured
    # endpoint difference as an assertion of sub-millisecond accuracy.
    guard_ms = 1.001

    def position(ms):
        if ms - guard_ms > visible:
            return "after_visible_response"
        if absent is not None:
            if ms + guard_ms < absent["start"]:
                return "before_absent_request"
            if ms - guard_ms > absent["start"] and ms + guard_ms < visible:
                return "observation_interval"
        return "unknown"

    start = events["will_finish_ms"]
    if len(start) != 1:
        return {"unavailable": "missing or ambiguous willFinishLaunching"}
    origin, thread = start[0]

    def relation(other):
        if other is None or thread is None:
            return "unknown"
        return "same" if thread == other else "different"

    def single(items):
        if len(items) != 1 or items[0][0] <= origin:
            return {"count": len(items), "thread": "unknown", "position": "unknown"}
        ms, other = items[0]
        return {"count": 1, "ms": ms, "thread": relation(other), "position": position(ms)}

    # Delivery can be reordered. Equal event timestamps cannot establish order.
    panels = sorted(events["panel_ms"], key=lambda pair: pair[0])
    first = single(panels[:1])
    later = dict(before_absent_request=0, observation_interval=0, after_visible_response=0, unknown=0)
    last_before = None
    if len(panels) > 1 and panels[0][0] == panels[1][0]:
        first = {"count": 1, "thread": "unknown", "position": "unknown"}
    for ms, other in panels[1:]:
        label = position(ms) if first["thread"] == relation(other) == "same" else "unknown"
        later[label] += 1
        if label == "before_absent_request":
            last_before = ms
    return {"status_item": single(events["status_item_ms"]), "first_panel": first,
            "did_finish": single(events["did_finish_ms"]), "later_panels": later,
            "last_same_thread_panel_before_absent_ms": last_before}


def launch_stages(events, executable, process, offset, observation):
    """Use event times, never delivery times. Keep neither log text nor process identifiers."""
    def unique_fields(pairs):
        item = dict(pairs)
        if len(item) != len(pairs):
            raise ValueError("Ambiguous launch event")
        return item

    stages = {"will_finish_ms": None, "status_item_ms": None, "panel_ms": None}
    timeline = {name: [] for name in (*stages, "did_finish_ms")}
    for line in events:
        if not line.startswith(b"{"):
            continue
        try:
            item = json.loads(line, object_pairs_hook=unique_fields)
            if (type(item.get("processID")) is not int or item["processID"] != process["pid"]
                    or item.get("processImagePath") != str(executable)
                    or item.get("subsystem") != "dev.coderim.CodeRim"):
                continue
            stamp = datetime.datetime.fromisoformat(item["timestamp"])
            if stamp.tzinfo is None:
                continue
            instant = stamp.timestamp() - offset
            if not process["start"] <= instant <= process["end"]:
                continue
            category, message = item["category"], item["eventMessage"]
            if category == "lifecycle" and message == "willFinishLaunching":
                stage = "will_finish_ms"
            elif category == "lifecycle" and message == "didFinishLaunching":
                stage = "did_finish_ms"
            elif category == "statusitem" and message.startswith("status item installed (image: "):
                stage = "status_item_ms"
            elif category == "notch" and message.startswith("panel ") and " on screen " in message:
                stage = "panel_ms"
            else:
                continue
            elapsed = (instant - process["start"]) * 1000
            thread = item.get("threadID")
            if type(thread) is not int or not 0 < thread < 2**64:
                thread = None
            timeline[stage].append((elapsed, thread))
            if stage in stages and (stages[stage] is None or elapsed < stages[stage]):
                stages[stage] = elapsed
        except (KeyError, TypeError, AttributeError, ValueError, OverflowError):
            continue
    return stages, launch_activity(timeline, observation)


def diagnose_launch(executable, directory, policy, observer, *, phase):
    """Trace one launch after all measured pairs. Streaming can affect timing."""
    executable = executable.resolve()
    predicate = (f'processImagePath == "{executable}" AND subsystem == "dev.coderim.CodeRim" AND '
                 '(category == "lifecycle" OR category == "statusitem" OR category == "notch")')
    command = ["/usr/bin/log", "stream", "--style", "ndjson", "--level", "debug", "--predicate", predicate]
    process = {}
    if phase == "fresh_profile":
        directory.mkdir()
    with tempfile.TemporaryFile() as events, subprocess.Popen(command, stdout=events) as stream:
        try:
            time.sleep(1)
            if stream.poll() is not None:
                return {"unavailable": "log stream exited"}
            offset = time.time() - time.monotonic()
            result = launch(executable, directory, policy, observer, diagnostic=process, phases=(phase,))[phase]
            drift = abs(time.time() - time.monotonic() - offset) * 1000
            time.sleep(0.5)
            stopped = stream.poll() is not None
        finally:
            if stream.poll() is None:
                stream.terminate()
                try:
                    stream.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    stream.kill()
                    stream.wait(timeout=3)
        if stopped or drift > 1:
            return {"unavailable": "log stream interrupted" if stopped else "clock changed"}
        events.seek(0)
        stages, activity = launch_stages(events, executable, process, offset, result)
        return {"stages": stages, "activity": activity, "clock_drift_ms": drift, "observation": result}


def trace_pair(applications, root, policy, observer, order, *, prefix, consecutive):
    phases = ("fresh_profile", "reopened_profile")
    traces = {phase: {} for phase in phases}
    # Intel mirrors the measured pair, including a direct reopen of each private profile.
    # Keep the previous phase-first scheduling for the Apple Silicon comparison.
    schedule = ([(kind, phase) for kind in order for phase in phases] if consecutive else
                [(kind, phase) for phase in phases for kind in order])
    for kind, phase in schedule:
        if phase == "reopened_profile" and "unavailable" in traces["fresh_profile"][kind]:
            traces[phase][kind] = {"unavailable": "fresh diagnostic unavailable"}
            continue
        try:
            traces[phase][kind] = diagnose_launch(applications[kind], root / f"{prefix}-{kind}",
                                                  policy, observer, phase=phase)
        except (OSError, RuntimeError, subprocess.SubprocessError, ValueError) as error:
            traces[phase][kind] = {"unavailable": type(error).__name__}
    return traces


def recheck_footprint(app, observer, started):
    """Take one later reading. Never repair or substitute the contradictory measurement."""
    if app.poll() is not None:
        return {"unavailable": "app exited"}
    begin = time.monotonic()
    try:
        later = json.loads(subprocess.check_output([observer, str(app.pid)], timeout=2))
        end = time.monotonic()
        if app.poll() is not None:
            return {"unavailable": "app exited"}
        return {"start_ms": (begin - started) * 1000, "end_ms": (end - started) * 1000,
                "footprint_bytes": later["footprint_bytes"], "peak_footprint_bytes": later["peak_footprint_bytes"]}
    except (OSError, subprocess.SubprocessError, ValueError, TypeError, KeyError) as error:
        return {"unavailable": type(error).__name__}


def launch(executable, directory, policy, observer, *, diagnostic=None, phases=("fresh_profile", "reopened_profile")):
    records = {}
    db = directory / "home/Library/Application Support/CodexMeter/CodexMeter.sqlite"
    for phase in phases:
        # A second process could recreate a lost database before the first probe.
        if phase == "reopened_profile" and not db.is_file():
            raise RuntimeError("The profile from the first launch was lost")
        with isolated_process(executable, directory, policy) as (app, _, started):
            if phase == "reopened_profile" and not db.is_file():
                raise RuntimeError("The profile from the first launch was lost")
            with launch_sampler(observer, app.pid) as read_sample:
                first_probe = None
                last_absent = None
                last_absent_sample = None
                previous_end = None
                previous_start_ms = previous_reads = 0
                largest_read = None
                total_probe_ms = longest_probe_ms = longest_gap_ms = 0.0
                polls = 0
                while time.monotonic() < started + 30:
                    if app.poll() is not None:
                        raise RuntimeError("The isolated app exited before its window appeared")
                    poll_start = (time.monotonic() - started) * 1000
                    sample = read_sample(started + 30)
                    poll_end = (time.monotonic() - started) * 1000
                    # Keep constant space even when WindowServer is unavailable for many probes.
                    duration = poll_end - poll_start
                    total_probe_ms += duration
                    longest_probe_ms = max(longest_probe_ms, duration)
                    if previous_end is not None:
                        longest_gap_ms = max(longest_gap_ms, poll_start - previous_end)
                    # rusage precedes the window query. Bound a read increase by the
                    # previous request's start and this response's end. The first
                    # interval starts at spawn. No extra reads or sampling passes.
                    reads = sample["disk_read_bytes"]
                    if reads < previous_reads:
                        raise RuntimeError("The launch disk read counter moved backwards")
                    increase = reads - previous_reads
                    if increase and (largest_read is None or increase > largest_read["bytes"]):
                        largest_read = {"start_ms": previous_start_ms, "end_ms": poll_end,
                                        "bytes": increase, "probe": polls + 1}
                    previous_start_ms, previous_reads = poll_start, reads
                    previous_end = poll_end
                    polls += 1
                    if first_probe is None:
                        first_sample = sample
                        first_probe = {"start_ms": poll_start, "end_ms": poll_end,
                                       "visible_notches": sample["visible_notches"], "cpu_ms": sample["cpu_ms"]}
                    if sample["visible_notches"] > 0:
                        break
                    if sample["visible_notches"] == 0:
                        last_absent = {"start": poll_start, "end": poll_end}
                        last_absent_sample = sample
                    time.sleep(0.01)
                else:
                    raise RuntimeError("The isolated app did not show a notch")
            while not db.is_file():
                if app.poll() is not None or time.monotonic() >= started + 30:
                    raise RuntimeError("The isolated app did not initialize its database")
                time.sleep(0.01)
            if diagnostic is not None:
                diagnostic.update(pid=app.pid, start=started, end=time.monotonic())
            follow_up = None
            if sample["peak_footprint_bytes"] < sample["footprint_bytes"]:
                follow_up = recheck_footprint(app, observer, started)
        # The native observer reads process counters before querying WindowServer.
        # Probe time can overlap app work. Never subtract it from the visibility measurement.
        records[phase] = {
            "visible_window_ms": poll_end,
            "sample": sample,
            "notch_probe": {
                "count": polls, "first": first_probe, "last_absent_ms": last_absent,
                "last_absent_cpu_ms": last_absent_sample["cpu_ms"] if last_absent_sample else None,
                "first_visible_start_ms": poll_start,
                "total_probe_ms": total_probe_ms, "longest_probe_ms": longest_probe_ms,
                "longest_gap_ms": longest_gap_ms if polls > 1 else None,
                "largest_read_interval": largest_read,
                "first_counters": launch_counters(first_sample),
                "last_absent_counters": launch_counters(last_absent_sample) if last_absent_sample else None,
            },
        }
        if follow_up is not None:
            records[phase]["footprint_follow_up"] = follow_up
    return records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--pairs", type=int, default=3)
    parser.add_argument("--warmup", type=float, default=15)
    parser.add_argument("--seconds", type=float, default=65)
    parser.add_argument("--launch", action="store_true", help="time process launch to the first visible notch on a new and retained profile")
    parser.add_argument("--launch-first", choices=("reference", "candidate"),
                        help="app to start first in the first launch pair (default: reference)")
    args = parser.parse_args()
    if args.launch_first is not None and not args.launch:
        parser.error("--launch-first requires --launch")
    if args.pairs < 1 or args.warmup < 0 or args.seconds <= 0:
        parser.error("Invalid sampling window or pair count")
    initial_order = ("candidate", "reference") if args.launch_first == "candidate" else ("reference", "candidate")
    report = {"os": platform.platform(), "warmup_s": args.warmup, "interval_s": args.seconds,
              "power_source": subprocess.check_output(["pmset", "-g", "batt"], text=True).splitlines()[0],
              "scope": "Main app PID. Empty profile, network and personal home blocked. No control of concurrent system load.",
              "sha256": {}, "samples": []}
    if args.launch:
        report["launch_first"] = initial_order[0]
        report.pop("warmup_s")
        report.pop("interval_s")
        report["scope"] = ("Process spawn to the first observed layer-25 notch. One new profile and one reopen per pair. "
                           "OS file caches are uncontrolled; network and personal home are blocked.")
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="coderim-idle-") as name:
        root = Path(name)
        observer = root / "process-usage"
        subprocess.run(["xcrun", "clang", "-O2", "-Wall", "-Wextra", "-Werror",
                        Path(__file__).with_name("mac_process_usage.c"), "-framework", "CoreGraphics",
                        "-framework", "CoreFoundation", "-o", observer], check=True)
        policy = root / "fixture.sb"
        policy.write_text(PROFILE)
        applications = {}
        for kind in ("reference", "candidate"):
            bundle = root / kind / "CodeRim.app"
            bundle.parent.mkdir()
            subprocess.run(["ditto", getattr(args, kind), bundle], check=True)
            subprocess.run(["codesign", "--verify", "--strict", "--deep", bundle], check=True)
            applications[kind] = bundle / "Contents/MacOS/CodeRim"
            with applications[kind].open("rb") as stream:
                report["sha256"][kind] = hashlib.file_digest(stream, "sha256").hexdigest()
        for pair in range(args.pairs):
            order = initial_order if pair % 2 == 0 else initial_order[::-1]
            for kind in order:
                run = root / f"{pair}-{kind}"
                run.mkdir()
                if args.launch:
                    result = launch(applications[kind], run, policy, observer)
                    print(kind, pair + 1, *(round(p["visible_window_ms"], 2) for p in result.values()), flush=True)
                else:
                    result = measure(applications[kind], run, policy, observer, args.warmup, args.seconds)
                    print(kind, pair + 1, round(result["cpu_percent"], 3), flush=True)
                report["samples"].append({"pair": pair + 1, "app": kind, **result})
        if (args.launch and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
                and platform.machine() in ("arm64", "x86_64")):
            # Keep the optional trace out of the measured series and the primary verdict.
            intel = platform.machine() == "x86_64"
            traces = trace_pair(applications, root, policy, observer, initial_order,
                                prefix="trace", consecutive=intel)
            report["separate_launch_diagnostics"] = traces["fresh_profile"]
            report["separate_reopen_diagnostics"] = traces["reopened_profile"]
            if intel:
                report["reverse_order_diagnostics"] = trace_pair(
                    applications, root, policy, observer, initial_order[::-1], prefix="reverse", consecutive=True)
    report["median"] = {}
    for kind in ("reference", "candidate"):
        samples = [r for r in report["samples"] if r["app"] == kind]
        if args.launch:
            report["median"][kind] = {
                phase: statistics.median(r[phase]["visible_window_ms"] for r in samples)
                for phase in ("fresh_profile", "reopened_profile")
            }
            continue
        report["median"][kind] = {k: statistics.median(r["delta"][k] for r in samples) for k in COUNTERS}
        report["median"][kind]["cpu_percent"] = statistics.median(r["cpu_percent"] for r in samples)
        for key in ("resident_bytes", "footprint_bytes", "peak_footprint_bytes"):
            report["median"][kind][key] = statistics.median(r["end"][key] for r in samples)
    with args.output.open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")


if __name__ == "__main__":
    main()
