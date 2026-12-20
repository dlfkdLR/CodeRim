#!/usr/bin/env python3
"""Click the visible session disclosure in mounted AppKit windows and compare rows and pixels."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "ui_comparison"))
from pixels import color_signature


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binaries", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any((out / mode).exists() for mode in ("public", "previous", "candidate")):
        cli.error("Choose a fresh output directory for this replay")
    decoder = out / "decode"
    flags = shlex.split(
        subprocess.check_output(
            ["pkg-config", "--cflags", "--libs", "libpng"], text=True
        )
    )
    subprocess.run(
        ["cc", HERE.parent / "ui_comparison/decode_rgba.c", "-o", decoder, *flags],
        check=True,
    )
    report = {}
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        for mode in ["public", "previous", "candidate"]:
            dest = out / mode
            dest.mkdir(exist_ok=True)
            home = root / mode
            home.mkdir()
            env = {
                **os.environ,
                "CFFIXED_USER_HOME": str(home),
                "LANG": "en_US.UTF-8",
                "TZ": "UTC",
                "SWIFT_DETERMINISTIC_HASHING": "1",
            }
            subprocess.run(
                [args.binaries / mode / "session-list", dest],
                env=env,
                check=True,
                timeout=65,
            )
            observations = []
            for phase in range(3):
                rows = json.loads((dest / f"{phase}.json").read_text())
                raw = root / "raw.rgba"
                size = list(
                    map(
                        int,
                        subprocess.check_output(
                            [decoder, dest / f"{phase}.png", raw], text=True
                        ).split(),
                    )
                )
                pixels = raw.read_bytes()
                if len(pixels) != 4 * size[0] * size[1] or len(set(pixels)) < 6:
                    raise RuntimeError("Invalid session image")
                observations.append(
                    {
                        "phase": phase,
                        "colorSHA256": color_signature(dest / f"{phase}.png"),
                        "size": size,
                        "visibleLabels": rows,
                        "sha256": hashlib.sha256(pixels).hexdigest(),
                    }
                )
            report[mode] = observations
    (out / "observations.json").write_text(json.dumps(report, indent=2) + "\n")
    for mode in ["previous", "candidate"]:
        for left, right in zip(report["public"], report[mode], strict=True):
            if (
                left["visibleLabels"] != right["visibleLabels"]
                or left["size"] != right["size"]
            ):
                raise ValueError(
                    f"Visible session labels or view size differs in {mode} phase {left['phase']}"
                )
            if left["colorSHA256"] != right["colorSHA256"]:
                raise ValueError(f"PNG color declarations differ in {mode} phase {left['phase']}")
            if left["sha256"] != right["sha256"]:
                raise ValueError(
                    f"Decoded pixels differ in {mode} phase {left['phase']}"
                )
    if report["public"][0]["sha256"] == report["public"][1]["sha256"]:
        raise ValueError("Expansion did not change the image")
    print("Public, previous and candidate disclosure, rows and decoded pixels match")


if __name__ == "__main__":
    main()
