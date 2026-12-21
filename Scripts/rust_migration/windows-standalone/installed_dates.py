#!/usr/bin/env python3
"""Replay one owned-writer snapshot through the currently installed public CLI."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import stat
import statistics
import subprocess
import tempfile
import time

from large_history import with_history

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--cli", type=Path, required=True)
p.add_argument("--writer-snapshot", type=Path, required=True)
p.add_argument("--output", type=Path, required=True)
p.add_argument("--published", type=Path)
p.add_argument("--source-runtime-10-0-12", action="store_true",
               help="compare a local v2.1.41 source build on .NET 10.0.12; the shipped MSI uses 10.0.15")
args = p.parse_args()
source = args.writer_snapshot.read_text(encoding="utf-8-sig")
quota = json.loads(source)
stamp = quota["generatedAt"]
reading = quota["providers"][0]["limits"]
midpoint = float.fromhex("0x1.6500000000000p-13")
percentages = [midpoint, 0.05, math.nextafter(0.05, 0.0), math.nextafter(99.95, math.inf),
               0.0, 100.0, 999999999999999.5, 1e21]
reading["windows"] = [
    dict(reading["windows"][0], id=f"quota-{index}", name=f"Quota fixture {index}", usedPercent=value)
    for index, value in enumerate(percentages)
]
reading["costUsage"] = {
    "currency": "USD", "historyDays": 30, "historyLabel": "fixture-credit", "allowCredits": True,
    "entries": [{"date": "2024-02-29", "cost": -1.25}, {"date": "2000-01-01", "estimatedCost": midpoint}],
}
# Exercise a complete row and escaping in the existing installed-MSI comparison.
escaped_row = {
    "date": "2024-02-29", "model": "한글/🧪\\model\t\"<&>\u007f\ne\u0301",
    "inputTokens": 11, "outputTokens": 22, "reasoningTokens": 33, "requests": 44,
    "cost": 1.25, "estimatedCost": 0.75,
}
reading["costUsage"]["entries"].append(escaped_row)
quota_source = json.dumps(quota, ensure_ascii=False)

# Some .NET 10 builds print these powers like the adjacent value toward zero.
# Include that neighbour in every row so correcting the wrong field fails the probe.
boundary_snapshot = json.loads(quota_source)
boundary_snapshot["providers"] = boundary_snapshot["providers"][:1]
boundary_reading = boundary_snapshot["providers"][0]["limits"]
boundary_reading["windows"] = [
    dict(reading["windows"][0], id=f"boundary-{i}", usedPercent=x)
    for i, x in enumerate((2.0**-25, 2.0**-958))
]
signed_boundaries = [2.0**-25, -2.0**-25, 2.0**-958, -2.0**-958]
boundary_reading["costUsage"]["entries"] = [
    {"date": "2024-02-29", "cost": x, "estimatedCost": math.nextafter(x, 0.0)}
    for x in signed_boundaries
]


def corrected_release_bytes(released):
    corrected = released
    for field in (b"cost", b"usedPercent"):
        for old, new in [(b"2.980232238769531E-08", b"2.9802322387695312E-08"),
                         (b"4.104536801298376E-289", b"4.1045368012983762E-289")]:
            for sign in (b"", b"-"):
                prefix = b'"' + field + b'": ' + sign
                corrected = corrected.replace(prefix + old, prefix + new)
    return corrected


sparse = json.loads(quota_source)
sparse_reading = sparse["providers"][0]["limits"]
for key in ("updatedAt", "costUsage", "plan", "message", "state"):
    sparse_reading.pop(key, None)
sparse_reading["windows"] = [{"id": "installed-fixture", "name": "Installed fixture"}]
extended = json.loads(quota_source)
extended_limits = extended["providers"][0]["limits"]
for node in (extended["providers"][0], extended_limits, extended_limits["windows"][0],
             extended_limits["costUsage"]["entries"][0]):
    node["futureMetadata"] = {"notes": ["SYNTHETIC_PRIVATE", 1]}

def observe_hosts(cli, candidate, inputs, report):
    # check_public_msi.ps1 verified the installed payload against the build.
    # Do not open the managed executable here until the original timings finish.
    if not cli.is_absolute() or cli.name != "CodeRimCLI.exe":
        raise RuntimeError("Expected the absolute path to the installed CodeRim CLI")
    host = cli.with_name("CodeRimCLIHost.exe")

    def identity(path):
        info = path.lstat()
        if (not stat.S_ISREG(info.st_mode) or path.resolve(strict=True) != path
                or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            raise RuntimeError(f"Unexpected installed executable: {path.name}")
        return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns

    def fingerprints():
        hashes = {}
        for role, path in (("cli", cli), ("host", host)):
            identity(path)
            digest = hashlib.sha256()
            with path.open("rb") as stream:
                for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                    digest.update(chunk)
            hashes[role] = digest.hexdigest()
        return hashes

    initial = (identity(cli), identity(host))
    if cli.samefile(host):
        raise RuntimeError("Installed CLI and host must be distinct files")
    report["beforeSha256"] = fingerprints()
    if report["beforeSha256"]["cli"] != candidate["executableSha256"]:
        raise RuntimeError("Installed CLI changed after the original comparison")

    names = ("typedExtension", "calendarFloorText")
    with tempfile.TemporaryDirectory(prefix="coderim-host-observation-") as directory:
        snapshot = Path(directory) / "input.json"
        # Each input goes first twice. Each role leads once in each input position.
        for index in range(4):
            for position, name in enumerate(names if index % 2 == 0 else reversed(names)):
                payload, fmt = inputs[name]
                expected = candidate["cases"][name]
                if hashlib.sha256(payload).hexdigest() != expected["inputSha256"]:
                    raise RuntimeError(f"Installed {name} observation input changed")
                snapshot.write_bytes(payload)
                order = ["cli", "host"] if (index // 2 + position) % 2 == 0 else ["host", "cli"]
                pair = {"round": index + 1, "case": name, "format": fmt,
                        "inputSha256": expected["inputSha256"], "order": order}
                report["pairs"].append(pair)
                for role in order:
                    if (identity(cli), identity(host)) != initial:
                        raise RuntimeError("Installed executables changed during observation")
                    if role == "cli":
                        cmd = [cli, "usage", "--snapshot", snapshot, "--format", fmt]
                        feed = {"stdin": subprocess.DEVNULL}
                    else:
                        cmd = [host, "--coderim-snapshot-stdin", "usage", "--period", "today", "--format", fmt]
                        feed = {"input": payload}
                    start = time.perf_counter_ns()
                    process = subprocess.run(cmd, **feed, capture_output=True, timeout=30)
                    elapsed = (time.perf_counter_ns() - start) / 1_000_000
                    pair[role] = {"elapsedMs": elapsed, "exitCode": process.returncode,
                                  "outputSha256": hashlib.sha256(process.stdout).hexdigest(),
                                  "stderrSha256": hashlib.sha256(process.stderr).hexdigest()}
                    if role == "cli" and snapshot.read_bytes() != payload:
                        raise RuntimeError(f"Installed {name} snapshot changed during observation")
                    for key in ("exitCode", "outputSha256", "stderrSha256"):
                        if pair[role][key] != expected[key]:
                            raise RuntimeError(f"Installed {name} {role} observation differs: {key}")
    report["afterSha256"] = fingerprints()
    if report["afterSha256"] != report["beforeSha256"] or (identity(cli), identity(host)) != initial:
        raise RuntimeError("Installed executables changed during observation")
    report["completed"] = True


observed_inputs = {}
source_runtime = ".NET 10.0.12 source" if args.source_runtime_10_0_12 else "shipped MSI (.NET 10.0.15)"
proof = {"reference": source_runtime, "executableSha256": hashlib.sha256(args.cli.read_bytes()).hexdigest(), "cases": {}}
with tempfile.TemporaryDirectory(prefix="coderim-installed-dates-") as directory:
    path = Path(directory) / "input.json"
    for name, contents, output_format in [
            ("writer", source, "json"),
            ("utcEpoch", source.replace(stamp, "1970-01-01T00:00:00Z"), "json"),
            ("utcFraction", source.replace(stamp, "2023-06-15T09:20:10.1234567891234567Z"), "json"),
            ("localWallClock", source.replace(stamp, "2023-06-15T09:20:10"), "json"),
            ("localDateOnly", source.replace(stamp, "2024-02-29"), "json"),
            ("localMinute", source.replace(stamp, "2024-11-03T01:30"), "json"),
            ("localFraction", source.replace(stamp, "2024-03-10T02:30:00.1234567891234567"), "json"),
            ("negativeZeroOffset", source.replace(stamp, "2026-01-02T03:04:05-00:00"), "json"),
            ("shortOffset", source.replace(stamp, "2024-11-03T01:30-04"), "json"),
            ("offsetFraction", source.replace(stamp, "2023-06-15T09:20:10.1234567891234567+05:45"), "json"),
            ("calendarFloorText", source.replace(stamp, "0001-01-01T00:00:00.0000001-00"), "text"),
            ("calendarCeilingText", source.replace(stamp, "9999-12-31T09:59:59.9999999-14"), "text"),
            ("punctuatedExtension", json.dumps(dict(json.loads(source), **{"fixture-extension": True})), "json"),
            ("typedExtension", json.dumps(dict(json.loads(source), SchemaVersion=33)), "json"),
            ("nestedFields", json.dumps(extended, ensure_ascii=False), "json"),
            ("sparseRecords", json.dumps(sparse, ensure_ascii=False), "json"),
            ("rootExtension", json.dumps(dict(json.loads(source), futureProperty=["fixture", 1]), ensure_ascii=False), "json"),
            ("creditHistory", quota_source, "json"),
            ("fullCreditHistory", json.dumps(with_history(quota, 10000), ensure_ascii=False), "json"),
            ("quotaText", quota_source, "text"),
            ("exactBoundaries", json.dumps(boundary_snapshot, ensure_ascii=False), "json"),
    ]:
        payload = contents.encode("utf-8")
        path.write_bytes(payload)
        samples = []
        digests = set()
        for _ in range(7):
            start = time.perf_counter_ns()
            process = subprocess.run([args.cli, "usage", "--snapshot", path, "--format", output_format],
                                     stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            samples.append((time.perf_counter_ns() - start) / 1_000_000)
            if process.returncode or process.stderr:
                raise RuntimeError(f"Installed {name} CLI failed: {process.returncode}, {process.stderr[:200]!r}")
            if output_format == "json":
                providers = json.loads(process.stdout)["providers"]
                assert providers
                if name == "nestedFields":
                    assert b"SYNTHETIC_PRIVATE" not in process.stdout
                if name == "fullCreditHistory":
                    items = providers[0]["limits"]["costUsage"]["entries"]
                    assert len(items) == 10000 and items[-1]["inputTokens"] == 9999
                if name == "creditHistory":
                    history = providers[0]["limits"]["costUsage"]
                    assert history["historyLabel"] == "fixture-credit"
                    assert history["entries"][-1] == escaped_row
            elif name == "quotaText":
                assert all(f"Quota fixture {index}:".encode() in process.stdout for index in range(len(percentages)))
            elif not process.stdout.startswith(b"CodeRim "):
                raise AssertionError(f"{name} did not render its date")
            if name == "exactBoundaries":
                limits = providers[0]["limits"]
                costs = limits["costUsage"]["entries"]
                neighbors = [math.nextafter(x, 0.0) for x in signed_boundaries]
                amounts = [row["cost"] for row in costs]
                estimates = [row["estimatedCost"] for row in costs]
                quota_values = [window["usedPercent"] for window in limits["windows"]]
                legacy_source = args.source_runtime_10_0_12 and not args.published
                assert amounts == (neighbors if legacy_source else signed_boundaries), amounts
                assert estimates == neighbors, estimates
                assert quota_values == amounts[::2], quota_values
                observed_values = {field: [value.hex() for value in values] for field, values in
                                   (("cost", amounts), ("estimatedCost", estimates), ("usedPercent", quota_values))}
                if not args.published:
                    expected_bytes = corrected_release_bytes(process.stdout) if legacy_source else process.stdout
                    expected_digest = hashlib.sha256(expected_bytes).hexdigest()
            digests.add(hashlib.sha256(process.stdout).hexdigest())
        assert len(digests) == 1
        proof["cases"][name] = {"inputSha256": hashlib.sha256(payload).hexdigest(), "outputSha256": digests.pop(),
                                "samplesMs": samples, "medianMs": statistics.median(samples),
                                "exitCode": process.returncode, "stderrSha256": hashlib.sha256(process.stderr).hexdigest()}

        if name in ("typedExtension", "calendarFloorText"):
            observed_inputs[name] = payload, output_format
        if name == "exactBoundaries":
            proof["cases"][name]["observedHexValues"] = observed_values
            if not args.published:
                proof["cases"][name]["correctedOutputSha256"] = expected_digest

if args.published:
    published = json.loads(args.published.read_text(encoding="utf-8"))
    assert published["reference"] == source_runtime, "Reference runtime differs between phases"
    for name, result in proof["cases"].items():
        for key in ("inputSha256", "outputSha256", "exitCode", "stderrSha256"):
            expected_key = "correctedOutputSha256" if args.source_runtime_10_0_12 and name == "exactBoundaries" and key == "outputSha256" else key
            assert result[key] == published["cases"][name][expected_key], f"{name} {key} differs from the installed public MSI"
    proof = {"comparison": "Seven fresh CLI processes per input in separate installed MSI phases.",
             "published": published, "candidate": proof}

try:
    if args.published and not args.source_runtime_10_0_12:
        proof["hostDiagnostics"] = {"completed": False, "phase": "afterInstalledComparison", "pairs": []}
        observe_hosts(args.cli, proof["candidate"], observed_inputs, proof["hostDiagnostics"])
finally:
    # Keep the full installed comparison and partial observations on diagnostic failure.
    args.output.write_text(json.dumps(proof, indent=2) + "\n", encoding="utf-8")
