#!/usr/bin/env python3
"""Compare the visible footer at each date produced by the released SwiftUI schedule."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
VIEW = "iOS/CodeRimMobile/MobileDashboardView.swift"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    args = parser.parse_args()
    released = subprocess.check_output(["git", "show", "v2.1.41:" + VIEW], cwd=ROOT).decode()
    current = (ROOT / VIEW).read_text()
    start = released.index("TimelineView(.periodic(") + len("TimelineView(")
    schedule = released[start:released.index(") { context in", start)]
    # Use the shipped strings and timing thresholds for the oracle.
    label = next(s.strip() for s in released.splitlines() if 'Text(seconds < 5' in s)
    clock = next(s.strip() for s in released.splitlines() if 'let seconds = max(0, Int(context.date' in s)
    if label not in current or clock not in current:
        raise ValueError("The public display text or the elapsed-time expression changed")
    timeline = current[current.index("struct RelayRefreshSchedule:"):current.index("\n#endif", current.index("struct RelayRefreshSchedule:"))]
    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        program = (HERE / "main.swift").read_text().replace("RELEASED_SCHEDULE", schedule.replace(".now", "anchor"))
        program = program.replace("RELEASED_CLOCK", clock.replace("context.date", "tick")).replace("RELEASED_LABEL", label[5:-1])
        (tmp / "main.swift").write_text("import SwiftUI\nimport CCodeRimMobile\n" + timeline + "\n" + program)
        binary = tmp / "compare"
        subprocess.run(["xcrun", "swiftc", "-target", args.arch + "-apple-macos14.0", "-O",
                        "-warnings-as-errors", "-I", ROOT / "Rust/bridge/include", tmp / "main.swift",
                        args.archive.resolve(strict=True), "-lsqlite3", "-o", binary], check=True)
        result = subprocess.check_output([binary])
    print(json.dumps({"arch": args.arch, "result": json.loads(result), "sha256": hashlib.sha256(result).hexdigest()}))


if __name__ == "__main__":
    main()
