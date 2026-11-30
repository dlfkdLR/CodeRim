"""Compile and render both real macOS SwiftUI views from frozen application source.

Requires prepared SwiftPM Release dependencies and the arm64 desktop Rust archive.
The fixture sets the Sessions pane's initial query and drives its real NSTextField
delegate independently of a physical WindowServer login.
"""

import argparse
import io
from pathlib import Path
import shlex
import shutil
import subprocess as sp
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(HERE.parent))
from check_macos_data_rollback import PROFILE


def run(args):
    directory = args.output.resolve()
    scratch = args.scratch.resolve()
    objects = scratch / "out/Intermediates.noindex"
    release = scratch / "out/Products/Release"
    app = objects / "CodeRim.build/Release/CodeRim-p.build"
    files = app / "Objects-normal/arm64/CodeRim.LinkFileList"
    package = ROOT.name.lower().replace("-", "_")
    revision = args.revision or ("v2.1.41" if args.public else "HEAD")
    with tempfile.TemporaryDirectory(
        dir="/private/tmp", prefix="coderim-offscreen-usage-"
    ) as name:
        stage = Path(name)
        modules = ["CodeRimUsageCore", "CodeRimShared", "ClaudeBridgeCore"]
        source = sp.check_output(
            [
                "git",
                "archive",
                revision,
                "Sources/CodeRim",
                *["Sources/" + m for m in modules],
            ],
            cwd=ROOT,
        )
        with tarfile.open(fileobj=io.BytesIO(source)) as archive:
            archive.extractall(stage, filter="data")
        tree = stage / "Sources/CodeRim"
        with (tree / "MenuBar/AnalyticsViews.swift").open("a") as view:
            view.write(
                "\nextension SessionsAnalyticsView { init(fixtureQuery: String) { self.init(); _searchText = State(initialValue:fixtureQuery) } }\n"
            )
        common = [
            "swiftc",
            "-target",
            "arm64-apple-macos14.0",
            "-swift-version",
            "6",
            "-package-name",
            package,
            "-parse-as-library",
            "-Onone",
        ]
        link = []
        if args.public:
            for module in modules:
                sources = sorted((stage / "Sources" / module).rglob("*.swift"))
                if sources:
                    lib = stage / ("lib" + module + ".a")
                    sp.run(
                        [
                            *common,
                            "-module-name",
                            module,
                            "-I",
                            stage,
                            "-I",
                            release,
                            "-emit-module",
                            "-emit-module-path",
                            stage / (module + ".swiftmodule"),
                            "-emit-library",
                            "-static",
                            *sources,
                            "-o",
                            lib,
                        ],
                        check=True,
                    )
                    link.append(lib)
        flags = [
            "-I",
            stage,
            "-I",
            release,
            "-F",
            release,
            "-I",
            ROOT / "Rust/bridge/include",
            "-I",
            ROOT / "Sources/CSQLite",
            "-I",
            scratch / "checkouts/CodexBar/Sources/CSQLite3",
        ]
        for modulemap in (objects / "GeneratedModuleMaps").glob("*.modulemap"):
            flags.extend(["-Xcc", "-fmodule-map-file=" + str(modulemap)])
        if not args.public:
            flags.extend(["-D", "CODERIM_RUST_ACCOUNTING"])
            link.append(args.archive.resolve())
        link.extend(
            f
            for f in shlex.split(files.read_text())
            if Path(f).parent == release
            and not (args.public and (stage / ("lib" + Path(f).stem + ".a")).exists())
        )
        exe = stage / "fixture"
        sp.run(
            [
                *common,
                "-module-name",
                "CodeRim",
                *flags,
                "-whole-module-optimization",
                "-Xlinker",
                "-e",
                "-Xlinker",
                "_search_fixture_entry",
                "-Xlinker",
                "-dead_strip",
                HERE / "render.swift",
                app / "DerivedSources/resource_bundle_accessor.swift",
                *sorted(tree.rglob("*.swift")),
                *link,
                "-lsqlite3",
                "-lc++",
                "-lz",
                "-framework",
                "CoreServices",
                "-framework",
                "Sparkle",
                "-Xlinker",
                "-rpath",
                "-Xlinker",
                "@executable_path",
                "-o",
                exe,
            ],
            check=True,
        )
        sp.run(
            ["ditto", release / "Sparkle.framework", stage / "Sparkle.framework"],
            check=True,
        )
        for bundle in release.glob("*.bundle"):
            sp.run(["ditto", bundle, stage / bundle.name], check=True)
        home = stage / "home"
        home.mkdir()
        policy = stage / "fixture.sb"
        policy.write_text(PROFILE)
        images = stage / "images"
        sp.run(
            [
                "sandbox-exec",
                "-D",
                "PERSONAL=" + str(Path.home()),
                "-D",
                "FIXTURE=" + str(stage),
                "-D",
                "APP=" + str(exe),
                "-f",
                policy,
                exe,
                images,
                "-AppleLocale",
                "en_US",
                "-AppleLanguages",
                "(en)",
            ],
            cwd=home,
            env={
                "PATH": "/usr/bin:/bin",
                "CFFIXED_USER_HOME": str(home),
                "HOME": str(home),
                "TMPDIR": str(stage) + "/",
                "TZ": "Etc/UTC",
                "LANG": "en_US.UTF-8",
            },
            check=True,
        )
        directory.mkdir(parents=True, exist_ok=True)
        for image in [*images.glob("*.png"), *images.glob("*.txt")]:
            shutil.copyfile(image, directory / image.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--public", action="store_true")
    parser.add_argument("--revision")
    run(parser.parse_args())
