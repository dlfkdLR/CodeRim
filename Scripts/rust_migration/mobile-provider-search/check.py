#!/usr/bin/env python3
"""Build the release-equivalence and CPU driver against the real provider model and search method."""
import argparse
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
VIEW = "iOS/CodeRimMobile/MobileProviderSelection.swift"


def build(archive, arch, output, legacy):
    model = (ROOT / "Sources/CodeRimShared/MobileModels.swift").read_text()
    begin = model.index("public struct MobileProviderOption:")
    end = model.index("public struct MobileProviderGroup:", begin)
    released = subprocess.check_output(["git", "show", "v2.1.41:" + VIEW], cwd=ROOT, text=True)
    filters = [
        line.strip().split(".filter", 1)[1]
        for line in released.splitlines()
        if ".filter {" in line and "localizedCaseInsensitiveContains" in line
    ]
    if len(filters) != 2 or filters[0] != filters[1]:
        raise ValueError("Expected the same published filter in the settings and display lists")

    candidate = (ROOT / VIEW).read_text()
    projection = candidate[candidate.index("extension Array where"):candidate.index("struct MobileProviderSelection:")]
    driver = (HERE / "main.swift").read_text()
    driver = driver.replace("// CANDIDATE", projection).replace("// RELEASED", "return options.filter" + filters[0])
    output.mkdir(parents=True, exist_ok=True)
    source = output / "main.swift"
    source.write_text("import Foundation\nimport CCodeRimMobile\n" + model[begin:end] + driver)
    flags = [] if legacy else ["-D", "CODERIM_RUST_MOBILE_FROM_SOURCE"]
    subprocess.run([
        "swiftc", "-O", "-whole-module-optimization", "-swift-version", "6", "-warnings-as-errors",
        "-target", arch + "-apple-macos14.0", *flags, "-I", ROOT / "Rust/bridge/include",
        source, archive.resolve(strict=True), "-o", output / "reader",
    ], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--legacy", action="store_true", help="Exercise the prebuilt-archive compatibility branch")
    parser.add_argument("--locale", action="append", help="Apple locale to compare; may be repeated")
    parser.add_argument("--benchmark-output", type=Path, help="Write alternating native timing samples")
    args = parser.parse_args()
    build(args.archive, args.arch, args.out, args.legacy)
    reader = args.out.resolve() / "reader"
    for locale in args.locale or [None]:
        flags = ["-AppleLocale", locale] if locale else []
        for mode in ["--compare", "--restored"]:
            subprocess.run([reader, mode, *flags], check=True)
    if args.benchmark_output:
        with args.benchmark_output.open("w") as output:
            subprocess.run([reader], stdout=output, check=True)
