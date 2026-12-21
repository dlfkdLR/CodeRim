"""Physical Mac checks. Only the synthetic, isolated desktop may launch test copies."""

import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import plistlib
import runpy
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile


SIDES = ("reference", "candidate")
PHASES = ("fresh_profile", "reopened_profile")
TOOLS = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
CHECKS = ("Launch samples", "Idle samples", "Data rollback", "Settings", "Populated Usage",
          "Menu actions and popup", "Recovery alerts")
ISOLATION = ("Use --isolated-desktop only from a new, logged-in local QA account without "
             "personal data, credentials or running CodeRim/CodexMeter instances. "
             "Use trusted packages and keep the desktop unlocked, dark and undisturbed.")


def _settings_order(first):
    if first is None:
        return [f"{side}/{mode}" for side in SIDES for mode in ("Dark", "Light")]
    second = "reference" if first == "candidate" else "candidate"
    return [f"{first}/Dark", f"{second}/Dark", f"{second}/Light", f"{first}/Light"]


def _scope(args):
    only = getattr(args, "mac_only", None)
    selected = {None: CHECKS, "settings": CHECKS[3:5], "recovery": CHECKS[6:]}[only]
    results = {"checks": []}
    if only:
        results["macOnly"] = only
        for name in CHECKS:
            if name not in selected:
                results["checks"].append(dict(name=name, status="UNVERIFIED",
                                              detail=f"Not run with --mac-only {only}."))
    if getattr(args, "settings_first", None):
        results["settingsFirst"] = args.settings_first
    return selected, results


def plan(args, root):
    only = getattr(args, "mac_only", None)
    first = getattr(args, "settings_first", None)
    steps = [
        ISOLATION,
        "Use native Python 3.11+, Xcode tools and sandbox-exec.",
        "Check signed Universal v2.1.41 and distinct migration .app inputs. "
        "Run only temporary copies. No system appearance switch or settings reset.",
    ]
    if only:
        steps.append(f"Only {only}. Other required checks remain UNVERIFIED.")
    else:
        steps.extend([
            "Compare six alternating fresh/reopened launch pairs and three 90-second idle pairs "
            "after 45 seconds of warm-up. Keep this Mac on the same power source.",
            "Exercise upgrade, rollback and replay using a disposable SQLite database.",
        ])
    if only != "recovery":
        steps.extend([
            "Use pkg-config and libpng. Enable Accessibility and Screen Recording for the test launcher.",
            "Compare 24 Settings and four populated Usage pairs, repeat captures and accessibility trees. "
            "Keep raw captures and diagnostics private.",
            "Order for each Settings suite: " + ", ".join(_settings_order(first)),
        ])
        if not only:
            steps.append("Compare menu actions and the owned popup.")
    if only != "settings":
        steps.append(("Required" if only else "Optional") + " --package-bridge ARCHIVE SHA256 from the "
                     "candidate package build for source-built recovery alert probes. Use --repo with the "
                     "matching source checkout and v2.1.41 Git object. First probe: "
                     + (getattr(args, "recovery_first", None) or "published")
                     + ". Full update, restart and signing checks remain separate.")
    return steps


def _digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def _environment(work):
    # The existing sandbox denies Path.home() and uses a disposable CFFIXED_USER_HOME.
    # Never redirect HOME to a fixture here: it would change the denied directory.
    import pwd
    home = Path(pwd.getpwuid(os.getuid()).pw_dir).resolve(strict=True)
    if Path.home().resolve(strict=True) != home:
        raise ValueError("Unexpected home directory")
    return {"PATH": TOOLS, "HOME": str(home), "TMPDIR": str(work) + "/",
            "LANG": "en_US.UTF-8", "CLANG_MODULE_CACHE_PATH": str(work / "modules"),
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TERMINAL_PROMPT": "0", "GIT_NO_LAZY_FETCH": "1"}


def _command(argv, env, work, timeout, log=None):
    """Bound the entire owned tool group, including its disposable direct children."""
    with subprocess.Popen(argv, cwd=work, env=env, start_new_session=True,
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT) as proc:
        try:
            data = proc.communicate(timeout=timeout)[0]
        except BaseException:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            raise
    if log:
        text = data.decode("utf-8", "replace").replace(env["HOME"], "<qa-home>")
        log.write_text(text.replace(str(work), "<temporary>"), encoding="utf-8")
    return proc.returncode


def _apps(args, scripts, env, work):
    # Use the same published binary pin as the rollback and Settings contracts.
    pin = runpy.run_path(str(scripts / "check_macos_data_rollback.py"))["STABLE_EXECUTABLE_SHA256"]
    apps, hashes = [], {}
    for side in SIDES:
        supplied = Path(getattr(args, side))
        bundle = supplied.resolve(strict=True)
        if supplied.is_symlink() or bundle.suffix != ".app" or not bundle.is_dir():
            raise ValueError("Expected an app directory")
        info_file = bundle / "Contents/Info.plist"
        binary = bundle / "Contents/MacOS/CodeRim"
        for path in (binary, info_file):
            if not path.is_file() or path.resolve(strict=True) != path:
                raise ValueError("Unexpected bundle layout")
        info = plistlib.loads(info_file.read_bytes())
        if info.get("CFBundleIdentifier") != "dev.codexmeter.CodexMeter" or info.get("CFBundleExecutable") != "CodeRim":
            raise ValueError("Wrong CodeRim bundle identity")
        if side == "reference" and (info.get("CFBundleShortVersionString"), info.get("CFBundleVersion")) != ("2.1.41", "20141"):
            raise ValueError("Wrong reference version")
        if _command(["/usr/bin/codesign", "--verify", "--deep", "--strict", bundle], env, work, 120):
            raise ValueError("Invalid bundle signature")
        if _command(["/usr/bin/lipo", binary, "-verify_arch", "arm64", "x86_64"], env, work, 30):
            raise ValueError("Universal application required")
        hashes[side] = _digest(binary)
        if (hashes[side] == pin) != (side == "reference"):
            raise ValueError("Expected published reference and distinct candidate")
        apps.append(bundle)
    return apps, hashes


# The native observer prints cumulative counters, not differences or percentages.
COUNTERS = ("cpu_ms", "energy_nj", "disk_read_bytes", "disk_written_bytes",
            "interrupt_wakeups", "package_idle_wakeups", "logical_writes")
MEMORY = ("resident_bytes", "footprint_bytes", "peak_footprint_bytes")
CPU_TIMES = ("user_cpu_ms", "system_cpu_ms", "runnable_ms")


def validate_popup(doc):
    """Require a stationary owned window on each side and exact placement across the two apps."""
    def geometry(bounds):
        if not isinstance(bounds, dict):
            raise ValueError("Missing popup bounds")
        values = tuple(bounds.get(key) for key in ("X", "Y", "Width", "Height"))
        # Coordinates can be fractional or negative, including on secondary displays.
        if (any(type(v) not in (int, float) or not -sys.float_info.max <= v <= sys.float_info.max for v in values)
                or values[2] <= 0 or values[3] <= 0):
            raise ValueError("Invalid popup bounds")
        return values

    frames = []
    for side in SIDES:
        item = doc[side]
        window = item.get("popupWindow")
        after = item.get("popupAfterCapture")
        if (type(window) is not int or window <= 0 or not isinstance(after, dict)
                or type(after.get("window")) is not int or after["window"] != window):
            raise ValueError("Owned popup changed during capture")
        frame = geometry(item.get("popupBounds"))
        if geometry(after.get("bounds")) != frame:
            raise ValueError("Popup moved during capture")
        frames.append(frame)
    if frames[0] != frames[1]:
        raise ValueError("Packaged popup positions or dimensions differ")
    visual = doc["visual"]
    size = visual.get("size")
    if (not isinstance(size, list) or len(size) != 2 or any(type(v) is not int or v <= 0 for v in size)
            or type(visual.get("differentPixels")) is not int or visual["differentPixels"] != 0):
        raise ValueError("Different or incomplete popup captures")


def _number(value):
    # bool compares equal to 0/1. All native counters fit in unsigned 64 bits.
    if type(value) not in (int, float) or not 0 <= value < 2**64 or not math.isfinite(value):
        raise ValueError("Invalid resource value")
    return value


def _match(reported, expected):
    # These values are written and recomputed using the same Python operations.
    if (not isinstance(reported, dict) or reported.keys() != expected.keys()
            or any(_number(reported[k]) != v for k, v in expected.items())):
        raise ValueError("Inconsistent reported metrics")


def _samples(doc, hashes, pairs, order=SIDES):
    rows = doc["samples"]
    expected = [(i, side) for i in range(1, pairs + 1) for side in (order if i % 2 else order[::-1])]
    if (doc["sha256"] != hashes or not isinstance(rows, list) or len(rows) != len(expected)
            or any(type(row["pair"]) is not int or (row["pair"], row["app"]) != pair
                   for row, pair in zip(rows, expected, strict=True))):
        raise ValueError("Unmatched applications or incomplete or reordered samples")
    return rows


def _check_sample(sample):
    if (type(sample["session_locked"]) is not int or sample["session_locked"] != 0
            or type(sample["visible_notches"]) is not int or sample["visible_notches"] != 1):
        raise ValueError("Expected one visible notch on an unlocked desktop")
    for key in (*COUNTERS, *MEMORY, *CPU_TIMES, "pageins"):
        value = _number(sample[key])
        if key not in CPU_TIMES and key != "cpu_ms" and type(value) is not int:
            raise ValueError("Expected an integer counter")
        if key in MEMORY and not value:
            raise ValueError("Missing memory measurement")
    if sample["peak_footprint_bytes"] < sample["footprint_bytes"]:
        raise ValueError("Peak footprint below current footprint")
    _check_cpu(sample, sample["cpu_ms"])


def _check_cpu(sample, cpu):
    # mac_process_usage.c rounds the three CPU times independently to eight decimal places.
    if not math.isclose(cpu, sample["user_cpu_ms"] + sample["system_cpu_ms"],
                        rel_tol=0, abs_tol=2e-8):
        raise ValueError("Inconsistent process CPU time")


def _probe_counters(values, cpu, upper):
    for key in (*CPU_TIMES, "pageins", "disk_read_bytes"):
        if (_number(values[key]) > upper[key]
                or (key not in CPU_TIMES and type(values[key]) is not int)):
            raise ValueError("Inconsistent launch counters")
    _check_cpu(values, _number(cpu))


def _launch_time(record):
    sample = record["sample"]
    _check_sample(sample)
    elapsed = _number(record["visible_window_ms"])
    probe = record["notch_probe"]
    count, first = probe["count"], probe["first"]
    begin, end = _number(first["start_ms"]), _number(first["end_ms"])
    start = _number(probe["first_visible_start_ms"])
    total, longest = _number(probe["total_probe_ms"]), _number(probe["longest_probe_ms"])
    counters, prior = probe["first_counters"], probe["last_absent_counters"]
    absent, gap = probe["last_absent_ms"], probe["longest_gap_ms"]
    if (type(count) is not int or count < 1 or not begin < end <= elapsed <= 30_000
            or not begin <= start < elapsed
            or type(first["visible_notches"]) is not int or first["visible_notches"] != int(count == 1)
            or not max(end - begin, elapsed - start) <= longest <= total <= elapsed - begin):
        raise ValueError("Invalid first visible notch timing")
    _probe_counters(counters, first["cpu_ms"], sample)
    if count == 1:
        if (absent is not None or gap is not None or prior is not None or probe["last_absent_cpu_ms"] is not None
                or begin != start or end != elapsed or first["cpu_ms"] != sample["cpu_ms"]
                or any(counters[k] != sample[k] for k in counters) or total != elapsed - start):
            raise ValueError("Inconsistent single notch probe")
        return elapsed

    _probe_counters(prior, probe["last_absent_cpu_ms"], sample)
    _probe_counters(counters, first["cpu_ms"], prior)
    left, right = _number(absent["start"]), _number(absent["end"])
    if not begin <= left < right < start or right - left > longest or _number(gap) < start - right:
        raise ValueError("Invalid last absent probe")
    if count == 2:
        if (start - end + 1e-6 < 10 or (left, right) != (begin, end) or prior != counters or probe["last_absent_cpu_ms"] != first["cpu_ms"]
                or gap != start - end or total != (end - begin) + (elapsed - start)
                or longest != max(end - begin, elapsed - start)):
            raise ValueError("Inconsistent two-probe launch")
    else:
        # Each absent probe sleeps 10 ms before the next request. Only the first,
        # last absent and visible timings survive aggregation. Bound the missing
        # intervals and allow one nanosecond for floating-point timing arithmetic.
        slack = 1e-6
        gaps = elapsed - begin - total
        known = end - begin + (right - left) + (elapsed - start)
        if (left - end + slack < 10 * (count - 2) or start - right + slack < 10
                or not gap + 10 * (count - 2) - slack <= gaps <= (count - 1) * gap + slack
                or not known - slack <= total <= known + (count - 3) * longest + slack
                or longest > max(end - begin, right - left, elapsed - start, total - known) + slack):
            raise ValueError("Inconsistent launch probe totals")
    return elapsed


def _launch_metrics(doc, hashes, *, expected_first="reference"):
    # Physical runs use the default. CI alternates the first app by run number.
    if expected_first not in SIDES or doc["launch_first"] != expected_first:
        raise ValueError("Wrong launch order")
    rows = _samples(doc, hashes, 6, SIDES if expected_first == SIDES[0] else SIDES[::-1])
    result = {}
    medians = {side: {} for side in SIDES}
    for phase in PHASES:
        times = {side: [_launch_time(r[phase]) for r in rows if r["app"] == side] for side in SIDES}
        for side in SIDES:
            medians[side][phase] = statistics.median(times[side])
        deltas = [c - r for r, c in zip(*times.values(), strict=True)]
        result[phase] = {"pairedDeltaMs": deltas, "medianDeltaMs": statistics.median(deltas)}
    for side in SIDES:
        _match(doc["median"][side], medians[side])
    return result


def _idle_metrics(doc, hashes):
    rows = _samples(doc, hashes, 3)
    if doc["warmup_s"] != 45 or doc["interval_s"] != 90:
        raise ValueError("Wrong idle schedule")
    values = {side: [] for side in SIDES}
    for row in rows:
        start, end = row["start"], row["end"]
        _check_sample(start)
        _check_sample(end)
        seconds = _number(row["seconds"])
        # The second observer request follows the full sleep and has a 30-second timeout.
        if not doc["interval_s"] <= seconds <= doc["interval_s"] + 30:
            raise ValueError("Invalid idle interval")
        if any(end[k] < start[k] for k in (*COUNTERS, *CPU_TIMES, "pageins", "peak_footprint_bytes")):
            raise ValueError("Cumulative counter moved backwards")
        delta = {k: end[k] - start[k] for k in COUNTERS}
        _match(row["delta"], delta)
        percent = delta["cpu_ms"] / (seconds * 10)
        if _number(row["cpu_percent"]) != percent:
            raise ValueError("Inconsistent CPU percentage")
        values[row["app"]].append({**delta, "cpu_percent": percent, **{k: end[k] for k in MEMORY}})
    medians = {}
    for side, samples in values.items():
        medians[side] = {k: statistics.median(s[k] for s in samples) for k in samples[0]}
        _match(doc["median"][side], medians[side])
    return medians


def _energy_status(rows):
    missing = sum(row["delta"]["energy_nj"] == 0 for row in rows)
    if missing:
        return "UNVERIFIED", f"{missing} of {len(rows)} intervals recorded zero energy change. Battery comparison unavailable."
    return "PASS", "All main-process energy counters advanced. Battery life requires separate verification."


def _recovery_frames(sample):
    # Only fixed markers in call order. Raw frames can contain paths, addresses and thread IDs.
    markers = ("NSAlert", "NSApplication", "NSImage", "IconServices", "ISIcon", "LaunchServices",
               "CoreServices", "AppKit", "CoreFoundation", "Sparkle", "dispatch_sync", "mach_msg")
    return [next((name for name in markers if name in line), "other") for line in sample[:97]]


_RECOVERY_TOOLS = ("restart-contract/recovery/main.swift", "restart-contract/check.py", "apple.py")
_SETTINGS_TOOLS = ("settings-window/check.py", "settings-window/compare.py", "settings-window/main.swift",
                   "settings-window/populated.py", "ui_comparison/pixels.py", "ui_comparison/decode_rgba.c")


def _tool_inputs(scripts, names):
    # A separate --repo can contain older observers that emit the same JSON fields.
    # Require the exact observer sources shipped with this verifier on both sides.
    bundled = Path(__file__).resolve().parents[1]
    inputs = {}
    for name in names:
        path = scripts / name
        if path.resolve(strict=True) != path or not path.is_file():
            raise ValueError("Missing or linked observation tool")
        digest = _digest(path)
        if digest != _digest(bundled / name):
            raise ValueError("Use the migration checkout matching this verifier")
        inputs[name] = digest
    return inputs


def _recovery(scripts, frameworks, bridge, arch, work, output, first="published"):
    """Run only the temporary, uniquely named recovery probes, never restart the desktop app."""
    tools = _tool_inputs(scripts, _RECOVERY_TOOLS)
    contract = runpy.run_path(str(scripts / "restart-contract/check.py"))
    service = contract["SERVICE"]
    repo = contract["ROOT"]
    released = subprocess.check_output(["git", "-C", repo, "show", f"{contract['STABLE']}:{service}"], text=True)
    alerts, failures, samples, source_sha, icons = {}, {}, {}, {}, {}
    probes = [("published", released, False), ("candidate", (repo / service).read_text(), True)]
    if first == "candidate":
        probes.reverse()
    elif first != "published":
        raise ValueError("Unknown recovery order")
    report = {"sourceProbes": alerts, "errors": failures, "arch": arch,
              "sourceSha256": source_sha, "bridgeSha256": bridge[1], "observerSHA256": tools,
              "recoveryOrder": [], "recoveryIconInputSHA256": icons, "complete": False}

    def checkpoint():
        report["timedOut"] = sorted(samples)
        report["timeoutFrames"] = {side: _recovery_frames(lines) for side, lines in samples.items()}
        partial = output.with_suffix(".partial")
        partial.write_text(json.dumps(report, indent=2), encoding="utf-8")
        partial.replace(output)

    for side, source, rust in probes:
        source_sha[side] = hashlib.sha256(source.encode("utf-8")).hexdigest()
        try:
            icon = contract["recovery_icon"](rust)
            icons[side] = hashlib.sha256(icon).hexdigest()
            alerts[side] = contract["check_recovery"](
                work, source, frameworks, arch, rust, samples, icon, bridge)
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
            failures[side] = type(exc).__name__
        report["recoveryOrder"].append(side)
        checkpoint()
    # Match the hosted Intel control. Never warm a measured probe or retry a failed alert.
    if samples and arch == "x86_64":
        try:
            control = contract["observe_alert_init"](work)
            report["recoveryInitControl"] = {
                "enteredInit": control["enteredInit"], "returned": control["returned"],
                "timeoutSeconds": control.get("timeoutSeconds"),
                "frames": _recovery_frames(control.get("sample", [])),
                "sampleFailed": "sampleError" in control,
            }
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
            report["recoveryInitControl"] = {"error": type(exc).__name__}
    if tools != _tool_inputs(scripts, _RECOVERY_TOOLS):
        raise ValueError("Recovery tools changed during capture")
    report["complete"] = True
    checkpoint()
    return not failures and not samples and alerts["published"] == alerts["candidate"]


def _desktop_available(env):
    # Match names for this UID only. Never retain PIDs, inspect arguments or signal another app.
    for name in ("CodeRim", "CodexMeter"):
        try:
            status = subprocess.run(
                ["/usr/bin/pgrep", "-x", "-u", str(os.getuid()), name],
                env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL, timeout=10).returncode
        except (OSError, subprocess.SubprocessError):
            return False
        if status != 1:  # Only a successful lookup with no matches permits a launch.
            return False
    return True


def _permissions():
    def allowed(framework, symbol):
        library = ctypes.CDLL(f"/System/Library/Frameworks/{framework}.framework/{framework}")
        fn = getattr(library, symbol)
        fn.restype = ctypes.c_bool
        fn.argtypes = []
        return fn()
    return (allowed("ApplicationServices", "AXIsProcessTrusted")
            and allowed("CoreGraphics", "CGPreflightScreenCaptureAccess"))


def _execute(args, root, out, work):
    scripts = root / "Scripts/rust_migration"
    arch = args.platform.removeprefix("macos-")
    selected, results = _scope(args)
    checks = results["checks"]
    first_settings = getattr(args, "settings_first", None)

    def add(name, status, detail):
        checks.append(dict(name=name, status=status, detail=detail))

    def block(reason):
        for name in selected:
            add(name, "BLOCKED", reason)
        return results

    busy = ("A CodeRim or CodexMeter process is present for the QA account, or the check "
            "was unavailable. Use a separate idle test session. No existing app was stopped.")
    try:
        env = _environment(work)
        if not _desktop_available(env):
            return block(busy)
        if any(not Path(p).is_file() for p in ("/usr/bin/sandbox-exec", "/usr/bin/xcrun")):
            return block("Requires macOS sandbox-exec and Xcode command line tools.")
        if _command(["/usr/bin/xcrun", "--find", "swiftc"], env, work, 30):
            return block("Select a working Xcode toolchain with Swift support.")
        apps, hashes = _apps(args, scripts, env, work)
    except (OSError, ValueError, subprocess.SubprocessError, plistlib.InvalidFileException) as exc:
        add("Bundle inputs", "FAIL", f"{type(exc).__name__}. Check signatures, identities and Universal v2.1.41 pin.")
        return block("Bundle or isolation preflight failed.")
    results["executableSHA256"] = hashes
    add("Bundle inputs", "PASS", "Published v2.1.41 executable and distinct Universal candidate. "
        "Bundle signatures verified. This does not certify publisher trust or notarization.")

    python = [sys.executable, "-E", "-S", "-B"]

    def invoke(label, *argv, timeout):
        code = _command([*python, *argv], env, work, timeout, out / f"{label}.log")
        if code:
            raise RuntimeError(f"{label} exited with {code}")

    def record(name, action):
        if not _desktop_available(env):
            add(name, "BLOCKED", busy)
            return
        print("Running " + name, flush=True)
        try:
            detail = action()
        except (OSError, ValueError, TypeError, KeyError, RuntimeError, subprocess.SubprocessError) as exc:
            add(name, "FAIL", f"{type(exc).__name__}. Inspect the local logs and partial reports.")
        else:
            add(name, "PASS", detail)

    def launch():
        path = out / "launch.json"
        invoke("launch", scripts / "benchmark_gui_idle.py", *apps, path, "--launch", "--pairs", "6",
               "--launch-first", "reference", timeout=1200)
        times = _launch_metrics(json.loads(path.read_bytes()), hashes)
        results["launch"] = times
        return "Six alternating pairs. Median candidate minus published to first visible notch, " + ", ".join(
            f"{k} {v['medianDeltaMs']:+.2f} ms" for k, v in times.items())

    def idle():
        path = out / "idle.json"
        invoke("idle", scripts / "benchmark_gui_idle.py", *apps, path, "--pairs", "3",
               "--warmup", "45", "--seconds", "90", timeout=1500)
        doc = json.loads(path.read_bytes())
        data = _idle_metrics(doc, hashes)
        add("Energy counters", *_energy_status(doc["samples"]))
        results["idleMedian"] = data
        return "Three main-process samples per app. " + ", ".join(
            f"{s} {data[s]['cpu_percent']:.3f}% CPU, {data[s]['footprint_bytes'] / 1048576:.2f} MiB footprint"
            for s in SIDES)

    def rollback():
        path = out / "rollback.json"
        invoke("rollback", scripts / "check_macos_data_rollback.py", *apps, path, timeout=360)
        doc = json.loads(path.read_bytes())
        if {k: doc["bundles"][k]["executableSha256"] for k in SIDES} != hashes:
            raise ValueError("Unmatched application")
        stages = ("stable", "upgrade", "rollback", "restoredAndReplayed")
        for key, amount in zip(stages, (100, 125, 133, 133), strict=True):
            row = doc[key]
            if row["schema"] != 18 or row["watermarks"] != [amount] or row["integrity"] != "ok":
                raise ValueError("Unexpected rollback result")
        return "Disposable schema 18 upgrade, rollback and restored replay. Watermarks 100, 125, 133, 133."

    def settings(populated):
        tools = _tool_inputs(scripts, _SETTINGS_TOOLS)
        results["settingsObserverSHA256"] = tools
        label = "populated" if populated else "settings"
        path = out / label
        # hosted.sh changes the desktop appearance. Invoke its two checks directly.
        failed = None
        try:
            invoke(label, scripts / "settings-window/check.py", *apps, path,
                   *(["--populated-usage"] if populated else []),
                   *(["--settings-first", first_settings] if first_settings else []), timeout=1200)
        except RuntimeError as exc:
            if not (path / "capture.json").is_file():
                raise
            failed = exc
        invoke(label + "-compare", scripts / "settings-window/compare.py", path, timeout=300)
        if failed:
            raise failed
        comparison = json.loads((path / "comparison.json").read_bytes())
        if tools != _tool_inputs(scripts, _SETTINGS_TOOLS):
            raise ValueError("Settings tools changed during capture")
        if first_settings:
            capture = json.loads((path / "capture.json").read_bytes())
            expected = _settings_order(first_settings)
            if capture["sessionOrder"] != expected or comparison["sessionOrder"] != expected:
                raise ValueError("Unexpected Settings session order")
        count = 4 if populated else 24
        if (comparison["sha256"] != hashes or len(comparison["pairs"]) != count
                or comparison["wrongAppearance"] or comparison["captureFailures"]):
            raise ValueError("Incomplete settings evidence")
        return f"{count} exact Light/Dark pairs including repeated captures and accessibility trees."

    def menu():
        path = out / "menu.json"
        invoke("menu", scripts / "macos-status-menu/app_check.py", "--reference", apps[0],
               "--candidate", apps[1], "--output", path, "--capture-dir", out / "menu", timeout=360)
        doc = json.loads(path.read_bytes())
        for side in SIDES:
            actions = doc[side]["actions"]
            if (doc[side]["sha256"] != hashes[side] or [a["selection"] for a in actions]
                    != ["Settings…", "Token Usage…", "Quit CodeRim"] or actions[-1]["exitCode"] != 0):
                raise ValueError("Incomplete menu actions")
        validate_popup(doc)
        if doc["reference"]["actions"] != doc["candidate"]["actions"]:
            raise ValueError("Different menu actions")
        return "Settings, Token Usage and Quit on disposable copies. Popup position, size and pixels matched."

    def recovery():
        archive, pin = args.package_bridge
        archive = Path(archive).expanduser().absolute()
        if archive.is_symlink() or not archive.is_file() or _digest(archive) != pin:
            raise ValueError("Unverified bridge")
        tools = _tool_inputs(scripts, _RECOVERY_TOOLS)
        results["recoveryObserverSHA256"] = tools
        first = args.recovery_first or "published"
        # Limit the probe to alert comparison. The separate restart contract enumerates processes.
        script = (
            "import runpy,sys\nfrom pathlib import Path\n"
            "adapter,helpers,frameworks,archive,pin,arch,work,dest,first=sys.argv[1:]\n"
            "compare=runpy.run_path(adapter)['_recovery']\n"
            "sys.exit(0 if compare(Path(helpers),Path(frameworks),(archive,pin),arch,Path(work),Path(dest),first) else 1)"
        )
        # The sample tool can print process IDs and user paths to stderr. Keep only structured results.
        if _command([*python, "-c", script, Path(__file__).resolve(), scripts, apps[1] / "Contents/Frameworks",
                     archive, pin, arch, work, out / "recovery.json", first], env, work, 420):
            raise RuntimeError("Recovery check failed")
        doc = json.loads((out / "recovery.json").read_bytes())
        controls = doc["sourceProbes"]
        expected = {"Restart CodeRim to finish updating", "Restart Now", "Later"}
        if (doc["complete"] is not True or doc["errors"] or doc["timedOut"] or doc["arch"] != arch or doc["bridgeSha256"] != pin
                or doc["observerSHA256"] != tools or tools != _tool_inputs(scripts, _RECOVERY_TOOLS)
                or doc["recoveryOrder"] != [first, "candidate" if first == "published" else "published"]
                or set(doc["recoveryIconInputSHA256"]) != {"published", "candidate"}
                or controls["published"] != controls["candidate"] or len(controls["candidate"]) != 1
                or not expected.issubset(controls["candidate"][0])):
            raise ValueError("Missing or mismatched recovery alerts")
        return "Both temporary probes dismissed Later with the same replacement still present and a restart pending."

    if CHECKS[0] in selected:
        # Keep measurements ahead of UI work and never overlap foreground observers.
        record(CHECKS[0], launch)
        record(CHECKS[1], idle)
        add("Performance interpretation", "UNVERIFIED",
            "Sample completion is not a speed or battery verdict. Inspect all pairs, outliers, power source and "
            "wakeups. Zero energy counters provide no battery evidence.")
        record(CHECKS[2], rollback)
    if CHECKS[3] in selected:
        try:
            permitted = _permissions()
        except (AttributeError, OSError):
            permitted = False
        if not permitted:
            for name in CHECKS[3:6]:
                if name in selected:
                    add(name, "BLOCKED", "Requires Accessibility and Screen Recording in the isolated desktop session.")
        else:
            pkg = shutil.which("pkg-config", path=TOOLS)
            try:
                png = pkg and _command([pkg, "--exists", "libpng"], env, work, 15) == 0
            except (OSError, subprocess.SubprocessError):
                png = False
            if not png:
                for name in CHECKS[3:5]:
                    add(name, "BLOCKED", "Install pkg-config and libpng in the native toolchain.")
            else:
                record(CHECKS[3], lambda: settings(False))
                record(CHECKS[4], lambda: settings(True))
            if CHECKS[5] in selected:
                record(CHECKS[5], menu)
    if CHECKS[6] in selected:
        if getattr(args, "package_bridge", None):
            record(CHECKS[6], recovery)
        else:
            add(CHECKS[6], "BLOCKED", "Requires --package-bridge ARCHIVE SHA256 from the matching Mac package build.")
    add("Remaining platform checks", "UNVERIFIED",
        "Hosted signed first-open, held and reverse-order menu comparisons, full restart and veto cases, "
        "installer, live update and signing checks remain separate.")
    return results


def run(args, root, out):
    """Called only with a new private evidence directory from release_checks/run.py."""
    if (not getattr(args, "isolated_desktop", False) or sys.platform != "darwin"
            or args.platform != "macos-" + platform.machine() or os.geteuid() == 0
            or os.stat("/dev/console").st_uid != os.getuid()):
        _, results = _scope(args)
        results["checks"].append(dict(name="Desktop isolation", status="BLOCKED", detail=ISOLATION))
        return results
    with tempfile.TemporaryDirectory(prefix="coderim-release-", dir="/private/tmp") as temp:
        return _execute(args, root, out, Path(temp))
