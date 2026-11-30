#!/usr/bin/env python3
"""Compare the released and current OpenCode notch scanners on private SQLite stores."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"
FILES = ["AgentSession", "AgentActivityMonitor", "NotchSQLiteStore", "OpenCodeActivityMonitor"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], default=platform.machine())
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-opencode-activity-") as directory:
        work = Path(directory)
        results = []
        for side in ("public", "swift", "rust"):
            folder = work / side
            folder.mkdir()
            sources = []
            for name in FILES:
                source = Path("Sources/CodeRim/Notch") / (name + ".swift")
                if side == "public":
                    target = folder / source.name
                    target.write_bytes(subprocess.check_output(["git", "show", f"{RELEASE}:{source}"], cwd=ROOT))
                else:
                    target = ROOT / source
                sources.append(target)
            binary = folder / "scan"
            flags = []
            if side == "rust":
                flags = ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include",
                         args.archive.resolve(strict=True), "-framework", "AppKit", "-framework", "Security"]
            subprocess.run(["swiftc", "-swift-version", "6", "-O", "-whole-module-optimization",
                            "-warnings-as-errors", "-target", args.arch + "-apple-macos14.0",
                            "-I", ROOT / "Sources/CSQLite", *sources, HERE / "main.swift", *flags, "-o", binary],
                           check=True, cwd=ROOT)
            results.append(subprocess.check_output([binary, folder / "한글 %25 ?#.sqlite"]))
        if results[1:] != [results[0], results[0]]:
            raise SystemExit("OpenCode notch sessions diverged from the public implementation.")
        print(f"OpenCode activity: {len(json.loads(results[0]))} SQLite snapshots matched on {args.arch} "
              f"({hashlib.sha256(results[0]).hexdigest()}).")


if __name__ == "__main__":
    main()
