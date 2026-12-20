"""Compare two private captures offline. Never enumerate, launch or modify a device."""
import hashlib
import importlib.util
import json
import math
from pathlib import Path
import re
import shlex
import statistics
import struct
import subprocess
import tempfile
import xml.etree.ElementTree as ET

LEGACY_STATES = ("dashboard", "settings", "providers", "search", "device-menu",
                 "disconnect-confirmation", "disconnect-cancelled", "island-compact", "island-expanded")
SCREENS = LEGACY_STATES + ("lock-screen",)
STATES = SCREENS + ("lock-screen-navigation", "lock-screen-accessibility")
REFERENCE_COMMIT = "14c332b30fd35cd266b40a4f9384b4b065b63707"  # v2.1.41
DIGEST = re.compile("[0-9a-f]{64}")
UDID = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{8}-[0-9a-f]{16})", re.I)


def plan(args, root):
    return [
        "Offline only. See IPHONE.ko.md for physical iPhone collection on a dedicated test fixture.",
        "Use two different build captures with capture.json, screens/*.png and runs/NN.trace.",
        "Record both app and Live Activity binaries, source commits, install order and Lock Screen observations.",
        "Read only xctrace export --toc from each local trace. Compare the iPhone, OS and app target.",
        "Compare every original PNG pixel and report all manual launch, CPU and footprint samples.",
        "No installation, launch, termination or device discovery. Independent review remains required.",
    ]


def require(valid):
    if not valid:
        raise ValueError("Missing or inconsistent capture")


def pairs(items):
    result = dict(items)
    require(len(result) == len(items))
    return result


def capture(folder):
    path = folder / "capture.json"
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 65536)
    raw = path.read_bytes()
    meta = json.loads(raw, object_pairs_hook=pairs)
    require(isinstance(meta, dict) and meta.get("source") == "physical-iphone"
            and meta.get("dedicatedFixture") is True and meta.get("bundleID") == "dev.coderim.mobile")
    for key in ("executableSHA256", "protocolSHA256"):
        if key == "executableSHA256" and meta.get(key) is None:
            continue  # Report explicit manual failures only. Do not compare unidentified builds.
        require(DIGEST.fullmatch(meta[key]) and len(set(meta[key])) > 1)
    steps = meta["observed"]
    # Keep explicit failures and original PNGs from older captures even when the
    # Lock Screen was never measured. An arbitrary partial schema is invalid.
    require(isinstance(steps, dict) and set(steps) in (set(STATES), set(LEGACY_STATES))
            and all(type(x) is bool or x is None for x in steps.values()))
    return meta, hashlib.sha256(raw).hexdigest()


def live_builds(old, new):
    """Sanitize declared build identities. These do not attest to an installation."""
    builds = {}
    for side, record in (("reference", old), ("candidate", new)):
        extension = record.get("extensionSHA256")
        commit = record.get("sourceCommit")
        order = record.get("installOrder")
        island = record.get("supportsDynamicIsland")
        require(isinstance(extension, str) and DIGEST.fullmatch(extension) and len(set(extension)) > 1
                and extension not in (old["executableSHA256"], new["executableSHA256"]))
        require(isinstance(commit, str) and re.fullmatch("[0-9a-f]{40}", commit) and len(set(commit)) > 1
                and (commit == REFERENCE_COMMIT) == (side == "reference"))
        require(type(order) is int and order in (1, 2) and type(island) is bool)
        builds[side] = dict(extensionSHA256=extension, sourceCommit=commit, installOrder=order,
                            supportsDynamicIsland=island)
    require(old["installOrder"] != new["installOrder"]
            and old["supportsDynamicIsland"] == new["supportsDynamicIsland"])
    return builds


def trace_digest(path):
    # Bind relative names and file contents without retaining individual trace records.
    require(path.is_dir() and not path.is_symlink())
    checksum = hashlib.sha256()
    files = 0
    for p in sorted(path.rglob("*")):
        require(not p.is_symlink() and (p.is_dir() or p.is_file()))
        if p.is_file():
            checksum.update(p.relative_to(path).as_posix().encode() + b"\0")
            with p.open("rb") as stream:
                checksum.update(hashlib.file_digest(stream, "sha256").digest())
            files += 1
    require(files)
    return checksum.hexdigest()


def read_target(path):
    # Keep any identifying TOC fields in memory only.
    trace = trace_digest(path)
    xml = subprocess.check_output(
        ["/usr/bin/xctrace", "export", "--input", path, "--toc"],
        stderr=subprocess.DEVNULL, timeout=90)
    require(len(xml) <= 16 * 1024 * 1024 and b"<!DOCTYPE" not in xml)
    toc = ET.fromstring(xml)
    require(toc.tag == "trace-toc")
    run, = toc.findall("run")
    target = run.find("info/target")
    require(target is not None and run.find("data/table") is not None)
    device, = target.findall("device")
    process, = target.findall("process")
    require(process.get("name") == "CodeRimMobile" and int(process.get("pid", "0")) > 0)
    udid = device.get("uuid") or device.get("udid") or device.get("device-id") or ""
    model, version = device.get("model", ""), device.get("os-version", "")
    require(UDID.fullmatch(udid) and model.startswith("iPhone") and version
            and device.get("platform") == "iOS" and "simulator" not in model.lower())
    return (udid.lower(), model, version), hashlib.sha256(xml).hexdigest(), trace


def metrics(sample):
    start, end, fps = (sample[k] for k in ("tapFrame", "readyFrame", "fps"))
    require(all(x is None or (type(x) is int and 0 <= x <= 10_000_000) for x in (start, end)))
    require(fps is None or (type(fps) is int and 1 <= fps <= 1000))
    require(start is None or end is None or start < end)
    launch = None if None in (start, end, fps) else (end - start) * 1000 / fps
    cpu, peak = sample["cpuSeconds"], sample["peakFootprintMiB"]
    require(all(x is None or (type(x) in (int, float) and math.isfinite(x) and 0 < x < 1e6)
                for x in (cpu, peak)))
    return dict(launchMs=launch, cpuSeconds=cpu, peakFootprintMiB=peak)


def traces(folders, records, device):
    series = [data["samples"] for data in records]
    require(all(isinstance(s, list) for s in series) and 1 <= len(series[0]) == len(series[1]) <= 99)
    names = [f"{i + 1:02}.trace" for i in range(len(series[0]))]
    seen = set()
    identity = None
    samples = []
    for folder, group in zip(folders, series):
        runs = folder / "runs"
        require(not runs.is_symlink() and set(runs.glob("*.trace")) == {runs / n for n in names})
        values = []
        for name, data in zip(names, group):
            sample = metrics(data)
            target, digest, trace = read_target(runs / name)
            require(digest not in seen and trace not in seen and (not device or target[0] == device.lower()))
            seen.update((digest, trace))
            identity = identity or target
            require(identity == target)
            values.append(dict(tocSHA256=digest, traceSHA256=trace, tapFrame=data["tapFrame"],
                               readyFrame=data["readyFrame"], fps=data["fps"], **sample))
        samples.append(values)
    # The same fixed camera rate must apply across both builds and all repetitions.
    rates = {row["fps"] for group in samples for row in group if row["fps"] is not None}
    summary = {}
    missing = []
    for key in ("launchMs", "cpuSeconds", "peakFootprintMiB"):
        # Never compute a median over a subset of the planned pairs.
        if any(row[key] is None for group in samples for row in group):
            missing.append(key)
            continue
        if key == "launchMs" and len(rates) > 1:
            continue
        a, b = [statistics.median(row[key] for row in group) for group in samples]
        summary[key] = dict(referenceMedian=a, candidateMedian=b, delta=b - a)
    result = dict(reference=samples[0], candidate=samples[1], manualMedians=summary, missingMetrics=missing)
    if len(rates) > 1:
        result["mixedFrameRates"] = sorted(rates)
    return result


def png(path):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size <= 64 * 1024 * 1024)
    with path.open("rb") as f:
        header = f.read(29)
        require(header[:16] == b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
        w, h, depth, color = struct.unpack(">IIBB", header[16:26])
        require(0 < w <= 8192 and 0 < h <= 8192 and w * h <= 16_000_000
                and depth == 8 and color in (2, 6))
        f.seek(0)
        return hashlib.file_digest(f, "sha256").hexdigest()


def images(folders, root, out):
    sources = [folder / "screens" for folder in folders]
    required = {state + ".png" for state in SCREENS}
    names = []
    for base in sources:
        require(not base.is_symlink() and base.is_dir())
        files = {p.name for p in base.iterdir() if p.name != ".DS_Store"}
        require(len(files) <= 150)
        names.append(files)
    tools = root / "Scripts/rust_migration/ui_comparison"
    spec = importlib.util.spec_from_file_location("coderim_pixels", tools / "pixels.py")
    pixels = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pixels)
    result = []
    with tempfile.TemporaryDirectory(dir=out) as scratch:
        decoder = Path(scratch) / "decode"
        flags = shlex.split(subprocess.check_output(
            ["pkg-config", "--cflags", "--libs", "libpng"], text=True, timeout=10))
        subprocess.run(["cc", "-O2", tools / "decode_rgba.c", "-o", decoder, *flags],
                       check=True, timeout=60, capture_output=True)
        # A missing or corrupt pair must not hide a difference in any other pair.
        for name in sorted(required | names[0] | names[1]):
            row = dict(screen=name if name in required else "additional")
            try:
                require(name in names[0] and name in names[1]
                        and re.fullmatch(r"[a-z0-9-]{1,64}\.png", name))
                a, b = [base / name for base in sources]
                row.update(referenceSHA256=png(a), candidateSHA256=png(b))
                left, x = pixels.decode(decoder, a, Path(scratch) / "raw")
                right, y = pixels.decode(decoder, b, Path(scratch) / "raw")
                if row["referenceSHA256"] != row["candidateSHA256"] and pixels.color_signature(a) != pixels.color_signature(b):
                    row["colorMismatch"] = True
                    # Keep a proven difference even when color metadata also changed.
                    if left == right and x == y:
                        row["blocked"] = True
                        result.append(row)
                        continue
            except (OSError, ValueError, subprocess.SubprocessError, struct.error):
                row["blocked"] = True
                result.append(row)
                continue
            row.update(referenceSize=left, candidateSize=right)
            if left == right:
                row.update(pixels.compare_rgba(left, x, y))
            else:
                row["changedPixels"] = None
            result.append(row)
    return result


def run(args, root, out):
    checks = []
    result = {"checks": checks}
    def check(name, status, detail):
        checks.append(dict(name=name, status=status, detail=detail))

    bad = (OSError, TypeError, KeyError, ValueError, OverflowError, subprocess.SubprocessError,
           ET.ParseError, struct.error, RecursionError)
    folders = (args.reference, args.candidate)
    # A valid capture can report failures even when the pair cannot be compared.
    captures = {}
    for side, folder in zip(("reference", "candidate"), folders):
        try:
            captures[side] = capture(folder)
        except bad:
            continue
    # A failed confirmation can leave the following cancellation unobservable.
    actions = [(f"{side}/{state}", record["observed"].get(state))
               for side, (record, _) in captures.items() for state in STATES]
    failed = [name for name, value in actions if value is False]
    missing = [name for name, value in actions if value is None]
    if failed:
        check("Manual actions", "FAIL", "Reported failure in " + ", ".join(failed))
    if missing:
        check("Missing actions", "BLOCKED", "Not observed in " + ", ".join(missing))
    if len(captures) != 2:
        check("iPhone inputs", "BLOCKED", "Need two valid physical captures. Manual failures are unconfirmed reports only.")
        return result
    (old, ref), (new, cand) = captures["reference"], captures["candidate"]
    identified = all(record.get("executableSHA256") is not None for record in (old, new))
    if old["protocolSHA256"] != new["protocolSHA256"] or (
            identified and old["executableSHA256"] == new["executableSHA256"]):
        # The captures cannot establish which build failed under a common protocol.
        # Keep explicit reports visible without attributing them to a verified pair.
        result["unpairedActions"] = list(checks)
        detail = "Need distinct builds with the same protocol. Manual reports are unconfirmed."
        for row in checks:
            detail += " " + row["detail"] + "."
        checks.clear()
        check("iPhone inputs", "BLOCKED", detail)
        return result
    result["captureSHA256"] = dict(reference=ref, candidate=cand)
    result["declaredProtocolSHA256"] = old["protocolSHA256"]
    if not identified:
        check("iPhone inputs", "BLOCKED", "Missing build identity. Manual failures are unconfirmed reports only.")
        return result
    result["declaredExecutableSHA256"] = dict(reference=old["executableSHA256"], candidate=new["executableSHA256"])
    try:
        result["declaredLiveActivityBuilds"] = live_builds(old, new)
    except ValueError:
        # Keep collecting failures independently. Incomplete provenance cannot
        # turn a failed interaction or a changed screen into a missing sample.
        check("Live Activity builds", "BLOCKED",
              "Check both extension hashes, source commits, installation order and device capabilities.")
    else:
        if not old["supportsDynamicIsland"]:
            check("Dynamic Island", "BLOCKED",
                  "Preserve Lock Screen evidence. Record Island states separately on a supported iPhone.")
    if not failed and not missing:
        check("Manual actions", "UNVERIFIED",
              "Review transitions, accessibility, source and both installed binaries for each build.")
    try:
        result["performance"] = traces(folders, (old, new), args.device)
    except bad:
        check("Instruments", "BLOCKED", "Check original traces, TOC format, target iPhone, samples and xctrace.")
    else:
        incomplete = result["performance"].get("missingMetrics")
        if incomplete:
            check("Missing measurements", "BLOCKED", "Incomplete samples for " + ", ".join(incomplete))
        if result["performance"].get("mixedFrameRates"):
            check("Launch timing", "BLOCKED",
                  "Mixed camera frame rates (fps). Use one fixed rate across both builds and all runs.")
        check("Instruments", "UNVERIFIED", "Check the 30-second interval and each value against the trace and video.")
    try:
        rows = result["screens"] = images(folders, root, out)
    except bad:
        check("Full PNGs", "BLOCKED", "Check required original PNG pairs, helper sources, cc, pkg-config and libpng.")
    else:
        blocked = sum(bool(row.get("blocked")) for row in rows)
        differences = sum(row["changedPixels"] != 0 for row in rows if not row.get("blocked"))
        if differences or not blocked:
            check("Full PNGs", "FAIL" if differences else "UNVERIFIED",
                  f"{differences} of {len(rows) - blocked} compared images differ. Review originals and provenance.")
        if blocked:
            check("Incomplete PNGs", "BLOCKED", f"Missing or invalid image pairs: {blocked}. See the screen records.")
    (out / "iphone-comparison.json").write_text(json.dumps(result, indent=2, allow_nan=False) + "\n")
    return result
