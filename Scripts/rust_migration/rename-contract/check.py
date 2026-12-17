#!/usr/bin/env python3
"""Compare the production filename migration using only synthetic temporary app bundles."""
import argparse
from contextlib import nullcontext
import json
import os
from pathlib import Path
import plistlib
import shutil
import statistics
import subprocess
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCE = Path("Sources/CodeRim/Services/AppIdentityMigration.swift")
REFERENCE = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def compile_driver(folder, candidate, arch):
    text = (ROOT / SOURCE).read_text() if candidate else subprocess.check_output(
        ["git", "show", f"{REFERENCE}:{SOURCE}"], cwd=ROOT, text=True)
    # Keep the host's real Applications folders and Launch Services identity out of the fixture.
    require(text.count('"/Applications"') == 1 and text.count('"dev.codexmeter.CodexMeter"') == 2,
            "Cannot isolate the Applications directory and bundle identity in the rename fixture")
    text = text.replace('"/Applications"', 'ProcessInfo.processInfo.environment["CODERIM_TEST_APPLICATIONS"]!')
    text = text.replace('"dev.codexmeter.CodexMeter"', 'ProcessInfo.processInfo.environment["CODERIM_TEST_BUNDLE_ID"]')
    service = folder / "AppIdentityMigration.swift"
    service.write_text(text)
    flags = ["-D", "CODERIM_RUST_ACCOUNTING", "-D", "RENAME_TEST_CANDIDATE"] if candidate else []
    binary = folder / "CodeRim"
    subprocess.run(["swiftc", "-O", "-warnings-as-errors", "-target", arch + "-apple-macosx14.0",
                    *flags, service, HERE / "main.swift", "-o", binary], check=True)
    return binary


def wait_record(path, timeout=10):
    end = time.monotonic() + timeout
    while not path.exists():
        if time.monotonic() >= end:
            raise RuntimeError(f"Timed out waiting for {path.name}")
        time.sleep(.01)
    return json.loads(path.read_bytes())


def exercise(folder, driver, helper, mode, action):
    folder.mkdir()
    legacy = folder / "CodexMeter.app"
    target = folder / "CodeRim.app"
    executable = legacy / "Contents/MacOS/CodeRim"
    executable.parent.mkdir(parents=True)
    shutil.copy2(driver, executable)
    bundle_id = "dev.coderim.fixture.rename." + uuid.uuid4().hex
    info = {"CFBundleIdentifier": bundle_id, "CFBundleExecutable": "CodeRim",
            "CFBundleName": "CodeRim", "CFBundlePackageType": "APPL", "LSUIElement": True}
    (legacy / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    if mode == "rust":
        cli = legacy / "Contents/Helpers/CodeRimCLI"
        cli.parent.mkdir()
        shutil.copy2(helper, cli)
        cli.with_name("CodeRimRename").symlink_to(cli.name)
    inode = legacy.stat().st_ino
    env = dict(os.environ, CODERIM_TEST_APPLICATIONS=str(folder), CODERIM_TEST_BUNDLE_ID=bundle_id)
    result = {"mode": mode, "action": action}
    parent = subprocess.Popen([executable, action], env=env)
    try:
        if action == "delay":
            record = wait_record(folder / "helper")
            require(record["name"] == ("CodeRimRename" if mode == "rust" else "sh"),
                    f"Unexpected waiting helper {record}")
            # Sample after the pipe handshake, while the original parent is still alive.
            time.sleep(.26)
            listing = subprocess.check_output(["/bin/ps", "-axo", "ppid=,comm="], text=True)
            descendants = [Path(name).name for pp, name in
                           (row.strip().split(maxsplit=1) for row in listing.splitlines()) if pp == record["pid"]]
            require(parent.poll() is None and not (folder / "opened").exists(),
                    "Rename did not wait for the original app")
            if mode == "rust":
                require(not descendants, f"Unexpected rename helper children {descendants}")
            result["waitingChildren"] = descendants
            released = time.monotonic()
            (folder / "release").touch()
        status = parent.wait(timeout=80 if action == "deadline" else 15)
        require(status == 0, f"{mode} {action} parent exited with status {status}")
    finally:
        # The handshake or child checks can fail before the timed wait.
        # Popen.__exit__ would otherwise wait indefinitely for this fixture.
        if parent.poll() is None:
            parent.kill()
            parent.wait(timeout=5)
    require(not legacy.exists() and target.stat().st_ino == inode, "Bundle identity changed during rename")
    require(not (folder / "returned").exists(), "The normal migration should exit the original process")
    if action in ("normal", "delay"):
        opened = wait_record(folder / "opened")
        require(opened["id"] == bundle_id and Path(opened["path"]).samefile(target),
                "Reopened a different bundle after rename")
        if action == "delay":
            result["releaseToObservedLaunchMs"] = (time.monotonic() - released) * 1000
    elif action == "deadline":
        # The original process observed the helper status before exiting at 62 seconds.
        result["deadline"] = wait_record(folder / "deadline")
        require(result["deadline"] == {"waitingAt58": "true", "status": "1"},
                f"Unexpected deadline observation {result}")
        require(not (folder / "opened").exists(), f"Unexpected relaunch after {action}")
    else:
        require(wait_record(folder / "cancelled") == {"status": "0"}, "Cancellation did not exit cleanly")
        require(not (folder / "opened").exists(), f"Unexpected relaunch after {action}")
    return result


def main(argv=None, deadline_window=nullcontext):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--helper", required=True, type=Path)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=1)
    parser.add_argument("--check-timeout", action="store_true", help="Hold the old app for 62 seconds")
    args = parser.parse_args(argv)
    if args.pairs < 1:
        parser.error("--pairs must be at least one")
    samples = []
    with tempfile.TemporaryDirectory(prefix="CodeRim QA's 한글-") as name:
        root = Path(name).resolve()
        drivers = {}
        for mode in ["public", "rust"]:
            build = root / mode
            build.mkdir()
            drivers[mode] = compile_driver(build, mode == "rust", args.arch)
        drivers["fallback"] = drivers["rust"]
        def run(mode, action):
            folder = root / f"trial {len(samples)}"
            samples.append(exercise(folder, drivers[mode], args.helper, mode, action))
        for mode in ("public", "rust", "fallback"):
            for action in ("normal", "eof", "short", "wrong"):
                run(mode, action)
        if args.check_timeout:
            with deadline_window():
                run("rust", "deadline")
        for i in range(args.pairs):
            for mode in (("rust", "public") if i % 2 else ("public", "rust")):
                run(mode, "delay")
    medians = {mode: statistics.median(s["releaseToObservedLaunchMs"] for s in samples
               if s["mode"] == mode and s["action"] == "delay") for mode in ("public", "rust")}
    args.output.write_text(json.dumps({"arch": args.arch, "samples": samples, "medianMs": medians}, indent=2) + "\n")


if __name__ == "__main__":
    main()
