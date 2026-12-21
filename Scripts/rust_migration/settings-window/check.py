#!/usr/bin/env python3
"""Compare only the Settings windows and accessibility controls of two isolated app processes."""

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
import os
import plistlib
import shutil
import sqlite3
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import traceback

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import populated
from benchmark_gui_idle import isolated_process, observer_session
from check_macos_data_rollback import (
    PROFILE,
    STABLE_EXECUTABLE_SHA256,
    add_tokens,
    query,
)

CATEGORIES = ("General", "Usage", "Providers", "Notch", "Diagnostics", "Information")


# Both isolated apps run in English. The footer uses SwiftUI's live relative clock.
USAGE_CAPTURE_AGE = "4 sec"


def updated_age(tree):
    rows = [line.split("|", 4) for line in tree.splitlines()]
    labels = [i for i, row in enumerate(rows) if row[1:] == ["AXStaticText", "", "", "Updated"]]
    if len(labels) != 1:
        return None
    index = labels[0]
    if index + 1 < len(rows) and rows[index + 1][:-1] == [rows[index][0], "AXStaticText", "", ""]:
        return rows[index + 1][-1]
    return None


def shows_capture_age(tree, age=USAGE_CAPTURE_AGE):
    return updated_age(tree) == age


def login_state(labels):
    rows = [line.split("|") for line in labels.splitlines()]
    switches = [i for i, row in enumerate(rows)
                if row[1:2] == ["AXCheckBox"] and "Launch at Login" in row[2:4]]
    if len(switches) != 1 or switches[0] + 1 >= len(rows):
        raise RuntimeError("Expected a Launch at Login switch and status")
    i = switches[0]
    depth, _, _, _, state, enabled = rows[i]
    if state not in {"0", "1"} or enabled not in {"enabled=false", "enabled=true"}:
        raise RuntimeError("Unexpected Launch at Login switch")
    label = rows[i + 1]
    if len(label) != 5 or label[:4] != [depth, "AXStaticText", "", ""] or not label[4].startswith("Status, "):
        raise RuntimeError("Missing Launch at Login status")
    status = label[4][len("Status, "):]
    if status not in {"Checking…", "Off", "Enabled", "Approval required", "Unavailable", "Unknown"}:
        raise RuntimeError("Unexpected Launch at Login status")
    buttons = [j for j, row in enumerate(rows)
               if row[1:2] == ["AXButton"] and "Open Login Items Settings" in row[2:4]]
    if buttons != ([i + 2] if status == "Approval required" else []):
        raise RuntimeError("Unexpected Login Items approval controls")
    if status != "Checking…" and state != ("1" if status == "Enabled" else "0"):
        raise RuntimeError("Inconsistent Launch at Login switch and status")
    # During refresh the disabled switch can still have the previous status.
    # Only the value, enabled flag, status and approval button may change.
    ready = enabled == "enabled=true" and status != "Checking…"
    return ready, (rows[:i], rows[i][:4], rows[i + 2 + len(buttons):])


def general_labels(observe, home, stem):
    # Keep the first full tree and resolve the live service within the original
    # tree request budget. Both final AX reads and both frames remain unfiltered.
    deadline = time.monotonic() + 30
    first = None
    while (remaining := deadline - time.monotonic()) > 0:
        labels = observe("general-tree", timeout=remaining).replace(str(home), "<fixture-home>")
        if first is None:
            stem.with_suffix(".initial.txt").write_text(labels + "\n")
        ready, controls = login_state(labels)
        if first is None:
            first = controls
        elif controls != first:
            raise RuntimeError("General controls changed during the Launch at Login check")
        if time.monotonic() > deadline:
            break
        if ready:
            return labels
        time.sleep(min(0.1, max(0, deadline - time.monotonic())))
    raise RuntimeError("Launch at Login status did not settle before General capture")


def stable_frames(observe, wid, width, height, stem):
    # Snapshot only the owned window, including its title bar.
    def snapshot(path):
        # Before Python 3.15, wait on pipe EOF to avoid 50 ms polling sleeps
        # between the two frames. Later macOS builds already wait via kqueue.
        try:
            result = subprocess.run(
                ["/usr/sbin/screencapture", "-x", "-o", "-l", wid, path],
                stdout=subprocess.PIPE if sys.version_info < (3, 15) else None,
                check=True, timeout=12,
            )
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
            if error.stdout:
                try:
                    sys.stdout.buffer.write(error.stdout)
                except (OSError, ValueError) as diagnostic:
                    print(f"Could not forward capture output: {diagnostic}", file=sys.stderr)
            raise
        if result.stdout:
            sys.stdout.buffer.write(result.stdout)

    first = stem.with_suffix(".png")
    repeat = stem.with_suffix(".repeat.png")
    if observe("capture-state", width, height) != "focused":
        raise RuntimeError(f"Owned window lost focus before {stem.name}")
    snapshot(first)
    for attempt in range(1, 7):
        time.sleep(0.2)
        snapshot(repeat)
        if observe("capture-state", width, height) != "focused":
            raise RuntimeError(f"Owned window lost focus during {stem.name}")
        if digest(first) == digest(repeat):
            return attempt + 1
        if attempt < 6:
            shutil.copyfile(repeat, first)
    raise RuntimeError(f"Owned window did not produce two stable frames for {stem.name}")


def capture_usage(observe, wid, width, height, stem, open_usage):
    # Reentering this pane refreshes the offline store in both tested apps.
    # Only retry the observed clock rollover. A changed control or missing age fails.
    original_labels = None
    for attempt in range(3):
        if attempt:
            observe("select", "General")
            wid = observe("select", "Usage")
        with open_usage(wid, width, height) as read_usage:
            deadline = time.monotonic() + 12
            labels = ""
            while (remaining := deadline - time.monotonic()) > 0:
                try:
                    labels = read_usage("tree", timeout=remaining)
                except TimeoutError:
                    break
                if shows_capture_age(labels):
                    break
                time.sleep(0.03)
            stem.with_suffix(".ax.txt").write_text(labels + "\n")
            if time.monotonic() > deadline or not shows_capture_age(labels):
                raise RuntimeError(f"Missing Updated {USAGE_CAPTURE_AGE} before {stem.name}")
            if original_labels is None:
                original_labels = labels
            elif labels != original_labels:
                raise RuntimeError(f"Reopening Usage changed its controls before {stem.name}")
            capture_start = time.monotonic()
            samples = stable_frames(read_usage, wid, width, height, stem)
            frames_ready = time.monotonic()
            after = read_usage("tree")
            tree_ready = time.monotonic()
        timing = {
            "samples": samples,
            "stableFramesSeconds": frames_ready - capture_start,
            "finalTreeSeconds": tree_ready - frames_ready,
        }
        if after == labels:
            return {**timing, "updatedAge": USAGE_CAPTURE_AGE, "clockRetries": attempt}

        # Keep the original trees and images outside the completed-pane file pattern.
        rejected = stem.parent / "clock-observations" / stem.name / str(attempt + 1)
        rejected.mkdir(parents=True)
        (rejected / "after.ax.txt").write_text(after + "\n")
        for suffix in (".ax.txt", ".png", ".repeat.png"):
            frame = stem.with_suffix(suffix)
            frame.replace(rejected / frame.name)
        try:
            (rejected / "timing.json").write_text(json.dumps(timing) + "\n")
        except OSError as error:
            print(f"Could not save clock timing for {stem.name}: {error}", file=sys.stderr)
        if not clock_advanced(labels, after):
            raise RuntimeError(f"Usage controls changed during capture of {stem.name}")
    raise RuntimeError(f"Updated age changed during all three captures of {stem.name}")


def clock_advanced(before, after):
    old = before.splitlines()
    new = after.splitlines()
    return (
        len(old) == len(new)
        and shows_capture_age(before)
        and updated_age(after) in ("5 sec", "6 sec")
        and sum(a != b for a, b in zip(old, new)) == 1
    )


def record_selection_timeout(proc, output, title, error):
    trace = (error.stderr or b"").decode(errors="replace")
    log = output / "selection-timeouts.log"
    first_timeout = not log.exists()
    with log.open("a", encoding="utf-8") as stream:
        print(title, trace, sep="\n", file=stream)
    if first_timeout:
        sample_app(proc, output / "selection-timeout.sample.txt")


def sample_app(proc, path):
    # The parent still owns this unreaped child. Capture only the disposable app.
    if proc.poll() is None:
        subprocess.run(
            ["/usr/bin/sample", str(proc.pid), "1", "10", "-file", path],
            check=True, timeout=8, stdout=subprocess.DEVNULL,
        )


def capture(observer, app, work, output, appearance, anchor=None):
    work.mkdir()
    policy = work / "fixture.sb"
    policy.write_text(PROFILE)
    home = work / "home"
    source = home / ".codex/sessions/offline-settings.jsonl"
    source.parent.mkdir(parents=True)
    if anchor is not None:
        expected = populated.seed(source.parent, anchor)
    else:
        source.write_text(
            '{"type":"session_meta","payload":{"id":"offline-settings"}}\n'
        )
        add_tokens(source, 100, 0, 1)
    with isolated_process(
        app / "Contents/MacOS/CodeRim",
        work,
        policy,
        ["-AppleInterfaceStyle", appearance, "-AppleLanguages", "(en)"],
    ) as (proc, _, _):

        sampled_error = False

        def observe(*args, timeout=30):
            nonlocal sampled_error
            if proc.poll() is not None:
                raise RuntimeError(f"Disposable app exited with {proc.returncode}")
            selecting = args[0] == "select"
            try:
                value = subprocess.check_output(
                    [observer, str(proc.pid), app, *args], text=not selecting, timeout=timeout,
                    stderr=subprocess.PIPE if selecting else None,
                )
                return (value.decode() if selecting else value).strip()
            except subprocess.TimeoutExpired as error:
                if selecting:
                    try:
                        record_selection_timeout(proc, output, args[1], error)
                    except (OSError, subprocess.SubprocessError) as diagnostic_error:
                        print(f"Selection diagnostics failed: {diagnostic_error}", file=sys.stderr)
                raise
            except subprocess.CalledProcessError as error:
                if error.stderr:
                    print(error.stderr.decode(errors="replace").rstrip(), file=sys.stderr)
                # A missing AX window can fail immediately and cascade into later
                # resize failures. Preserve the first stack separately from timeouts.
                if not sampled_error and args[0] != "open":
                    sampled_error = True
                    try:
                        sample_app(proc, output / "observer-error.sample.txt")
                    except (OSError, subprocess.SubprocessError) as diagnostic_error:
                        print(f"Observer diagnostics failed: {diagnostic_error}", file=sys.stderr)
                raise

        database = home / "Library/Application Support/CodexMeter/CodexMeter.sqlite"
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline and proc.poll() is None:
            if database.exists():
                try:
                    if (
                        populated.stored_rows(database) == expected
                        if anchor is not None
                        else query(database)["watermarks"] == [100]
                    ):
                        break
                except sqlite3.OperationalError:
                    pass
            time.sleep(0.25)
        else:
            raise RuntimeError("Fixture did not reach its known database state")
        try:
            observe("open")
        except subprocess.TimeoutExpired:
            # Opening can stall before any pane or selection diagnostics exist.
            # Sample the same disposable child before isolated_process reaps it.
            try:
                output.mkdir(parents=True)
                sample_app(proc, output / "open-timeout.sample.txt")
            except (OSError, subprocess.SubprocessError) as diagnostic_error:
                print(f"Open diagnostics failed: {diagnostic_error}", file=sys.stderr)
            raise
        output.mkdir(parents=True)
        focus = {"afterOpen": observe("focus-state"), "panes": {}}

        @contextmanager
        def open_usage(wid, width, height):
            command = [observer, str(proc.pid), app, "usage-stream", width, height, wid]
            with observer_session(command, record_limit=1024 * 1024) as request:
                def read_usage(action, *size, timeout=12):
                    if size and size != (width, height):
                        raise ValueError("Usage observation requested for a different window size")
                    if proc.poll() is not None:
                        raise RuntimeError(f"Disposable app exited with {proc.returncode}")
                    value = request((action + "\n").encode(), time.monotonic() + timeout)
                    if not isinstance(value, str):
                        raise ValueError("Unexpected Usage observation")
                    return value.strip().replace(str(home), "<fixture-home>")

                yield read_usage

        def capture_pane(title, width, height, stem):
            wid = observe("select", title)
            selected_focus = observe("focus")
            time.sleep(1.10)

            receipt = {"focus": selected_focus}
            if title == "Usage" and anchor is None:
                receipt.update(capture_usage(observe, wid, width, height, stem, open_usage))
                return receipt
            tree_command = "general-tree" if title == "General" else "tree"
            if title == "General":
                labels = general_labels(observe, home, stem)
            else:
                labels = observe(tree_command).replace(str(home), "<fixture-home>")
            if anchor is not None:
                deadline = time.monotonic() + 12
                while (
                    not populated.chart_visible(labels)
                    and time.monotonic() < deadline
                ):
                    time.sleep(0.2)
                    labels = observe("tree").replace(str(home), "<fixture-home>")
                if not populated.chart_visible(labels):
                    stem.with_suffix(".ax.txt").write_text(labels + "\n")
                    raise RuntimeError(
                        "Missing populated daily chart in " + str(stem)
                    )
            stem.with_suffix(".ax.txt").write_text(labels + "\n")
            receipt["samples"] = stable_frames(observe, wid, width, height, stem)
            if title == "General":
                # ServiceManagement can finish answering while these frames are taken.
                after = observe(tree_command).replace(str(home), "<fixture-home>")
                stem.with_suffix(".after.txt").write_text(after + "\n")
            return receipt

        failures = {}
        normal = ("normal", "960", "672")
        compact = ("compact", "860", "620")
        if anchor is not None:
            batches = [(normal, ("Usage",)), (compact, ("Usage",))]
        else:
            # Information can block AppKit in IconServices. Visit the other panes
            # at both sizes before making that request on this same app process.
            other_panes = tuple(title for title in CATEGORIES if title != "Information")
            batches = [(normal, other_panes), (compact, other_panes),
                       (normal, ("Information",)), (compact, ("Information",))]
        for (shape, width, height), titles in batches:
            try:
                observe("resize", width, height)
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
                for title in titles:
                    failures[shape + "-" + title.lower()] = str(error)
                traceback.print_exc()
                continue
            for title in titles:
                stem = output / (shape + "-" + title.lower())
                try:
                    if shape == "compact" and title == "Information":
                        # Exercise the original Diagnostics-to-Information transition at each size.
                        observe("select", "Diagnostics")
                    focus["panes"][stem.name] = capture_pane(title, width, height, stem)
                except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
                    failures[stem.name] = str(error)
                    traceback.print_exc()
        (output / "focus.json").write_text(json.dumps(focus, indent=2) + "\n")
        if failures:
            (output / "pane-failures.json").write_text(json.dumps(failures, indent=2) + "\n")
            raise RuntimeError("Incomplete Settings panes: " + json.dumps(failures))
        if anchor is not None:
            (output / "fixture.json").write_text(json.dumps(expected, indent=2) + "\n")


def digest(executable):
    with executable.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def prepare_appearance(source, directory, appearance):
    bundle = directory / "CodeRim.app"
    subprocess.run(
        ["/bin/cp", "-cpR", source, bundle], check=True
    )
    executable = bundle / "Contents/MacOS/CodeRim"
    subprocess.run(
        ["codesign", "--verify", "--deep", "--strict", bundle], check=True
    )
    if appearance == "Light":
        # System-wide user preferences are never changed. On a dark host AppKit
        # reads the per-bundle light override from a separately signed QA copy.
        info = bundle / "Contents/Info.plist"
        metadata = plistlib.loads(info.read_bytes())
        metadata["NSRequiresAquaSystemAppearance"] = True
        info.write_bytes(plistlib.dumps(metadata))
        subprocess.run(
            [
                "codesign",
                "--force",
                "--sign",
                "-",
                "--preserve-metadata=identifier,entitlements",
                bundle,
            ],
            check=True,
        )
        subprocess.run(
            ["codesign", "--verify", "--deep", "--strict", bundle],
            check=True,
        )
    receipt = {
        "sha256": digest(executable),
        "lightInfoOverride": appearance == "Light",
        "uuid": subprocess.check_output(
            ["xcrun", "dwarfdump", "--uuid", executable], text=True
        )
        .replace(str(executable), "<executable>")
        .splitlines(),
    }
    return bundle, receipt


def capture_order(run_number, first=None):
    if first is not None and (run_number is not None or first not in ("reference", "candidate")):
        raise ValueError("Invalid local Settings order")
    if run_number is None and first is None:
        return [(side, mode) for side in ("reference", "candidate") for mode in ("Dark", "Light")]
    # Each side runs first in one appearance. Across successive runs, each opens in every position.
    if first is None:
        first = "candidate" if int(run_number) % 2 else "reference"
    second = "reference" if first == "candidate" else "candidate"
    return [(first, "Dark"), (second, "Dark"), (second, "Light"), (first, "Light")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument(
        "--populated-usage",
        action="store_true",
        help="Capture the seven-day chart with current synthetic events and verify its data",
    )
    parser.add_argument("--settings-first", choices=("reference", "candidate"),
                        help="Local only. Reverse the app order for the Light appearance.")
    args = parser.parse_args()
    if args.settings_first and any(k in os.environ for k in ("CI", "GITHUB_ACTIONS", "GITHUB_RUN_NUMBER")):
        parser.error("Cannot override CI Settings order")
    anchor = datetime.now(timezone.utc).date() if args.populated_usage else None
    out = args.output.resolve()
    out.mkdir(exist_ok=False)
    hashes = {
        k: digest(getattr(args, k) / "Contents/MacOS/CodeRim")
        for k in ["reference", "candidate"]
    }
    if (
        hashes["reference"] != STABLE_EXECUTABLE_SHA256
        or hashes["candidate"] == hashes["reference"]
    ):
        raise ValueError("Expected the published executable and a distinct candidate")
    run_number = os.environ.get("GITHUB_RUN_NUMBER") if os.environ.get("GITHUB_ACTIONS") == "true" else None
    order = capture_order(run_number, args.settings_first)
    sessions = []
    prepared = {"reference": {}, "candidate": {}}
    tested = {"reference": {}, "candidate": {}}
    failures = {}
    with tempfile.TemporaryDirectory(
        dir="/private/tmp", prefix="coderim-settings-window-"
    ) as name:
        root = Path(name)
        observer = root / "observer"
        subprocess.run(
            ["swiftc", "-O", HERE / "main.swift", "-o", observer], check=True
        )
        for kind, appearance in order:
            label = f"{kind}/{appearance}"
            sessions.append(label)
            try:
                with tempfile.TemporaryDirectory(dir=root, prefix=f"{kind}-{appearance}-") as directory:
                    work = Path(directory)
                    bundle, receipt = prepare_appearance(getattr(args, kind), work, appearance)
                    prepared[kind][appearance] = receipt
                    capture(observer, bundle, work / "profile", out / kind / appearance, appearance, anchor)
                    tested[kind][appearance] = receipt
            except Exception as error:
                failures[label] = str(error) or type(error).__name__
                print(f"{label} capture failed", file=sys.stderr, flush=True)
                traceback.print_exc()
            else:
                print(kind, appearance, flush=True)
    (out / "capture.json").write_text(
        json.dumps(
            {
                "sha256": hashes,
                "captureFailures": failures,
                "sessionOrder": sessions,
                "preparedBundles": prepared,
                "testedBundles": tested,
                "categories": ["Usage"] if anchor is not None else list(CATEGORIES),
                "chartAnchorUTC": anchor.isoformat() if anchor is not None else None,
                "sizesInPoints": [[960, 672], [860, 620]],
                "sourceTokens": 1200 if anchor is not None else 100,
                "mode": "CGWindowID selected by exact executable PID, title and layer",
                "requiresFocusedWindow": True,
                "requiresGeneralAXBracket": anchor is None,
            },
            indent=2,
        )
        + "\n"
    )

    if failures:
        raise SystemExit("Incomplete Settings captures: " + ", ".join(failures))


if __name__ == "__main__":
    main()
