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


def plan(args, root):
    return [
        ISOLATION,
        "Use native Python 3.11+, Xcode tools, sandbox-exec, pkg-config and libpng. "
        "Enable Accessibility and Screen Recording for the test launcher in that account.",
        "Check signed Universal v2.1.41 and distinct migration .app inputs. "
        "Run only temporary copies. No system appearance switch or settings reset.",
        "Compare six alternating fresh/reopened launch pairs and three 90-second idle pairs "
        "after 45 seconds of warm-up. Keep this Mac on the same power source.",
        "Exercise upgrade, rollback and replay using a disposable SQLite database.",
        "Compare 24 Settings and four populated Usage pairs, repeat captures, accessibility "
        "trees, menu actions and the owned popup. Keep raw captures and diagnostics private.",
        "Optional --package-bridge ARCHIVE SHA256 from the candidate package build enables "
        "source-built recovery alert probes. Keep the matching source checkout and v2.1.41 Git object. "
        "Full update, restart and signing checks remain separate.",
    ]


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


def _launch_metrics(doc, hashes):
    if doc["sha256"] != hashes:
        raise ValueError("Wrong application")
    rows = doc["samples"]
    expected = [(i, side) for i in range(1, 7) for side in (SIDES if i % 2 else SIDES[::-1])]
    if [(row["pair"], row["app"]) for row in rows] != expected:
        raise ValueError("Incomplete or reordered launch samples")
    result = {}
    for phase in PHASES:
        times = {side: [r[phase]["visible_window_ms"] for r in rows if r["app"] == side] for side in SIDES}
        if not all(math.isfinite(ms) and ms > 0 for values in times.values() for ms in values):
            raise ValueError("Invalid timing")
        deltas = [c - r for r, c in zip(*times.values(), strict=True)]
        result[phase] = {"pairedDeltaMs": deltas, "medianDeltaMs": statistics.median(deltas)}
    return result


def _idle_metrics(doc, hashes):
    rows = doc["samples"]
    if (doc["sha256"] != hashes or doc["warmup_s"] != 45 or doc["interval_s"] != 90
            or len(rows) != 6 or {(r["pair"], r["app"]) for r in rows} !=
            {(i, s) for s in SIDES for i in range(1, 4)}):
        raise ValueError("Incomplete idle samples")
    medians = doc["median"]
    for side in SIDES:
        for k in ("cpu_percent", "footprint_bytes", "resident_bytes", "energy_nj"):
            value = medians[side][k]
            if not math.isfinite(value) or value < 0 or (k.endswith("_bytes") and value == 0):
                raise ValueError("Invalid resource counters")
    return medians


def _recovery(scripts, frameworks, bridge, arch, work, output):
    """Run only the temporary, uniquely named recovery probes, never restart the desktop app."""
    contract = runpy.run_path(str(scripts / "restart-contract/check.py"))
    service = contract["SERVICE"]
    repo = contract["ROOT"]
    released = subprocess.check_output(["git", "-C", repo, "show", f"{contract['STABLE']}:{service}"], text=True)
    alerts, failures, samples, source_sha = {}, {}, {}, {}
    for side, source, rust in (("published", released, False), ("candidate", (repo / service).read_text(), True)):
        source_sha[side] = hashlib.sha256(source.encode("utf-8")).hexdigest()
        try:
            alerts[side] = contract["check_recovery"](
                work, source, frameworks, arch, rust, samples, contract["recovery_icon"](rust), bridge)
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
            failures[side] = type(exc).__name__
    output.write_text(json.dumps({"sourceProbes": alerts, "errors": failures, "arch": arch,
                                  "sourceSha256": source_sha, "bridgeSha256": bridge[1],
                                  "timedOut": sorted(samples)}, indent=2), encoding="utf-8")
    return not failures and alerts["published"] == alerts["candidate"]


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
    checks = []
    results = {"checks": checks}

    def add(name, status, detail):
        checks.append(dict(name=name, status=status, detail=detail))

    def block(reason):
        for name in CHECKS:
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
        data = _idle_metrics(json.loads(path.read_bytes()), hashes)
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
        label = "populated" if populated else "settings"
        path = out / label
        # hosted.sh changes the desktop appearance. Invoke its two checks directly.
        failed = None
        try:
            invoke(label, scripts / "settings-window/check.py", *apps, path,
                   *(["--populated-usage"] if populated else []), timeout=1200)
        except RuntimeError as exc:
            if not (path / "capture.json").is_file():
                raise
            failed = exc
        invoke(label + "-compare", scripts / "settings-window/compare.py", path, timeout=300)
        if failed:
            raise failed
        comparison = json.loads((path / "comparison.json").read_bytes())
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
        if doc["visual"]["differentPixels"] or doc["reference"]["actions"] != doc["candidate"]["actions"]:
            raise ValueError("Different menu captures")
        return "Settings, Token Usage and Quit on disposable copies. One owned popup pair matched."

    def recovery():
        archive, pin = args.package_bridge
        archive = Path(archive).expanduser().absolute()
        if archive.is_symlink() or not archive.is_file() or _digest(archive) != pin:
            raise ValueError("Unverified bridge")
        # Limit the probe to alert comparison. The separate restart contract enumerates processes.
        script = (
            "import runpy,sys\nfrom pathlib import Path\n"
            "adapter,helpers,frameworks,archive,pin,arch,work,dest=sys.argv[1:]\n"
            "compare=runpy.run_path(adapter)['_recovery']\n"
            "sys.exit(0 if compare(Path(helpers),Path(frameworks),(archive,pin),arch,Path(work),Path(dest)) else 1)"
        )
        invoke("recovery", "-c", script, Path(__file__).resolve(), scripts, apps[1] / "Contents/Frameworks",
               archive, pin, arch, work, out / "recovery.json", timeout=420)
        doc = json.loads((out / "recovery.json").read_bytes())
        controls = doc["sourceProbes"]
        expected = {"Restart CodeRim to finish updating", "Restart Now", "Later"}
        if (doc["errors"] or doc["timedOut"] or doc["arch"] != arch or doc["bridgeSha256"] != pin
                or controls["published"] != controls["candidate"] or len(controls["candidate"]) != 1
                or not expected.issubset(controls["candidate"][0])):
            raise ValueError("Missing or mismatched recovery alerts")
        return "Matched temporary source-built recovery prompts using the candidate's Sparkle framework and pinned bridge."

    # Keep measurements ahead of UI work and never overlap foreground observers.
    record(CHECKS[0], launch)
    record(CHECKS[1], idle)
    add("Performance interpretation", "UNVERIFIED",
        "Sample completion is not a speed or battery verdict. Inspect all pairs, outliers, power source and "
        "wakeups. Zero energy counters provide no battery evidence.")
    record(CHECKS[2], rollback)
    try:
        permitted = _permissions()
    except (AttributeError, OSError):
        permitted = False
    if not permitted:
        for name in CHECKS[3:6]:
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
        record(CHECKS[5], menu)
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
        return {"checks": [{"name": "Desktop isolation", "status": "BLOCKED", "detail": ISOLATION}]}
    with tempfile.TemporaryDirectory(prefix="coderim-release-", dir="/private/tmp") as temp:
        return _execute(args, root, out, Path(temp))
