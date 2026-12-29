#!/usr/bin/env python3
"""Build and test the Rust workspace using its repository-pinned toolchain."""
from pathlib import Path
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1] / "rust"
DATA_PACKAGES = ("coderim-migration", "coderim-storage")


def verify_counts(output):
    rows = [line for line in output.splitlines() if line.startswith("test result: ")]
    total = 0
    for row in rows:
        count = re.match(r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored;", row)
        if count is None or re.search(r"\b[1-9]\d* (?:filtered out|measured)\b", row):
            raise ValueError("Rust tests failed, were ignored or were filtered")
        total += int(count.group(1))
    if total == 0:
        raise ValueError("No Rust tests ran")
    return total


def verify_dependencies(packages):
    for package in packages:
        name = package["name"]
        deps = {d["name"] for d in package["dependencies"] if d["kind"] != "dev"}
        if name == "coderim-domain":
            extra = deps - {"jiff", "serde", "thiserror"}
            if extra:
                raise ValueError(f"Domain must stay independent of IO: {extra}")
        if name.startswith("coderim-") and name not in {"coderim-desktop", "coderim-update-worker"}:
            if deps & {"coderim-macos", "coderim-windows"}:
                raise ValueError(f"Unexpected native shell dependency in {name}")
        if name == "coderim-cli":
            for dep in deps:
                if dep.startswith("coderim-") and dep != "coderim-contracts":
                    raise ValueError(f"Snapshot CLI must not depend on {dep}")


def test_scope(part):
    # Keep the two PR jobs complementary as new crates join the workspace.
    if part == "data":
        return [arg for package in DATA_PACKAGES for arg in ("-p", package)]
    options = ["--workspace"]
    if part == "app":
        for package in DATA_PACKAGES:
            options.extend(["--exclude", package])
    return options


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pr", nargs="?", const="all", choices=["all", "app", "data"],
                        help="Check a debug build, or run one of the complementary app and data jobs.")
    args = parser.parse_args()

    def run(*args, **kwargs):
        print("+ cargo", *args, flush=True)
        return subprocess.run(["cargo", *args], cwd=ROOT, check=True, text=True, **kwargs)

    data = json.loads(run("metadata", "--locked", "--format-version=1", "--no-deps",
                          stdout=subprocess.PIPE).stdout)
    # The smaller data build leaves room to check every target with Clippy
    # while the other runner compiles the desktop and CLI.
    if args.pr != "app":
        verify_dependencies(data["packages"])
        run("fmt", "--all", "--", "--check")
        subprocess.run([sys.executable, "-B", ROOT / "dependencies.py"], check=True)
        run("clippy", "--locked", "--workspace", "--all-features", "--all-targets", "--", "-D", "warnings")
    with subprocess.Popen(["cargo", "test", "--locked", *test_scope(args.pr), "--all-features", "--no-fail-fast"],
                          cwd=ROOT, stdout=subprocess.PIPE, text=True, encoding="utf-8") as tests:
        results = []
        for line in tests.stdout:
            sys.stdout.write(line)
            if line.startswith("test result: "):
                results.append(line)
        if tests.wait() != 0:
            raise SystemExit("Rust tests failed or were interrupted")
    print("Verified Rust tests:", verify_counts("".join(results)))
    if args.pr == "data":
        return
    profile = "debug" if args.pr else "release"
    run("build", "--locked", "--workspace", *([] if args.pr else ["--release"]))
    # CI sets the native target explicitly to reuse these artifacts when
    # building the collector and packages with --target on Windows.
    out = Path(data["target_directory"]) / os.environ.get("CARGO_BUILD_TARGET", "") / profile
    cli = out / ("coderim-preview.exe" if sys.platform == "win32" else "coderim-preview")
    if args.pr:
        print("PR checks: native workspace tests, debug binaries and CLI contracts", flush=True)
    if not args.pr and sys.platform in ("darwin", "win32"):
        app = out / ("coderim-desktop.exe" if sys.platform == "win32" else "coderim-desktop")
        subprocess.run([app, "--self-test"], check=True, timeout=600 if sys.platform == "darwin" else 120)
        subprocess.run([sys.executable, "-B", ROOT / "compat/catalog.py", app], check=True)
    if not args.pr and sys.platform == "darwin":
        with tempfile.TemporaryDirectory(prefix="coderim-layout-") as temp:
            subprocess.run([app, "--self-test-layout", Path(temp) / "layout"], check=True, timeout=180)
    if sys.platform == "darwin":
        subprocess.run([sys.executable, "-B", ROOT.parent / "Tests/Scripts/companion_cli_tests.py",
                        cli], check=True)
        subprocess.run([sys.executable, "-B", ROOT / "compat/baseline/macos/verify.py",
                        "--cli", cli], check=True)
    subprocess.run([sys.executable, "-B", ROOT / "compat/baseline/windows/check.py",
                    cli, "--profile", "windows"], check=True)
    subprocess.run([sys.executable, "-B", ROOT.parent / "Windows/tests/cli_regression_tests.py",
                    cli, "--profile", "windows"], check=True)
    if not args.pr:
        subprocess.run([sys.executable, "-B", ROOT / "compat/desktop.py", out], check=True)


if __name__ == "__main__":
    main()
