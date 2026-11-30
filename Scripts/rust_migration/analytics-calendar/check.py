#!/usr/bin/env python3
"""Compare complete calendar interval bit patterns across public and Rust product sources."""
import argparse
import hashlib
from pathlib import Path
import platform
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"
MODEL = Path("Sources/CodeRim/Domain/AnalyticsModels.swift")


def compile_driver(folder, arch, archive, revision=None):
    folder.mkdir(exist_ok=True)
    source = subprocess.check_output(["git", "show", f"{revision}:{MODEL}"], text=True,
                                     cwd=ROOT) if revision else (ROOT / MODEL).read_text()
    # Type declarations below the range enum belong to the real SQLite integration driver.
    source = source[:source.index("struct ModelUsageSummary:")].replace("import CodeRimUsageCore", "")
    models = folder / "AnalyticsRange.swift"
    models.write_text(source)
    binary = folder / "calendar"
    flags = ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include",
             archive, "-lsqlite3", "-framework", "CoreGraphics"] if archive else []
    subprocess.run(["swiftc", "-O", "-whole-module-optimization", "-warnings-as-errors",
                    "-target", arch + "-apple-macosx14.0", models, HERE / "main.swift",
                    *flags, "-o", binary], check=True)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", default=platform.machine(), choices=["arm64","x86_64"])
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-calendar-") as folder:
        temp = Path(folder)
        public = compile_driver(temp / "public", args.arch, None, RELEASE)
        candidate = compile_driver(temp / "candidate", args.arch, args.archive.resolve())
        left = subprocess.run([public], check=True, capture_output=True)
        right = subprocess.run([candidate], check=True, capture_output=True)
        if left.stdout != right.stdout or left.stderr != right.stderr:
            raise ValueError("Calendar interval boundaries differ for " + args.arch)
        print(args.arch, right.stderr.decode().strip(), hashlib.sha256(right.stdout).hexdigest())


if __name__ == "__main__":
    main()
