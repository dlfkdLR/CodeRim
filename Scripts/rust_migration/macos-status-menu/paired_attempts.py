"""Keep the first complete hosted capture and compare the same positions on a retry."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

PIXEL_TOOLS = Path(__file__).resolve().parent.parent / "ui_comparison"
sys.path.insert(0, str(PIXEL_TOOLS))
from pixels import decode, difference

SIDES = ("release", "rust")
APP = Path("MenuProbe.app")
EXECUTABLE = APP / "Contents/MacOS/MenuProbe"
BUNDLE_FILES = (EXECUTABLE, APP / "Contents/Info.plist", APP / "Contents/_CodeSignature/CodeResources")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def receipt(directory):
    from check import observation

    data = json.loads((directory / "observations.json").read_bytes())
    ctx = data["captureContext"]
    require(re.fullmatch(r"[0-9a-f]{40}", ctx["head"]) and ctx["machine"] == "arm64"
            and all(isinstance(ctx[k], str) and ctx[k].strip() for k in ("osBuild", "runnerImage"))
            and all(re.fullmatch(r"[1-9][0-9]*", ctx[k]) for k in ("runId", "attempt")),
            "Incomplete ARM64 runner identity")
    order = data["popupCaptureOrder"]
    require(order in (list(SIDES), list(reversed(SIDES))), "Invalid popup capture order")
    require(data["statusButtonOrderBeforePopups"] == order, "Unexpected status button order")
    failures = data.get("failures", [])
    require(isinstance(failures, list) and all(isinstance(reason, str) and reason for reason in failures),
            "Invalid native comparison failures")
    for side in SIDES:
        for key, mode in (("actions", "actions"), ("statusButton", "open")):
            require(isinstance(data.get(side), dict) and key in data[side],
                    f"{side}: incomplete capture, missing {key}")
            observation(json.dumps(data[side][key]), mode)
        samples = data[side]["timings"]
        require(type(ctx["requestedSamples"]) is int and ctx["requestedSamples"] >= 0
                and len(samples) == ctx["requestedSamples"], f"{side}: incomplete timings")
        for index, sample in enumerate(samples, start=1):
            observation(json.dumps(sample), "timing")
            require(sample["pair"] == index and type(sample["processNs"]) is int and sample["processNs"] > 0,
                    f"{side}: incomplete timing pair")
    reverse = data["reverseCapture"]
    for measurement in (data["statusButtonVisual"], data["visual"], reverse["between"], *(reverse[side]["againstFirst"] for side in SIDES)):
        require(isinstance(measurement, dict), "Missing native pixel comparison")
        width, height = measurement["size"]
        count = measurement["differentPixels"]
        require(type(width) is int and width > 0 and type(height) is int and height > 0
                and type(count) is int and 0 <= count <= width * height, "Incomplete native pixel comparison")
    return data


def decoder_at(directory):
    decoder = directory / "rgba"
    flags = shlex.split(subprocess.check_output(["pkg-config", "--cflags", "--libs", "libpng"], text=True))
    subprocess.run(["cc", "-O2", PIXEL_TOOLS / "decode_rgba.c", "-o", decoder, *flags], check=True)
    return decoder


def frames(directory, data):
    # The live capture already checked the executable inode, PID and window owner.
    # Validate the bindings again after the recorder and artifact transport.
    from check import observation, popup_window

    result = []
    pids = set()
    order = data["popupCaptureOrder"]
    captures = [(side, "button") for side in order] + [(side, "fixed") for side in order]
    captures.extend((side, "repeat") for side in reversed(order))
    for side, kind in captures:
        entry = (data["reverseCapture"] if kind == "repeat" else data)[side]
        popup = entry["statusButton" if kind == "button" else "popup"]
        name = side + ("" if kind == "fixed" else "-" + kind) + "-popup.png"
        image = directory / name
        exe = data["captureContext"]["executables"][side]
        require(Path(exe["path"]).is_absolute() and exe["path"].endswith("/" + str(Path(side) / EXECUTABLE))
                and exe["path"] == popup["executable"] and sha(directory / side / EXECUTABLE) == exe["sha256"]
                and sha(image) == popup["sha256"], f"{name}: capture or executable identity mismatch")
        window = popup_window(popup["windows"]) if kind == "button" else popup["window"]
        pid = popup["pid"]
        observation(json.dumps({**popup, "windows": [window]}), "open")
        require(pid == window["ownerPID"] and pid not in pids and popup["role"] == "AXMenu"
                and popup["visibleChildren"] == 7,
                f"{name}: invalid window ownership or menu contents")
        pids.add(pid)
        bounds = window["bounds"]
        require(all(type(bounds[k]) in (int, float) for k in ("X", "Y", "Width", "Height"))
                and bounds["Width"] > 0, f"{name}: incomplete window geometry")
        state = {k: popup[k] for k in ("appearance", "locale", "languages", "screens", "rows")}
        result.append((side, image, {**state, "windowBounds": bounds, "windowLayer": window["layer"]}))
    return result


def copy_bundles(source, destination, data, *, sides=SIDES):
    binaries = {}
    for side in sides:
        for relative in BUNDLE_FILES:
            src = source / side / relative
            require(src.is_file() and src.resolve() == source.resolve() / side / relative,
                    f"Unexpected bundle input: {side}/{relative}")
            target = destination / side / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, target)
        bundle = destination / side / APP
        binary = destination / side / EXECUTABLE
        binary.chmod(0o755)  # GitHub artifact downloads normalize file permissions.
        info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
        require(info["CFBundleIdentifier"] == f"dev.coderim.migration.menu-probe.{side}"
                and info["CFBundleExecutable"] == binary.name
                and sha(binary) == data["captureContext"]["executables"][side]["sha256"],
                f"{side}: restored bundle identity mismatch")
        subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
        binaries[side] = binary
    return binaries


def save(source, destination):
    data = receipt(source)
    captures = frames(source, data)
    # Publish only after both signed bundles and all six images were validated.
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        tmp = Path(tmp)
        decoder = decoder_at(tmp)
        for _, path, _ in captures:
            size, _ = decode(decoder, path, tmp / "pixels")
            visual = "statusButtonVisual" if path.name.endswith("-button-popup.png") else "visual"
            require(list(size) == data[visual]["size"], f"{path.name}: different native and decoded dimensions")
        staged = tmp / "reference"
        copy_bundles(source, staged, data)
        for image in [source / "observations.json", *(path for _, path, _ in captures)]:
            shutil.copyfile(image, staged / image.name)
        staged.rename(destination)


def same_attempt_host(reference, current):
    ids = [context.get("checkRunId") for context in (reference, current)]
    return (reference["attempt"] == current.get("attempt") and reference.get("job") == "macos-storage-menu"
            and reference.get("environment") == current.get("environment") == "github-hosted"
            and all(isinstance(value, str) and re.fullmatch(r"[1-9][0-9]*", value) for value in ids)
            and ids[0] != ids[1])


def is_later_capture(reference, current):
    attempt = current.get("attempt")
    if not isinstance(attempt, str) or not re.fullmatch(r"[1-9][0-9]*", attempt):
        return False
    if current.get("job") == "macos-menu-replay":
        return same_attempt_host(reference, current)
    return int(reference["attempt"]) < int(attempt)


def checked_reference(source, root, *, release_control=False):
    from check import hosted_job

    data = receipt(source)
    ctx = data["captureContext"]
    current = hosted_job()
    independent = (current["job"] == "macos-menu-release-control" and same_attempt_host(ctx, current)
                   if release_control else is_later_capture(ctx, current))
    require(os.environ.get("GITHUB_ACTIONS") == "true" and ctx["runId"] == os.environ.get("GITHUB_RUN_ID")
            and independent
            and ctx["head"] == subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
            and ctx["machine"] == os.uname().machine, "Reference came from another run, revision or architecture")
    if release_control or current["job"] == "macos-menu-replay":
        require(ctx["osBuild"] == subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()
                and ctx["runnerImage"] == os.environ.get("ImageVersion"), "Different replay runner image")
    frames(source, data)
    return data


def restore(source, destination, root):
    data = checked_reference(source, root)
    return copy_bundles(source, destination, data), data["popupCaptureOrder"][1]


def compare(reference, current):
    first, second = (receipt(d) for d in (reference, current))
    a, b = (data["captureContext"] for data in (first, second))
    for field in ("runId", "head", "machine", "osBuild", "runnerImage", "requestedSamples"):
        require(a[field] == b[field], f"Different runner context: {field}")
    require(is_later_capture(a, b)
            and first["popupCaptureOrder"] == second["popupCaptureOrder"][::-1],
            "Expected an independent capture with reversed popup order")
    for side in SIDES:
        require(a["executables"][side]["sha256"] == b["executables"][side]["sha256"],
                f"{side}: different executables across attempts")
    original, retry = frames(reference, first), frames(current, second)
    rows = []
    with tempfile.TemporaryDirectory(dir=current) as tmp:
        tmp = Path(tmp)
        decoder = decoder_at(tmp)
        for (side, left, state), (other, right, retry_state) in zip(original, retry):
            require(side != other, "Matched position did not swap implementations")
            rows.append({"position": len(rows) + 1, "reference": left.name, "retry": right.name,
                         "differentFields": [k for k in state if state[k] != retry_state[k]],
                         **difference(decoder, left, right, tmp / "pixels")})
    report = {"referenceAttempt": a["attempt"], "retryAttempt": b["attempt"],
              "referenceCheckRunId": a.get("checkRunId"), "replayCheckRunId": b.get("checkRunId"), "positions": rows,
              "referenceFailures": first.get("failures", []), "retryFailures": second.get("failures", [])}
    (current / "matched-positions.json").write_text(json.dumps(report, indent=2) + "\n")
    require(all(not row["differentFields"] and row["changedPixels"] == 0 for row in rows),
            "Matched popup positions differ across attempts")
    require(not report["referenceFailures"], "The reference attempt recorded native comparison failures")
