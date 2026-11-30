#!/usr/bin/env python3
"""Build the real macOS Notch SessionList and its row/navigation dependencies for AppKit replay."""

import argparse
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def declaration(source, name):
    begin = source.index(name)
    return source[begin : source.index("\n}", begin) + 2]


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--archive", required=True, type=Path)
    cli.add_argument("--previous", required=True)
    cli.add_argument("--arch", default="arm64", choices=["arm64", "x86_64"])
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    for mode, ref in [
        ("public", RELEASE),
        ("previous", args.previous),
        ("candidate", None),
    ]:
        directory = args.output / mode
        directory.mkdir(parents=True, exist_ok=True)

        def source(name):
            path = "Sources/CodeRim/" + name + ".swift"
            return (
                subprocess.check_output(
                    ["git", "show", ref + ":" + path], cwd=ROOT, text=True
                )
                if ref
                else (ROOT / path).read_text()
            )

        def notch(name):
            return source("Notch/" + name)

        layout = notch("NotchLayout")
        tooltip = notch("TooltipCard")
        # Use the declarations used by SessionList; window placement and the surrounding provider card are separate views.
        dims = ["import AppKit\nimport SwiftUI\nenum NotchLayout {"]
        for key in [
            "blockSpacing",
            "sessionRowGap",
            "statusDot",
            "statusDotStroke",
            "statusDotGap",
            "hairline",
        ]:
            dims.append(
                next(x for x in layout.splitlines() if "static let " + key + " " in x)
            )
        a = layout.index("nonisolated(unsafe) static let cardBodyFont")
        b = layout.index("static let cardBodyLineHeight:", a)
        dims.append(layout[a : layout.index("\n", b)])
        a = layout.index("private static func lineHeight(")
        dims.append(layout[a : layout.index("\n    }", a) + 6])
        dims.append("}")
        presentation = declaration(tooltip, "struct SessionPresentation {")
        presentation = presentation[: presentation.index("    func height(")] + "}"
        reader = notch("SessionTokenReader")
        a = reader.index("    static func text(")
        text = reader[a : reader.index("\n    }", a) + 6]
        product = "\n".join(
            [
                notch(name)
                for name in [
                    "AgentSession",
                    "ActivitySummary",
                    "NotchDesign",
                    "NotchMotion",
                    "NotchLog",
                    "SessionFocus",
                ]
            ]
            + [
                source("Utilities/TokenFormatter"),
                "enum SessionTokenReader {\n" + text + "\n}",
                declaration(notch("ClaudeSessionMonitor"), "enum ClaudeSubagentRows {"),
                *dims,
                declaration(tooltip, "private struct SplitRow"),
                declaration(tooltip, "extension SplitRow where"),
                declaration(tooltip, "private struct StatusRing"),
                declaration(tooltip, "private struct SessionRow"),
                presentation,
                declaration(tooltip, "struct SessionList: View {"),
            ]
        )
        path = directory / "View.swift"
        path.write_text(product)
        flags = (
            []
            if mode == "public"
            else [
                "-D",
                "CODERIM_RUST_ACCOUNTING",
                "-I",
                ROOT / "Rust/bridge/include",
                args.archive.resolve(strict=True),
                "-lsqlite3",
            ]
        )
        subprocess.run(
            [
                "swiftc",
                "-target",
                args.arch + "-apple-macos14.0",
                "-swift-version",
                "6",
                "-O",
                "-whole-module-optimization",
                "-warnings-as-errors",
                "-Xlinker",
                "-fatal_warnings",
                path,
                HERE / "Render.swift",
                *flags,
                "-o",
                directory / "session-list",
            ],
            check=True,
        )


if __name__ == "__main__":
    main()
