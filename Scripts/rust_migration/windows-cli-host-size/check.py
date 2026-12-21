#!/usr/bin/env python3
"""Compare the two private .NET host bundles through one unchanged public Rust CLI."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from windows_cli_fixture import private_fixture

REPO = Path(__file__).resolve().parents[3]
SIGNATURE = bytes.fromhex("8b1202b96a612038727b930214d7a03213f5b9e6efae3318ee3b2dce24b36aae")
UPDATER_LIBRARY = "BouncyCastle.Cryptography.dll"


def bundle_entries(path):
    # .NET 6+ apphosts store a pointer to their bundle manifest before this signature.
    data = path.read_bytes()
    marker = data.index(SIGNATURE)
    position, = struct.unpack_from("<Q", data, marker - 8)
    stream = io.BytesIO(data)
    stream.seek(position)

    def read(format):
        return struct.unpack(format, stream.read(struct.calcsize(format)))

    def string():
        length = 0
        for shift in range(0, 35, 7):
            byte, = read("B")
            length |= (byte & 127) << shift
            if byte < 128:
                return stream.read(length).decode("utf-8")
        raise ValueError("Invalid .NET bundle string length")

    major, _, count = read("<III")
    if major != 6 or not 0 < count < 4096:
        raise ValueError(f"Unsupported .NET bundle manifest {major}, count {count}")
    string()  # Bundle ID
    read("<qqqqQ")  # deps.json and runtimeconfig.json offsets, sizes and flags
    files = {}
    for _ in range(count):
        offset, size, compressed, kind = read("<qqqB")
        name = string()
        if name in files or min(offset, size, compressed) < 0 or offset + (compressed or size) > position:
            raise ValueError("Invalid .NET bundle entry")
        # The updater dependency must be a nonempty managed assembly, even in
        # a bundle that stores an entry in compressed form.
        if name == UPDATER_LIBRARY and (kind != 1 or size == 0):
            raise ValueError("Invalid updater assembly entry")
        files[name] = compressed or size
    return files


def compare(public, full, companion, temp, pairs):
    suffix = public.suffix
    bins = {}
    for label, source in (("full", full), ("companion", companion)):
        target = temp / label
        target.mkdir()
        bins[label] = target / ("CodeRimCLI" + suffix)
        shutil.copy2(public, bins[label])
        shutil.copy2(source, target / ("CodeRimCLIHost" + suffix))
        # Native build input is an external sidecar when required by the managed reader.
        for bridge in source.parent.glob("*coderim_accounting_bridge.*"):
            shutil.copy2(bridge, target / bridge.name)

    snapshot = temp / "typed-extension.json"
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05-00:00",
                                    "providers": [], "SchemaVersion": 33}), encoding="utf-8")
    cases = {"snapshot": (["usage", "--snapshot", str(snapshot), "--format", "json"], b""),
             "hook": (["claude-status"], b'{"rate_limits":{"five_hour":{"used_percentage":53}}}')}
    # Compare against the public command contract too. Both host variants share
    # the same public executable, so a common output regression can match itself.
    snapshot_json = json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05+00:00",
                                "command": "usage", "period": "today", "providers": []}, indent=2)
    outputs = {"snapshot": snapshot_json, "hook": "5 hours 53%"}
    result = {}
    for name, (args, stdin) in cases.items():
        expected = (outputs[name].replace("\n", os.linesep) + os.linesep).encode("utf-8")
        for cache in ("fresh", "reused"):
            samples = {"full": [], "companion": []}
            for index in range(pairs):
                for label in (("full", "companion") if index % 2 == 0 else ("companion", "full")):
                    cache_dir = temp / "extract" / label / (f"{name}-{index}" if cache == "fresh" else "warm")
                    env = dict(os.environ, CODERIM_DATA_DIR=str(temp / "owned"),
                               DOTNET_BUNDLE_EXTRACT_BASE_DIR=str(cache_dir))
                    start = time.perf_counter_ns()
                    run = subprocess.run([bins[label], *args], input=stdin, capture_output=True, env=env, timeout=30)
                    elapsed = (time.perf_counter_ns() - start) / 1_000_000
                    if run.returncode or run.stderr or run.stdout != expected:
                        raise RuntimeError(f"{label} {name} output changed (exit {run.returncode})")
                    samples[label].append(elapsed)
                    if cache == "fresh" and cache_dir.exists():
                        shutil.rmtree(cache_dir)
            result[f"{name}-{cache}"] = {"samplesMs": samples, "outputSha256": hashlib.sha256(expected).hexdigest(),
                                         "medianMs": {label: statistics.median(v) for label, v in samples.items()}}
    # Test the installed host directly after timing so these calls cannot warm a sample.
    # The private stdin route must reject other commands and non-snapshot options
    # before the general CLI parser can act on them.
    host = bins["companion"].with_name("CodeRimCLIHost" + suffix)
    env = dict(os.environ, CODERIM_DATA_DIR=str(temp / "owned"),
               DOTNET_BUNDLE_EXTRACT_BASE_DIR=str(temp / "extract" / "companion" / "warm"))
    payload = snapshot.read_bytes()
    blocked = {"command": ["path"], "first option": ["usage", "--help"],
               "later option": ["limits", "--format", "json", "--snapshot", str(snapshot)]}
    for case, args in blocked.items():
        check = subprocess.run([host, "--coderim-snapshot-stdin", *args], input=payload,
                               env=env, capture_output=True, timeout=30)
        if check.returncode != 1 or check.stdout or check.stderr:
            raise RuntimeError(f"Private snapshot host did not silently reject the blocked {case}")
    return result


def observe_first_use(temp, full, output_sha):
    """Compare two identical published hosts after all public CLI timings have finished."""
    previous = temp / "full" / full.name
    bridge = "coderim_accounting_bridge.dll"
    digests = {}

    def digest(directory, name):
        value = hashlib.sha256()
        with (directory / name).open("rb") as source:
            for block in iter(lambda: source.read(1024 * 1024), b""):
                value.update(block)
        return value.hexdigest()

    for name in (full.name, bridge):
        if (previous.parent / name).samefile(full.parent / name):
            raise RuntimeError("The timing controls must use separate files")
        digests[name] = digest(previous.parent, name)
        if digest(full.parent, name) != digests[name]:
            raise RuntimeError("The timing controls must use identical host and bridge bytes")

    payload = (temp / "typed-extension.json").read_bytes()
    env = dict(os.environ, CODERIM_DATA_DIR=str(temp / "owned"),
               DOTNET_BUNDLE_EXTRACT_BASE_DIR=str(temp / "extract" / "full" / "warm"))
    samples = []
    # The original publish directory has only been read. The copy has run in compare().
    # Popen return is a parent-side observation, not a runtime initialization event.
    for host in (previous, full, full, previous):
        command = [host, "--coderim-snapshot-stdin", "usage", "--period", "today", "--format", "json"]
        start = time.perf_counter_ns()
        with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=env) as process:
            returned = time.perf_counter_ns()
            try:
                stdout, stderr = process.communicate(payload, timeout=30)
            except subprocess.TimeoutExpired:
                process.kill()
                process.communicate()
                raise
            end = time.perf_counter_ns()
        if process.returncode or stderr or hashlib.sha256(stdout).hexdigest() != output_sha:
            raise RuntimeError(f"Direct host snapshot output changed (exit {process.returncode})")
        samples.append({"directory": host.parent.name, "popenMs": (returned - start) / 1_000_000,
                        "communicateMs": (end - returned) / 1_000_000})
    return {"files": digests, "inputSha256": hashlib.sha256(payload).hexdigest(), "outputSha256": output_sha,
            "sharedExtractionDirectory": True, "samples": samples}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--public", required=True, type=Path)
    p.add_argument("--companion-host", required=True, type=Path)
    p.add_argument("--full-host", type=Path)
    p.add_argument("--rid")
    p.add_argument("--library", type=Path)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--pairs", type=int, default=15)
    args = p.parse_args()
    if args.pairs < 1:
        p.error("--pairs must be positive")
    with private_fixture("coderim-host-size-") as temp:
        full = args.full_host
        if full is None:
            if not args.rid or not args.library:
                p.error("--rid and --library are required to publish the reference host")
            output = temp / "reference"
            subprocess.run(["dotnet", "publish", str(REPO / "Windows/src/CodeRim.CLI/CodeRim.CLI.csproj"),
                            "-c", "Release", "-r", args.rid, "--self-contained", "true", "--artifacts-path",
                            str(temp / "build"), "-o", str(output), "-p:DebugType=None", "-p:DebugSymbols=false",
                            "-p:CodeRimInstalledCliHost=true", "-p:CodeRimCliPackageDependencies=Full",
                            "-p:CodeRimRustAccounting=true", f"-p:CodeRimRustAccountingLibrary={args.library.resolve()}"],
                           check=True, timeout=240)
            full = output / "CodeRimCLIHost.exe"
        before, after = bundle_entries(full), bundle_entries(args.companion_host)
        if before.keys() - after.keys() != {UPDATER_LIBRARY} or after.keys() - before.keys():
            raise RuntimeError("The companion must remove only the updater assembly")
        if full.stat().st_size - args.companion_host.stat().st_size < before[UPDATER_LIBRARY]:
            raise RuntimeError("The host size reduction did not cover the updater assembly")
        consumers = {}
        if args.rid:
            for name in ("CodeRim.exe", "CodeRim.UpdateWorker.exe"):
                consumers[name] = bundle_entries(args.public.parent / name)[UPDATER_LIBRARY]
        receipt = {"architecture": platform.machine(), "fullHostBytes": full.stat().st_size,
                   "companionHostBytes": args.companion_host.stat().st_size, "removedAssembly": UPDATER_LIBRARY,
                   "removedBytes": before[UPDATER_LIBRARY], "retainedUpdaterAssemblyBytes": consumers,
                   "publicCliSha256": hashlib.sha256(args.public.read_bytes()).hexdigest(),
                   "wallClock": compare(args.public, full, args.companion_host, temp, args.pairs)}
        try:
            if args.full_host is None and os.name == "nt":
                receipt["firstUse"] = observe_first_use(temp, full, receipt["wallClock"]["snapshot-reused"]["outputSha256"])
        finally:
            args.output.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
