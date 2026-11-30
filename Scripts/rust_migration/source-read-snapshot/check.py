#!/usr/bin/env python3
"""Compile the shipping APFS capture with a private temporary root for descriptor-pressure testing."""
import argparse
from pathlib import Path
import platform
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCE = "Sources/CodeRim/Sources/SourceReadSnapshot.swift"
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", default=platform.machine(), choices=["arm64", "x86_64"])
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-clone-check-") as temp:
        for version in ("public", "candidate"):
            work = Path(temp) / version
            work.mkdir()
            root = work / "isolated"
            root.mkdir(mode=0o700)
            source = ((ROOT / SOURCE).read_text() if version == "candidate" else
                      subprocess.check_output(["git", "show", RELEASE + ":" + SOURCE], cwd=ROOT, text=True))
            # Darwin Foundation may ignore TMPDIR. Only replace the temporary directory provider.
            marker = "FileManager.default.temporaryDirectory"
            if marker not in source:
                raise RuntimeError("Review the current temporary directory acquisition before testing.")
            isolated = 'URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)'
            product = work / "SourceReadSnapshot.swift"
            product.write_text(source.replace(marker, isolated))
            flags = [] if version == "public" else [
                "-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", args.archive.resolve(strict=True)
            ]
            binary = work / "probe"
            subprocess.run(["swiftc", "-target", args.arch + "-apple-macos14.0", "-swift-version", "6",
                            "-warnings-as-errors", "-O", "-whole-module-optimization", product, HERE / "main.swift",
                            *flags, "-o", binary], check=True)
            subprocess.run([binary, root], check=True)


if __name__ == "__main__":
    main()

