#!/usr/bin/env python3
"""Build an isolated Worker and execute the legacy and Rust contract suites offline."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
RUST = HERE.parent.parent
LEGACY = RUST.parent / "MobileRelay"
TARGET = "wasm32-unknown-unknown"


def run(*cmd, cwd=RUST, **options):
    return subprocess.run(cmd, check=True, text=True, cwd=cwd, **options)


def build(destination):
    run("cargo", "build", "--locked", "-p", "coderim-relay", "--target", TARGET, "--release")
    manifest = run("cargo", "metadata", "--format-version=1", "--locked", "--no-deps", capture_output=True)
    root = Path(json.loads(manifest.stdout)["target_directory"])
    (destination / "src").mkdir(parents=True)
    for script in (HERE / "worker").glob("*.mjs"):
        shutil.copyfile(script, destination / "src" / script.name)
    shutil.copyfile(HERE / "wrangler.toml", destination / "wrangler.toml")
    wasm = destination / "src" / "relay.wasm"
    shutil.copyfile(root / TARGET / "release" / "coderim_relay.wasm", wasm)
    run(sys.executable, "-B", RUST / "dependencies.py", "--bundle", "Relay", "--output", destination / "THIRD-PARTY-NOTICES.txt")
    files = sorted(p for p in destination.rglob("*") if p.is_file())
    checksums = "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.relative_to(destination).as_posix()}\n" for p in files)
    (destination / "SHA256SUMS").write_text(checksums, encoding="utf-8")
    for script in (destination / "src").glob("*.mjs"):
        run("node", "--check", script)
    print(f"Rust Worker WASM {wasm.stat().st_size} bytes ({len(gzip.compress(wasm.read_bytes()))} gzipped)", flush=True)
    return root


def stage_tests(candidate, dest):
    package = dest / "candidate"
    shutil.copytree(candidate / "src", package)
    shutil.copyfile(HERE / "test/host/module.mjs", package / "module.mjs")
    src = dest / "src"
    shutil.copytree(candidate / "src", src)
    (src / "store.mjs").rename(src / "worker-store.mjs")
    for file in (HERE / "test" / "host").glob("*.mjs"):
        shutil.copyfile(file, src / file.name)
    shutil.copyfile(LEGACY / "src" / "node-sql.mjs", src / "node-sql.mjs")
    for file in (LEGACY / "test").glob("*.test.mjs"):
        target = dest / "test" / file.name
        target.parent.mkdir(exist_ok=True)
        shutil.copyfile(file, target)
        if file.read_bytes() != target.read_bytes():
            raise SystemExit(f"Legacy test copy changed {file.name}")


def suite(label, folder, env=None):
    files = sorted(folder.glob("*.test.mjs"))
    if not files:
        raise SystemExit(f"Missing suite {label}")
    result = subprocess.run(["node", "--test", "--test-reporter=spec", *files], cwd=folder.parent,
                            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, timeout=180)
    report = re.sub(r"\x1b\[[0-9;]*m", "", result.stdout)
    count = re.search(r"\btests (\d+)", report)
    if (result.returncode or not count or int(count[1]) < 1
            or not re.search(r"\bpass " + count[1] + r"\b", report)):
        print(report)
        raise SystemExit(f"Failed {label}")
    print(f"{label} {count[1]} passed", flush=True)
    return int(count[1])


def verify(candidate, scratch, target, core):
    sys.path.insert(0, str(RUST / "apple"))
    from phone_signing import validate_relay
    topic = validate_relay(candidate / "wrangler.toml")
    stage_tests(candidate, scratch)
    before = suite("Existing v1 relay", LEGACY / "test")
    after = suite("Rust Wasm against unchanged v1 tests", scratch / "test")
    if before != after:
        raise SystemExit("Legacy suite count mismatch")

    run("cargo", "build", "--locked", "-p", "coderim-mobile", "--example", "contract")
    run("cargo", "build", "--locked", "-p", "coderim-relay", "--example", "relay_matrix")
    examples = target / "debug" / "examples"
    suffix = ".exe" if os.name == "nt" else ""
    clients = HERE / "test" / "clients"
    env = {**os.environ, "TZ": "UTC", "RELAY_V1": (LEGACY / "src").as_uri(),
           "PREVIEW_TOPIC": topic, "RELAY_BASELINE": str(RUST / "compat" / "baseline"), "RELAY_CLIENTS": str(clients),
           "MOBILE_CONTRACT": str(examples / ("contract" + suffix)), "MOBILE_MATRIX": str(examples / ("relay_matrix" + suffix))}
    for name in ("LEGACY_WINDOWS", "LEGACY_APPLE"):
        env.pop(name, None)
    label = "captured v1 clients"
    if core:
        sys.path.insert(0, str(clients))
        import native
        for profile, op, actual in native.build(scratch / "clients", core, env):
            expected = json.loads((clients / f"{profile}-{op}.json").read_text())
            if expected != actual:
                raise SystemExit(f"{profile} v1 {op} projection mismatch")
        label = "rebuilt Swift and .NET v1 clients"
    extra = scratch / "extra"
    extra.mkdir()
    for file in (HERE / "test").glob("*.mjs"):
        shutil.copyfile(file, extra / file.name)
    suite("Protocol matrix and rollback with " + label, extra, env)


def main():
    os.environ["CARGO_NET_OFFLINE"] = "true"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="Fresh directory for a verified Worker package")
    parser.add_argument("--windows-core", type=Path, help="Also rebuild native Swift and C# clients against this .NET 10 CodeRim.Core directory")
    args = parser.parse_args()
    if args.output and args.output.exists():
        parser.error("Output directory must not exist")
    with tempfile.TemporaryDirectory(prefix="coderim-wasm-") as folder:
        temp = Path(folder)
        candidate = temp / "worker"
        target = build(candidate)
        verify(candidate, temp / "tests", target, args.windows_core)
        if args.output:
            shutil.copytree(candidate, args.output)
            print("Verified isolated package", args.output)


if __name__ == "__main__":
    main()
