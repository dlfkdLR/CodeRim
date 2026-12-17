#!/usr/bin/env python3
"""Observe update restart and a real AppKit termination veto in disposable signed bundles."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, nullcontext
import ctypes
import faulthandler
from functools import cache
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE.parent))
from apple import build_library
SERVICE = Path("Sources/CodeRim/Services/UpdateService.swift")
STABLE = "14c332b30fd35cd266b40a4f9384b4b065b63707"


@cache
def accounting_library(arch):
    triple = "aarch64-apple-darwin" if arch == "arm64" else "x86_64-apple-darwin"
    return build_library(triple)


def verified_bridge(arch, path, expected):
    archive = Path(path)
    if archive.is_symlink() or not archive.is_file():
        raise ValueError("Missing packaged Rust bridge or unexpected link")
    with archive.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError("Packaged Rust bridge does not match the build job")
    subprocess.run(["lipo", archive, "-verify_arch", arch], check=True)
    return archive


def build_driver(directory, source, frameworks, arch, rust, package_bridge, recovery=False):
    # Only lift visibility of the existing button callback for the QA executable.
    method = "private static func relaunch()"
    if not recovery and source.count(method) != 1:
        raise RuntimeError("Could not identify the production Restart Now callback")
    directory.mkdir()
    service = directory / "UpdateService.swift"
    service.write_text(source if recovery else source.replace(method, "static func relaunch()"))
    main = HERE / "recovery/main.swift" if recovery else HERE / "main.swift"
    binary = directory / "Probe"
    flags = []
    if rust:
        archive = verified_bridge(arch, *package_bridge) if package_bridge is not None else accounting_library(arch)
        flags = ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive]
    subprocess.run(["swiftc", "-O", "-target", arch + "-apple-macosx14.0", *flags, "-F", frameworks,
                    "-Xlinker", "-rpath", "-Xlinker", frameworks, service, main,
                    "-o", binary], check=True)
    return binary


def wait_file(file, timeout, parent=None):
    deadline = time.monotonic() + timeout
    while not file.is_file():
        if parent is not None and parent.poll() is not None:
            raise RuntimeError("Restart callback exited before the AppKit veto")
        if time.monotonic() >= deadline:
            raise RuntimeError(f"Timed out waiting for {file.name}")
        time.sleep(.02)


def process_tree():
    rows = subprocess.check_output(["/bin/ps", "-axo", "pid=,ppid=,comm="], text=True).splitlines()
    children = {}
    for row in rows:
        parts = row.split(maxsplit=2)
        if len(parts) == 3:
            children.setdefault(int(parts[1]), []).append((int(parts[0]), Path(parts[2]).name))
    return children


def fixture_pid(directory, binary):
    ready = directory / "ready"
    if not ready.is_file():
        return None
    pid = int(ready.read_text())
    if not 1 < pid <= 0x7fffffff:
        raise ValueError("Invalid fixture PID")
    executable = ctypes.create_string_buffer(4096)
    length = ctypes.CDLL("/usr/lib/libproc.dylib").proc_pidpath(pid, executable, len(executable))
    if length <= 0:
        return None
    if Path(os.fsdecode(executable.value)).resolve() != binary.resolve():
        raise RuntimeError("The PID no longer identifies the owned fixture")
    return pid


def exercise(directory, label, driver, helper, arch, hold):
    directory.mkdir()
    app = directory / "CodeRim QA's 한글.app"
    binary = app / "Contents/MacOS/Probe"
    binary.parent.mkdir(parents=True)
    shutil.copy2(driver, binary)
    identifier = "dev.coderim.qa.restart." + uuid.uuid4().hex
    info = dict(CFBundleIdentifier=identifier, CFBundleName="CodeRim Restart QA", CFBundleExecutable="Probe",
                CFBundlePackageType="APPL", CFBundleVersion="1", LSUIElement=True)
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    if helper:
        installed = app / "Contents/Helpers/CodeRimRestart"
        installed.parent.mkdir()
        companion = installed.with_name("CodeRimCLI")
        subprocess.run(["lipo", helper, "-thin", arch, "-output", companion], check=True)
        companion.chmod(0o755)
        subprocess.run(["codesign", "--force", "--sign", "-", companion], check=True)
        installed.symlink_to(companion.name)
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    # Register the first instance with LaunchServices just like a Finder launch.
    # The running accessory app can then receive the production /usr/bin/open event.
    parent = subprocess.Popen(["/usr/bin/open", "-n", "-W", app, "--args", "--parent"],
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)
    opened = directory / "reopened.json"
    released = False
    try:
        wait_file(directory / "ready", 25, parent)
        pid = fixture_pid(directory, binary)
        if pid is None:
            raise RuntimeError("LaunchServices lost the QA application before its veto")
        begin = time.monotonic()
        expected = "CodeRimRestart" if helper else "sh"
        descendants = set()
        observed = set()
        while time.monotonic() - begin < min(hold, 1.0):
            tree = process_tree()
            for child_pid, name in tree.get(pid, []):
                if name == expected or (helper and name == "CodeRimCLI"):
                    observed.add(child_pid)
                    descendants.update(tree.get(child_pid, []))
            if opened.exists():
                raise RuntimeError("App reopened while a regular parent was still alive")
            time.sleep(.025)
        if hold > 60:
            try:
                wait_file(opened, max(0, hold - (time.monotonic() - begin)), parent)
            except RuntimeError as error:
                descendants = process_tree().get(pid, [])
                names = [name for _, name in descendants]
                raise RuntimeError(f"{label}: {error}; fixture children at deadline: {names}") from error
            if parent.poll() is not None:
                raise RuntimeError("Parent exited before the bounded veto check")
            elapsed = time.monotonic() - begin
            if not 58 <= elapsed <= hold + 2:
                raise RuntimeError(f"Reopen outside the bounded veto interval at {elapsed:.4f}s")
        else:
            if hold:
                if len(observed) != 1:
                    raise RuntimeError(f"Expected one {expected} child, observed {observed}")
                if helper and descendants:
                    raise RuntimeError(f"Unexpected restart helper children {descendants}")
            clear = time.monotonic()
            if fixture_pid(directory, binary) != pid:
                raise RuntimeError("The vetoed fixture exited before release")
            os.kill(pid, signal.SIGKILL)
            released = True
            parent.wait(timeout=5)
            wait_file(opened, 20)
            elapsed = time.monotonic() - clear
        result = json.loads(opened.read_text())
        if not isinstance(result, dict) or not all(isinstance(result.get(field), str) for field in ("bundle", "path", "event")):
            raise ValueError("Incomplete LaunchServices reopen observation")
        expected_event = "reopen-running" if hold > 60 else "launched"
        if result["bundle"] != identifier or not app.samefile(result["path"]) or result["event"] != expected_event:
            raise ValueError("Unexpected LaunchServices reopen observation: " + repr(result))
        return {"case": label, "callback": expected, "launchServicesEvent": result["event"], "observedWaitChildren": len(descendants),
                "waitChildNames": sorted({name for _, name in descendants}), "secondsToReopen": round(elapsed, 4)}
    finally:
        # open -W and the vetoed application have separate lifetimes.
        # Even after the launcher exits, verify ownership before signalling.
        try:
            if not released:
                owned = fixture_pid(directory, binary)
                if owned is not None:
                    os.kill(owned, signal.SIGKILL)
                    released = True
        finally:
            if parent.poll() is None:
                try:
                    parent.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    parent.kill()
                    parent.wait(timeout=5)
        if not released:  # The fixture may have published ready during the wait.
            owned = fixture_pid(directory, binary)
            if owned is not None:
                os.kill(owned, signal.SIGKILL)


def main_thread_sample(proc, path):
    if proc.poll() is not None:
        return ["Probe exited before sampling"]
    subprocess.run(["/usr/bin/sample", str(proc.pid), "1", "10", "-file", path],
                   check=True, timeout=8, stdout=subprocess.DEVNULL)
    stacks = {}
    main_queue_threads = set()
    with path.open(encoding="utf-8", errors="replace") as sample:
        for line in sample:
            if line.strip() == "Call graph:":
                break
        frames = None
        for line in sample:
            if not line.strip():
                break
            header = re.match(r"^\s*\d+ Thread_(\d+)(.*)$", line)
            if header:
                thread, label = header[1], header[2].strip()
                main_queue = re.fullmatch(r"DispatchQueue_1: com\.apple\.main-thread(?:\s+\(serial\))?", label)
                if main_queue:
                    main_queue_threads.add(thread)
                frames = stacks.setdefault(thread, []) if main_queue or label == ": Main Thread" else None
            if frames is not None:
                if len(frames) < 96:
                    frames.append(line.rstrip()[:512])
                elif len(frames) == 96:
                    frames.append("[remaining frames omitted]")
    matches = main_queue_threads or stacks.keys()
    if len(matches) == 1:
        return stacks[next(iter(matches))]
    return ["Multiple main thread IDs in the sample" if matches else "No main thread was identified in the sample"]


def recovery_icon(candidate):
    path = Path("Assets/AppIcon.icns")
    data = (ROOT / path).read_bytes() if candidate else subprocess.check_output(["git", "-C", ROOT, "show", f"{STABLE}:{path}"])
    if len(data) <= 8 or data[:4] != b"icns" or int.from_bytes(data[4:8], "big") != len(data):
        raise ValueError("Invalid recovery app icon")
    return data


def recovery_bundle(root, driver, icon):
    app = root / "Recovery QA.app"
    executable = app / "Contents/MacOS/Probe"
    executable.parent.mkdir(parents=True)
    shutil.copy2(driver, executable)
    resources = app / "Contents/Resources"
    resources.mkdir()
    (resources / "CodeRimOpenRim.icns").write_bytes(icon)
    identifier = "dev.coderim.qa.recovery." + uuid.uuid4().hex
    info = dict(CFBundleIdentifier=identifier, CFBundleName="CodeRim Recovery QA", CFBundleExecutable="Probe",
                CFBundlePackageType="APPL", CFBundleVersion="1", CFBundleShortVersionString="1.0",
                CFBundleIconFile="CodeRimOpenRim", LSUIElement=True, SUFeedURL="https://127.0.0.1:9/fixture.xml",
                SUPublicEDKey=base64.b64encode(bytes(range(32))).decode("ascii"),
                SURequireSignedFeed=True, SUVerifyUpdateBeforeExtraction=True,
                SUSignedFeedFailureExpirationInterval=0, SUEnableAutomaticChecks=False)
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    return executable


@contextmanager
def recovery_probe(command, env):
    probe = subprocess.Popen(command, env=env, stdout=subprocess.PIPE)
    try:
        yield probe
    finally:
        probe.stdout.close()
        if probe.poll() is None:
            probe.kill()
            probe.wait(timeout=5)


def observe_alert_init(work):
    """Use a fresh, intact QA bundle without starting Sparkle or showing a modal."""
    root = work / "alert-init"
    driver = work / "recovery-public/Probe"
    executable = recovery_bundle(root, driver, recovery_icon(False))
    env = {**os.environ, "CFFIXED_USER_HOME": str(root)}
    with recovery_probe([executable, "--alert-init-only"], env) as probe:
        try:
            output, _ = probe.communicate(timeout=5)
        except subprocess.TimeoutExpired as timeout:
            # This short diagnostic deadline is independent of the 45s recovery check.
            result = {"timeoutSeconds": 5, "enteredInit": bool(timeout.output and timeout.output.startswith(b"enter")),
                      "returned": timeout.output == b"enter,return"}
            try:
                result["sample"] = main_thread_sample(probe, root / "init.sample.txt")
            except (OSError, subprocess.SubprocessError) as error:
                result["sampleError"] = str(error) or type(error).__name__
            return result
        if probe.returncode or output != b"enter,return":
            raise RuntimeError(f"Alert initialization control failed (exit {probe.returncode})")
        return {"enteredInit": True, "returned": True}


def check_recovery(work, source, frameworks, arch, rust, samples, icon, package_bridge):
    """Start the real updater, replace the disposable app executable and dismiss the actual alert."""
    root = work / ("recovery-candidate" if rust else "recovery-public")
    driver = build_driver(root, source, frameworks, arch, rust, package_bridge, recovery=True)
    executable = recovery_bundle(root, driver, icon)
    env = {**os.environ, "CFFIXED_USER_HOME": str(root)}
    with recovery_probe([executable], env) as probe:
        try:
            output, _ = probe.communicate(timeout=45)
            if probe.returncode:
                raise subprocess.CalledProcessError(probe.returncode, probe.args, output)
        except subprocess.TimeoutExpired:
            label = "candidate" if rust else "published"
            try:
                samples[label] = main_thread_sample(probe, root / "recovery.sample.txt")
            except (OSError, subprocess.SubprocessError) as error:
                samples[label] = [f"Could not sample the recovery probe: {error}"]
            raise
    controls = json.loads(output)
    expected = {"Restart CodeRim to finish updating", "Restart Now", "Later"}
    if (not isinstance(controls, list) or len(controls) != 1 or not isinstance(controls[0], list)
            or not all(isinstance(text, str) for text in controls[0]) or not expected.issubset(controls[0])):
        raise ValueError("Incomplete update recovery alert controls")
    return controls


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frameworks", type=Path, required=True, help="directory containing Sparkle.framework")
    parser.add_argument("--helper", type=Path, required=True, help="Universal 2 production helper")
    parser.add_argument("--arch", choices=["x86_64", "arm64"], default=platform.machine())
    parser.add_argument("--veto-timeout", action="store_true", help="also keep the original parent alive through the 60s cap")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--package-bridge", nargs=2, metavar=("ARCHIVE", "SHA256"),
                        help="Link the verified library from this run's package build instead of rebuilding it")
    parser.add_argument("--with-rename", nargs=2, metavar=("CLI", "OUTPUT"),
                        help="Run the full rename contract, sharing only the long veto window")
    args = parser.parse_args()
    if args.with_rename and not args.veto_timeout:
        parser.error("--with-rename requires --veto-timeout")
    if not args.with_rename:
        return check_restart(args)

    rename_attempted = rename_failed = False

    def check_rename(window=nullcontext):
        nonlocal rename_attempted, rename_failed
        rename_attempted = True
        try:
            helper, output = args.with_rename
            rename = runpy.run_path(str(HERE.parent / "rename-contract/check.py"))
            rename["main"](["--check-timeout", "--arch", os.uname().machine, "--helper", helper, "--output", output], window)
        except (Exception, SystemExit):
            # Preserve the traceback and let restart finish its own checks and report.
            traceback.print_exc()
            rename_failed = True

    try:
        check_restart(args, check_rename)
    except Exception:
        if not rename_attempted:
            check_rename()  # Restart setup failed before the shared window.
        raise
    if rename_failed:
        raise SystemExit("Legacy app rename checks failed")


def check_restart(args, check_rename=None):
    frameworks = args.frameworks.resolve(strict=True)
    released = subprocess.check_output(["git", "-C", ROOT, "show", f"{STABLE}:{SERVICE}"], text=True)
    with tempfile.TemporaryDirectory(prefix="coderim-restart-") as temp:
        work = Path(temp).resolve()
        candidate = (ROOT / SERVICE).read_text()
        alerts = {}
        alert_errors = {}
        icon_hashes = {}
        samples = {}
        variants = [("published", released, False), ("candidate", candidate, True)]
        recovery_order = variants.copy()
        if os.environ.get("GITHUB_ACTIONS") == "true":
            run = os.environ.get("GITHUB_RUN_NUMBER", "")
            attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "")
            if not all(v.isascii() and v.isdecimal() and v.strip("0") for v in (run, attempt)):
                alert_errors["order"] = "Expected positive GitHub Actions run and attempt numbers"
            # Only the last digit affects launch order, including on same-commit retries.
            elif (int(run[-1]) + int(attempt[-1])) % 2 == 0:
                recovery_order.reverse()
        for label, source, rust_enabled in recovery_order:
            try:
                icon = recovery_icon(rust_enabled)
                icon_hashes[label] = hashlib.sha256(icon).hexdigest()
                alerts[label] = check_recovery(work, source, frameworks, args.arch, rust_enabled, samples, icon, args.package_bridge)
            except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                alert_errors[label] = str(error) or type(error).__name__
                print(f"{label} recovery alert failed: {alert_errors[label]}", flush=True)
        if len(alerts) == 2 and alerts["published"] != alerts["candidate"]:
            alert_errors["comparison"] = "Update restart alert changed between released and candidate apps"
        drivers = {}
        driver_errors = {}
        for label, source, rust_enabled in variants:
            try:
                drivers[label] = build_driver(work / ("rust-driver" if rust_enabled else "original"),
                                              source, frameworks, args.arch, rust_enabled, args.package_bridge)
            except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                driver_errors[label] = str(error) or type(error).__name__
        cases = [("published", "published", None, .7), ("rust", "candidate", args.helper, .7),
                 ("rapid-exit", "candidate", args.helper, 0), ("rolled-back-bundle", "candidate", None, .7)]

        def run_case(case):
            label, owner, helper, hold = case
            if owner in driver_errors:
                return {"case": label, "error": f"{owner} callback driver build failed: {driver_errors[owner]}"}
            try:
                return exercise(work / label, label, drivers[owner], helper, args.arch, hold)
            except (OSError, RuntimeError, AssertionError, ValueError, subprocess.SubprocessError) as error:
                return {"case": label, "error": str(error) or type(error).__name__}

        results = []
        for case in cases:
            row = run_case(case)
            results.append(row)
            print(json.dumps(row), flush=True)
        if args.veto_timeout:
            # Keep dialogs and short timing probes serial. Each long veto owns a
            # different bundle ID, working directory, parent and reopen record.
            deadlines = [("published-veto-through-timeout", "published", None, 80),
                         ("veto-through-timeout", "candidate", args.helper, 72)]
            started = False

            @contextmanager
            def vetoes():
                nonlocal started
                started = True
                with ThreadPoolExecutor(max_workers=2) as workers:
                    rows = workers.map(run_case, deadlines)
                    try:
                        yield
                    finally:
                        for row in rows:
                            results.append(row)
                            print(json.dumps(row), flush=True)

            if check_rename:
                check_rename(vetoes)
            if not started:  # Standalone, or rename failed before reaching its deadline.
                with vetoes():
                    pass
            if len(results) != len(cases) + len(deadlines):
                raise RuntimeError("Missing restart veto observations")
        # Run last so the control cannot warm either production path. Never
        # replace a missing alert or turn an earlier failure into a pass.
        control = None
        if samples and args.arch == "x86_64":
            try:
                control = observe_alert_init(work)
            except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                control = {"error": str(error) or type(error).__name__}
    report = {"arch": args.arch, "results": results, "recoveryOrder": [item[0] for item in recovery_order],
              "recoveryAlerts": alerts, "recoveryErrors": alert_errors, "recoveryIconInputSHA256": icon_hashes}
    if samples:
        report["recoveryTimeoutSamples"] = samples
    if control is not None:
        report["recoveryInitControl"] = control
    if "candidate" in alerts:
        report["recoveryAlert"] = alerts["candidate"]
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    if alert_errors or any("error" in row for row in results):
        raise SystemExit("One or more production restart callbacks failed")


if __name__ == "__main__":
    # Emit Python stacks once before the hosted step deadline. No local
    # variables, credentials, retries or changes to per-case timeouts.
    if os.environ.get("GITHUB_ACTIONS") == "true":
        faulthandler.dump_traceback_later(9 * 60)
    try:
        main()
    finally:
        faulthandler.cancel_dump_traceback_later()
