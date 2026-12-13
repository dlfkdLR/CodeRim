#!/usr/bin/env python3
"""Compare the production macOS status item controllers on the active desktop."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import plistlib
import select
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SIDES = ("release", "rust")


def hosted_job():
    return {"attempt": os.environ.get("GITHUB_RUN_ATTEMPT"), "job": os.environ.get("GITHUB_JOB"),
            "checkRunId": os.environ.get("MENU_CHECK_RUN_ID"), "environment": os.environ.get("RUNNER_ENVIRONMENT")}


def build(side, arch, archive, output):
    directory = output / side
    app = directory / "MenuProbe.app"
    binary = app / "Contents/MacOS/MenuProbe"
    binary.parent.mkdir(parents=True, exist_ok=True)
    metadata = {
        "CFBundleIdentifier": f"dev.coderim.migration.menu-probe.{side}",
        "CFBundleName": "MenuProbe", "CFBundleExecutable": binary.name,
        "CFBundlePackageType": "APPL", "LSUIElement": True,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(metadata))
    sources = []
    for name in ("StatusItemController.swift", "CodeRimMark.swift"):
        relative = Path("Sources/CodeRim/App") / name
        source = directory / name
        data = subprocess.check_output(["git", "show", f"v2.1.41:{relative}"], cwd=ROOT) if side == "release" else (ROOT / relative).read_bytes()
        source.write_bytes(data)
        sources.append(source)
    options = []
    if side == "rust":
        options.extend(["-DCODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive, "-lsqlite3"])
    subprocess.run(["xcrun", "swiftc", "-O", "-whole-module-optimization", "-warnings-as-errors",
                    "-swift-version", "6", "-target", f"{arch}-apple-macos14.0", *sources,
                    HERE / "AppServices.swift", HERE / "main.swift", *options, "-o", binary], check=True)
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", app], check=True)
    subprocess.run(["codesign", "--verify", "--strict", app], check=True)
    return binary


def menu_rows(rows):
    fields = {
        "title": str, "target": bool, "action": str, "key": str, "modifiers": int,
        "state": int, "enabled": bool, "separator": bool, "hidden": bool, "tag": int,
        "indent": int, "axRole": str, "axTitle": str,
    }
    return isinstance(rows, list) and len(rows) == 7 and all(
        isinstance(row, dict) and all(type(row.get(k)) is t for k, t in fields.items())
        for row in rows
    )


def popup_window(windows):
    if not isinstance(windows, list):
        raise ValueError("Missing probe window list")
    candidates = [w for w in windows if w["layer"] > 0 and w["bounds"]["Height"] >= 100]
    if len(candidates) != 1 or type(candidates[0].get("id")) is not int or candidates[0]["id"] <= 0:
        raise ValueError(
            "Expected one owned menu window with a valid window ID "
            f"(listed={len(windows)}, eligible={len(candidates)})"
        )
    return candidates[0]


def observation(data, mode):
    value = json.loads(data)
    if not isinstance(value, dict):
        raise ValueError(f"Expected a JSON object from the {mode} probe")
    if mode == "timing":
        fields = ("installationReadyNs", "firstRefreshNs", "medianRefreshNs")
        valid = all(type(value.get(k)) is int and value[k] > 0 for k in fields)
    elif mode == "open":
        valid = (type(value.get("pid")) is int and value["pid"] > 0
                 and menu_rows(value.get("rows"))
                 and isinstance(value.get("role"), str) and type(value.get("visibleChildren")) is int)
    else:
        combinations = value.get("combinations")
        valid = (isinstance(combinations, list) and len(combinations) == 4 and all(map(menu_rows, combinations))
                 and value.get("events") == ["usage", "notch-true", "settings", "updates"]
                 and all(value.get(k) is True for k in ("delegate", "image", "quitUsesResponder"))
                 and all(isinstance(value.get(k), str) and value[k] for k in ("buttonLabel", "tooltip")))
    if not valid:
        raise ValueError(f"Incomplete {mode} observation")
    if mode == "open":
        screens = value.get("screens")
        languages = value.get("languages")
        if not (all(isinstance(value.get(key), str) and value[key] for key in ("appearance", "locale"))
                and isinstance(languages, list) and languages and all(isinstance(v, str) and v for v in languages)
                and isinstance(screens, list) and screens and all(
                    isinstance(screen, dict) and all(isinstance(screen.get(key), str) and screen[key]
                                                     for key in ("frame", "colorSpace"))
                    and type(screen.get("scale")) in (int, float) and screen["scale"] > 0
                    for screen in screens)):
            raise ValueError("Incomplete menu display or locale observation")
        popup_window(value.get("windows"))
    return value


def observe(binary, *args):
    mode = "timing" if "--bench" in args else "open" if "--open" in args else "actions"
    return observation(subprocess.check_output([binary, *args], timeout=12), mode)


def read_open_menu(stream, timeout=8):
    deadline = time.monotonic() + timeout
    data = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([stream], [], [], remaining)[0]:
            raise RuntimeError("Timed out waiting for the probe's menu observation")
        chunk = os.read(stream.fileno(), 8192)
        if not chunk:
            raise ValueError("The menu probe closed before completing its observation")
        line, newline, _ = chunk.partition(b"\n")
        data.extend(line)
        if len(data) > 1024 * 1024:
            raise ValueError("Oversized menu probe observation")
        if newline:
            return observation(data, "open")


def held_path(path):
    return path.with_name("held-" + path.name)


def capture(binary, path, *, button=False):
    command = [binary, "--open", "--close-after-capture"]
    if button:
        command.append("--button")
    with subprocess.Popen(command,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        try:
            opened = read_open_menu(process.stdout)
            executable = binary.resolve(strict=True)
            reported = Path(opened["executable"])
            if not reported.is_absolute() or not reported.samefile(executable):
                raise ValueError("Menu observation did not belong to the requested executable")
            if opened["pid"] != process.pid:
                raise ValueError("Menu observation did not belong to the probe process")
            window = popup_window(opened["windows"])
            if window.get("ownerPID") != process.pid:
                raise ValueError("Captured menu window did not belong to the launched process")
            recorder = ["/usr/sbin/screencapture", "-x", "-o", f"-l{window['id']}"]
            # Keep recorder time separate from AppKit tracking. Neither timing
            # changes the capture deadline or which frames must match.
            timing = opened["menuTiming"]
            timing["firstStartNs"] = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
            subprocess.run([*recorder, path], check=True, timeout=4)
            timing["firstEndNs"] = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
            if button:
                # Keep the first frame even if the held window changes or closes.
                # Do not click again or choose between frames.
                extra = held_path(path)
                try:
                    if process.poll() is not None:
                        raise RuntimeError("Menu probe exited before the second recording")
                    timing["heldStartNs"] = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
                    subprocess.run([*recorder, extra], check=True, timeout=4)
                    timing["heldEndNs"] = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
                    if process.poll() is not None:
                        raise RuntimeError("Menu probe exited during the second recording")
                    opened["heldSha256"] = hashlib.sha256(extra.read_bytes()).hexdigest()
                except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                    opened["heldError"] = str(error)
            # Only the recorder owns the write end. EOF lets the probe dismiss its menu.
            process.stdin.close()
            try:
                status = process.wait(timeout=6)
                if status != 0:
                    raise RuntimeError(f"The captured menu probe exited with status {status}")
            except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                if not button:
                    raise
                opened["exitError"] = str(error)
            if button:
                if any(type(window["bounds"].get(k)) not in (int, float) or window["bounds"][k] <= 0
                       for k in ("Width", "Height")):
                    raise ValueError("Invalid status button menu dimensions")
                return {**opened, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
            return {"pid": process.pid, "executable": str(executable),
                    "appearance": opened["appearance"], "screens": opened["screens"],
                    "locale": opened["locale"], "languages": opened["languages"],
                    "window": window, "role": opened["role"], "visibleChildren": opened["visibleChildren"],
                    "rows": opened["rows"], "menuTiming": timing,
                    "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
        finally:
            if process.poll() is None:
                process.kill()


def compare_rasters(decoder, paths):
    rasters = []
    for path in paths:
        header, pixels = subprocess.check_output([decoder, path]).split(b"\n", 1)
        width, height = map(int, header.split())
        if width <= 0 or height <= 0 or len(pixels) != width * height * 4:
            raise ValueError(f"Invalid decoded menu dimensions for {path.name}")
        visible = (pixels[i:i + 3] for i in range(0, len(pixels), 4) if pixels[i + 3])
        first = next(visible, None)
        if first is None or not any(color != first for color in visible):
            raise ValueError(f"Empty or uniform menu capture in {path.name}")
        rasters.append(((width, height), pixels))
    (size_a, a), (size_b, b) = rasters
    if size_a != size_b:
        raise RuntimeError("The two popup sizes differ")
    return {
        "size": list(size_a),
        "differentPixels": sum(a[i:i + 4] != b[i:i + 4] for i in range(0, len(a), 4)),
    }


def repeat_popups(binaries, observations, directory, decoder, attempt, first_order):
    # Compare each program with its own first capture, then compare the reversed pair.
    report = {}
    paths = []
    for side in reversed(first_order):
        path = directory / f"{side}-repeat-popup.png"
        popup = attempt(f"{side} repeat popup", capture, binaries[side], path)
        if popup is None:
            continue
        report[side] = {"popup": popup}
        if (popup["role"], popup["visibleChildren"]) != ("AXMenu", 7):
            report[side]["error"] = "Expected an AXMenu with seven children"
            continue
        if popup["rows"] != observations[side]["popup"]["rows"]:
            report[side]["error"] = "Menu rows changed before the repeat capture"
            continue
        paths.append(path)
        report[side]["againstFirst"] = attempt(
            f"{side} repeat pixels", compare_rasters, decoder, [directory / f"{side}-popup.png", path]
        )
    if len(paths) == len(SIDES):
        if report["release"]["popup"]["rows"] == report["rust"]["popup"]["rows"]:
            report["between"] = attempt("reversed popup pixels", compare_rasters, decoder, paths)
        else:
            report["error"] = "The reversed popups exposed different menu rows"
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="matching macOS Rust bridge static library")
    parser.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    parser.add_argument("--output", required=True, type=Path, help="new directory for probes and observations")
    parser.add_argument("--capture", action="store_true", help="compare the live, owned popup windows (screen capture access required)")
    parser.add_argument("--first-popup", choices=SIDES,
                        help="choose which popup to capture first (alternates across Actions runs and retries, defaults to release locally)")
    parser.add_argument("--samples", default=0, type=int, help="number of interleaved startup and 400-update samples per executable")
    pair = parser.add_mutually_exclusive_group()
    pair.add_argument("--save-reference", type=Path, help="save a complete ARM64 capture for a hosted retry")
    pair.add_argument("--reference-attempt", "--reference-capture", type=Path,
                      help="replay signed probes on a separate hosted Mac")
    args = parser.parse_args()
    if args.archive is None and not args.reference_attempt:
        parser.error("--archive is required when building the menu probes")
    if args.save_reference or args.reference_attempt:
        if args.arch != "arm64" or not args.capture or os.environ.get("GITHUB_ACTIONS") != "true":
            parser.error("paired attempts require a hosted ARM64 capture")
        import paired_attempts
    if args.samples < 0:
        parser.error("--samples must be nonnegative")
    args.output.mkdir(parents=True, exist_ok=False)
    if args.reference_attempt:
        binaries, first = paired_attempts.restore(args.reference_attempt, args.output, ROOT)
        if args.first_popup and args.first_popup != first:
            parser.error("--first-popup conflicts with the reference attempt")
        args.first_popup = first
    else:
        with ThreadPoolExecutor(2) as pool:
            binaries = dict(zip(SIDES, pool.map(lambda side: build(side, args.arch, args.archive.resolve(strict=True), args.output), SIDES)))
    observations = {side: {"timings": []} for side in SIDES}
    failures = []

    def attempt(label, operation, *arguments, **options):
        try:
            return operation(*arguments, **options)
        except (KeyError, TypeError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            failures.append(f"{label}: {error}")
            return None

    try:
        for side, binary in binaries.items():
            actions = attempt(f"{side} actions", observe, binary)
            if actions is not None:
                observations[side]["actions"] = actions
        if observations["release"].get("actions") != observations["rust"].get("actions"):
            failures.append("Candidate menu properties or action dispatch differed from v2.1.41")
        if args.capture:
            run_number = os.environ.get("GITHUB_RUN_NUMBER", "")
            attempt_number = os.environ.get("GITHUB_RUN_ATTEMPT", "")
            hosted = os.environ.get("GITHUB_ACTIONS") == "true"
            if hosted and not all(value.isascii() and value.isdecimal() and value.strip("0")
                                  for value in (run_number, attempt_number)):
                raise ValueError("Invalid Actions run or attempt number for popup ordering")
            # Retrying this job gives the same commit the opposite first capture on a fresh runner.
            rust_first = hosted and (int(run_number[-1]) + int(attempt_number[-1]) - 1) % 2
            first = args.first_popup or ("rust" if rust_first else "release")
            observations["captureContext"] = {
                "head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                "runId": os.environ.get("GITHUB_RUN_ID"), **hosted_job(),
                "machine": os.uname().machine,
                "osBuild": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip(),
                "runnerImage": os.environ.get("ImageVersion"), "requestedSamples": args.samples,
                "executables": {side: {"path": str(binary.resolve()),
                                       "sha256": hashlib.sha256(binary.read_bytes()).hexdigest()}
                                for side, binary in binaries.items()},
            }
            order = SIDES if first == "release" else SIDES[::-1]
            observations["popupCaptureOrder"] = list(order)
            # Retain the menu opened by each real button as well as the fixed
            # popups. The two placements have separate full-frame comparisons.
            observations["statusButtonOrderBeforePopups"] = list(order)
            button_paths = {side: args.output / f"{side}-button-popup.png" for side in order}
            buttons = {
                side: attempt(f"{side} statusButton", capture, binaries[side], button_paths[side], button=True)
                for side in order
            }
            paths = []
            for side in order:
                path = args.output / f"{side}-popup.png"
                popup = attempt(f"{side} popup", capture, binaries[side], path)
                button = buttons[side]
                for field, item in (("popup", popup), ("statusButton", button)):
                    if item is None:
                        continue
                    observations[side][field] = item
                    if (item["role"], item["visibleChildren"]) != ("AXMenu", 7):
                        failures.append(f"{side} {field}: expected an AXMenu with seven children")
                    elif field == "popup":
                        paths.append(path)
                if button is not None:
                    for issue in ("heldError", "exitError"):
                        if issue in button:
                            failures.append(f"{side} status button {issue}: {button[issue]}")
                if popup is not None and button is not None and button["rows"] != popup["rows"]:
                    failures.append(f"{side} status button exposed different menu rows from its popup")
            fixed_ready = len(paths) == len(SIDES)
            buttons_ready = all(buttons.values())
            if fixed_ready and observations["release"]["popup"]["rows"] != observations["rust"]["popup"]["rows"]:
                failures.append("The two captured popups exposed different menu rows")
            decoder = args.output / "rgba"
            built = None
            held_ready = any(button is not None and "heldError" not in button for button in buttons.values())
            if buttons_ready or fixed_ready or held_ready:
                built = attempt("build RGBA decoder", subprocess.run,
                                ["xcrun", "swiftc", HERE / "rgba.swift", "-o", decoder], check=True)
            if built is not None and buttons_ready:
                clicks = attempt("compare status button images", compare_rasters, decoder,
                                 list(button_paths.values()))
                if clicks is not None:
                    observations["statusButtonVisual"] = clicks
                    if clicks["differentPixels"]:
                        failures.append("The status button menu pixels differ")
            # Each held frame belongs to a single click. Keep this check even
            # if the other application could not open or record its menu.
            if built is not None:
                for side, button in buttons.items():
                    if button is None:
                        continue
                    visual = observations.get("statusButtonVisual")
                    if "heldError" not in button:
                        path = button_paths[side]
                        held = attempt(f"{side} held status button pixels", compare_rasters,
                                       decoder, [path, held_path(path)])
                        if held is not None:
                            button["heldAgainstFirst"] = held
                            if held["differentPixels"]:
                                failures.append(f"{side} status button menu changed while open")
                            if visual is None:
                                visual = held
                    if visual is not None:
                        bounds = popup_window(button["windows"])["bounds"]
                        if not any([round(bounds[k] * screen["scale"]) for k in ("Width", "Height")] == visual["size"]
                                   for screen in button["screens"]):
                            failures.append(f"{side} status button capture does not cover the menu window")
            if built is not None and fixed_ready:
                visual = attempt("compare popup images", compare_rasters, decoder, paths)
                if visual is not None:
                    observations["visual"] = visual
                    if visual["differentPixels"]:
                        failures.append("The captured popup pixels differ; inspect the two PNGs")
                    if visual["differentPixels"] or (hosted and args.arch == "arm64"):
                        repeat = attempt("repeat popups in reverse order", repeat_popups,
                                         binaries, observations, args.output, decoder, attempt, order)
                        observations["reverseCapture"] = repeat
                        if repeat is not None:
                            comparisons = [repeat.get("between")] + [
                                repeat.get(side, {}).get("againstFirst") for side in SIDES
                            ]
                            if any(row is None or row["differentPixels"] != 0 for row in comparisons):
                                failures.append("Repeated popup frames were incomplete or their pixels differed")
        for index in range(args.samples):
            for side in (SIDES if index % 2 else reversed(SIDES)):
                start = time.perf_counter_ns()
                sample = attempt(f"{side} timing pair {index + 1}", observe, binaries[side], "--bench")
                if sample is not None:
                    sample["pair"] = index + 1
                    sample["processNs"] = time.perf_counter_ns() - start
                    observations[side]["timings"].append(sample)
    finally:
        if failures:
            observations["failures"] = failures
        (args.output / "observations.json").write_text(json.dumps(observations, indent=2) + "\n")
    if args.reference_attempt or args.save_reference:
        operation = paired_attempts.compare if args.reference_attempt else paired_attempts.save
        paths = (args.reference_attempt, args.output) if args.reference_attempt else (args.output, args.save_reference)
        attempt("paired popup captures", operation, *paths)
        if failures:
            observations["failures"] = failures
            (args.output / "observations.json").write_text(json.dumps(observations, indent=2) + "\n")
    if failures:
        raise RuntimeError("\n".join(failures))


if __name__ == "__main__":
    main()
