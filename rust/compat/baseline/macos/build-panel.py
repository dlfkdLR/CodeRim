#!/usr/bin/env python3
"""Link the original Release notch using a synthetic entry point only."""
import argparse
from pathlib import Path
import platform
import shlex
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]


def build(output: Path, cache: Path, legacy: Path):
    if not (legacy / "Sources/CSQLite/module.modulemap").is_file():
        raise ValueError("Build the reference panel against a separate v2.1.41 checkout")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=legacy, text=True).strip()
    if revision != "14c332b30fd35cd266b40a4f9384b4b065b63707":
        raise ValueError("Expected the v2.1.41 reference checkout")
    products = cache / "out/Products/Release"
    intermediate = cache / "out/Intermediates.noindex"
    arch = platform.machine()
    objects = intermediate / "CodeRim.build/Release/CodeRim-p.build/Objects-normal" / arch
    sources = (objects / "CodeRim.SwiftFileList").read_text().splitlines()
    inputs = shlex.split((objects / "CodeRim.LinkFileList").read_text())
    if not any(path.endswith("/CodeRimApp.o") for path in inputs):
        raise RuntimeError("Unexpected application entry point")
    sources = [path for path in sources if not path.endswith("/CodeRimApp.swift")]
    # Swift Release uses whole-module optimization and elides private accessors.
    # Recompile the original sources with an isolated entry point. Only reuse
    # the dependencies' original release object files.
    inputs = [path for path in inputs if Path(path).parent != objects]
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    options = ["-target", arch + "-apple-macosx14.0", "-sdk", sdk, "-O", "-F", products]
    output.mkdir(parents=True, exist_ok=True)
    obj = output / "PanelReference.o"
    subprocess.run(["xcrun", "swiftc", "-whole-module-optimization", "-c", HERE / "PanelReference.swift",
                    *sources, "-parse-as-library", "-module-name", "CodeRim", "-package-name", "coderim",
                    "-swift-version", "6", *options, "-I", products, "-I", legacy / "Sources/CSQLite",
                    "-I", cache / "checkouts/CodexBar/Sources/CSQLite3",
                    "-Xcc", f"-fmodule-map-file={intermediate}/GeneratedModuleMaps/CQuickJS.modulemap",
                    "-o", obj], check=True, cwd=legacy)
    subprocess.run(["xcrun", "swiftc", *options, obj, *inputs, "-Xlinker", "-dead_strip",
                    "-Xlinker", "-rpath", "-Xlinker", products,
                    "-framework", "Sparkle", "-lsqlite3", "-o", output / "swift-panel"], check=True, cwd=legacy)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy-root", type=Path, required=True, help="Separate v2.1.41 worktree")
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / ".build/rust-rewrite/mac-baseline")
    args = parser.parse_args()
    cache = args.cache or args.legacy_root / ".build/coderim-build"
    build(args.output.resolve(), cache.resolve(), args.legacy_root.resolve())
