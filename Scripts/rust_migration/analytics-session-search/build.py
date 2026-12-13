from pathlib import Path
import argparse, concurrent.futures as cf, subprocess as sp

p = Path(__file__).resolve().parent
w = p.parents[2]
pre = "7a62aed8a622872b7417c4c4811faf64841adda4"
release = "v2.1.41"


def build(arch, side, out, target):
    d = out / (arch + "-" + side)
    d.mkdir(parents=True, exist_ok=True)

    def stage(path, end=None):
        raw = (
            (w / path).read_bytes()
            if side in ("candidate", "source")
            else sp.check_output(
                ["git", "show", (release if side == "release" else pre) + ":" + path],
                cwd=w,
            )
        )
        if end:
            raw = raw[: raw.index(end)]
        dest = d / Path(path).name
        dest.write_bytes(raw)
        return dest

    flags = [
        "swiftc",
        "-target",
        arch + "-apple-macos14.0",
        "-O",
        "-whole-module-optimization",
        "-swift-version",
        "6",
        "-warnings-as-errors",
        "-package-name",
        "CodeRim",
    ]
    files = [
        stage("Sources/CodeRimUsageCore/" + n + ".swift")
        for n in ["TokenUsage", "UsageSnapshot"]
    ]
    sp.run(
        [
            *flags,
            "-parse-as-library",
            "-static",
            "-emit-library",
            "-emit-module",
            "-module-name",
            "CodeRimUsageCore",
            "-emit-module-path",
            d / "CodeRimUsageCore.swiftmodule",
            *files,
            "-o",
            d / "libCodeRimUsageCore.a",
        ],
        check=True,
    )
    archive = target / (
        ("aarch64" if arch == "arm64" else "x86_64")
        + "-apple-darwin/release/libcoderim_accounting_bridge.a"
    )
    extra = (
        ["-D", "RELEASE_RANKING"]
        if side == "release"
        else (
            ["-D", "CANDIDATE_SEARCH"]
            if side == "source"
            else [
                "-D",
                "CODERIM_RUST_ACCOUNTING",
                "-I",
                w / "Rust/bridge/include",
                archive,
                "-lsqlite3",
            ]
        )
    )
    if side == "previous":
        # Only the pinned Swift control still calls the old calendar bridge.
        # Compile its own implementation without shipping it in the product.
        calendar = stage("Rust/bridge/src/analytics_calendar.rs")
        header = stage("Rust/bridge/include/coderim_analytics_calendar.h")
        obj = calendar.with_suffix(".o")
        cpu = "aarch64" if arch == "arm64" else arch
        sp.run(
            [
                "rustc", "--edition=2024", "--crate-type=lib", "--emit=obj",
                "-O", "-C", "panic=abort", "--target", cpu + "-apple-darwin",
                calendar, "-o", obj,
            ],
            check=True,
        )
        extra += ["-import-objc-header", header, obj]
    if side == "candidate":
        extra += ["-D", "CANDIDATE_SEARCH"]
    sp.run(
        [
            *flags,
            "-I",
            d,
            "-L",
            d,
            "-lCodeRimUsageCore",
            stage("Sources/CodeRim/Domain/AnalyticsModels.swift"),
            stage(
                "Sources/CodeRim/Settings/Panes/UsageAnalyticsPresentation.swift",
                b"struct SettingsUsageActivityKey:",
            ),
            p / "main.swift",
            *extra,
            "-o",
            d / "driver",
        ],
        check=True,
    )


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("output", type=Path)
    a.add_argument("target", type=Path)
    a.add_argument(
        "--variants", nargs="+", default=["release", "previous", "candidate", "source"]
    )
    args = a.parse_args()
    with cf.ThreadPoolExecutor(3) as ex:
        list(
            ex.map(
                lambda x: build(*x, args.output.resolve(), args.target.resolve()),
                [
                    (arch, side)
                    for arch in ["arm64", "x86_64"]
                    for side in args.variants
                ],
            )
        )
