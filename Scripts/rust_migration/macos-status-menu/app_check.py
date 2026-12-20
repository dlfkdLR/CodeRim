#!/usr/bin/env python3
"""Select the status menu's actions in two isolated CodeRim application bundles."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from benchmark_gui_idle import isolated_process
from check_macos_data_rollback import PROFILE
from check import compare_rasters
from release_checks.macos import validate_popup


def drive(app, profile, observer, capture_path):
    binary = app / "Contents/MacOS/CodeRim"
    policy = profile / "fixture.sb"
    policy.write_text(PROFILE)
    result = {"sha256": hashlib.sha256(binary.read_bytes()).hexdigest(), "actions": []}
    options = ["-AppleLanguages", "(en)", "-notchSelectedProviders", "codex"]
    with isolated_process(binary, profile, policy, options) as (process, _, _):
        command = [observer, str(process.pid), app]

        def observe(*args, accept=lambda value: True):
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline:
                attempt = subprocess.run([*command, *args], capture_output=True, text=True, timeout=6)
                if attempt.returncode == 0 and accept(attempt.stdout):
                    return attempt.stdout
                if process.poll() is not None:
                    raise RuntimeError(f"CodeRim exited while waiting for {args}")
                time.sleep(0.06)
            raise RuntimeError(f"{args}: {attempt.stdout} {attempt.stderr}")

        observe("ready")
        for action in ("Settings…", "Token Usage…", "Quit CodeRim"):
            with subprocess.Popen([*command, "open"], stdout=subprocess.PIPE) as opener:
                try:
                    record = {"selection": action, "rows": json.loads(observe("tree"))}
                    if capture_path and action == "Settings…":
                        window = json.loads(observe("popup-window"))
                        time.sleep(0.35)
                        subprocess.run(["/usr/sbin/screencapture", "-x", "-o", f"-l{window['window']}", capture_path], check=True, timeout=4)
                        result["popupWindow"] = window["window"]
                        result["popupBounds"] = window["bounds"]
                        # Check the same owned window immediately after the original capture.
                        # A failed observation stays missing in the saved report. Never recapture.
                        try:
                            follow = subprocess.run([*command, "popup-window"], capture_output=True, text=True,
                                                    timeout=6, check=True)
                            result["popupAfterCapture"] = json.loads(follow.stdout)
                        except (OSError, ValueError, subprocess.SubprocessError) as error:
                            result["popupObservationError"] = type(error).__name__
                    if action == "Token Usage…" and json.loads(observe("windows")) != []:
                        raise RuntimeError("Settings reopened before Token Usage was selected")
                    subprocess.run([*command, "choose", action], timeout=6, check=True)
                    if action == "Quit CodeRim":
                        record["exitCode"] = process.wait(timeout=10)
                    else:
                        titles = {"Usage"} if action == "Token Usage…" else {"Usage", "Settings", "CodeRim Settings", "General"}
                        expected = [[title] for title in titles]
                        windows = observe("windows", accept=lambda value: json.loads(value) in expected)
                        record["settingsTitles"] = json.loads(windows)
                finally:
                    try:
                        opener.wait(timeout=7)
                    except subprocess.TimeoutExpired:
                        opener.kill()
            if action == "Settings…":
                # Settings can already show Usage. Require a fresh transition for the next action.
                subprocess.run([*command, "close-settings", record["settingsTitles"][0]], timeout=6, check=True)
                observe("windows", accept=lambda value: json.loads(value) == [])
                record["settingsClosed"] = True
            result["actions"].append(record)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, type=Path)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--capture-dir", type=Path, help="new directory for each application's owned popup PNG")
    args = parser.parse_args()
    if args.capture_dir:
        args.capture_dir.mkdir(parents=True, exist_ok=False)
    output = {}
    with tempfile.TemporaryDirectory(prefix="coderim-status-menu-", dir="/private/tmp") as name:
        temp = Path(name)
        observer = temp / "app-ax"
        subprocess.run(["xcrun", "swiftc", HERE / "app_ax.swift", "-o", observer], check=True)
        for side, source in (("reference", args.reference), ("candidate", args.candidate)):
            directory = temp / side
            profile = directory / "profile"
            profile.mkdir(parents=True)
            app = directory / "CodeRim.app"
            subprocess.run(["cp", "-cpR", source.resolve(strict=True), app], check=True)
            subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
            image = args.capture_dir / f"{side}.png" if args.capture_dir else None
            output[side] = drive(app, profile, observer, image)
        if args.capture_dir:
            decoder = temp / "rgba"
            subprocess.run(["xcrun", "swiftc", HERE / "rgba.swift", "-o", decoder], check=True)
            output["visual"] = compare_rasters(decoder, [args.capture_dir / f"{side}.png" for side in ("reference", "candidate")])
    args.output.write_text(json.dumps(output, indent=2) + "\n")
    if args.capture_dir:
        validate_popup(output)
    if output["reference"]["actions"] != output["candidate"]["actions"]:
        raise RuntimeError("Accessibility properties, action results or exit status differed")


if __name__ == "__main__":
    main()
