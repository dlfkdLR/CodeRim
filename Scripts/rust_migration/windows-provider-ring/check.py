"""Compare the public WPF provider ring with the Rust-backed element on a Windows desktop."""

import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", required=True, type=Path)
    parser.add_argument("--library", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    env = {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1"}
    observations = None
    times = {}
    with tempfile.TemporaryDirectory(prefix="coderim-wpf-provider-ring-") as temporary:
        work = Path(temporary)
        hosts = {}
        for side, src in [
            ("public", args.reference_source.resolve(strict=True)),
            ("rust", ROOT),
        ]:
            out = work / side
            command = [
                "dotnet",
                "build",
                HERE / "Probe.csproj",
                "-m:1",
                "-c",
                "Release",
                "-p:CodeRimSource=" + str(src),
                "--artifacts-path",
                out,
            ]
            if side == "rust":
                command.extend(
                    [
                        "-p:CodeRimRustAccounting=true",
                        "-p:CodeRimRustAccountingLibrary="
                        + str(args.library.resolve(strict=True)),
                    ]
                )
            subprocess.run(command, check=True, env=env)
            hosts[side] = next((out / "bin/Probe").rglob("Probe.dll"))
        for sample in range(5):
            for side in list(hosts) if sample % 2 == 0 else list(reversed(hosts)):
                command = ["dotnet", hosts[side]]
                if sample == 0:
                    capture = args.output.parent / (args.output.stem + "-frames") / side
                    capture.mkdir(parents=True, exist_ok=True)
                    command.append(capture)
                result = json.loads(subprocess.check_output(command, env=env))
                actual = result["results"]
                if observations is None:
                    observations = actual
                if len(actual) != 576 or actual != observations:
                    bad = next(
                        (
                            row
                            for row, expected in zip(actual, observations, strict=True)
                            if row != expected
                        ),
                        None,
                    )
                    raise ValueError(
                        f"{side} sample {sample}, first different frame: {bad}"
                    )
                for case, measurement in result["samples"].items():
                    for metric, value in measurement.items():
                        times.setdefault(case, {}).setdefault(side, {}).setdefault(
                            metric, []
                        ).append(value)
    distinct = len({row["rgba"] for row in observations})
    if distinct < 100:
        raise ValueError(
            f"Only {distinct} distinct DPI/state captures; check WPF layout"
        )
    proof = {
        "frames": len(observations),
        "distinctFrames": distinct,
        "source": "Mounted WPF rendering via RenderTargetBitmap at 96, 144 and 192 dpi, with reduced motion and explicit rotation. No display capture.",
        "observationsSha256": hashlib.sha256(
            json.dumps(observations, sort_keys=True).encode()
        ).hexdigest(),
        "architecture": platform.machine(),
        "bridgeSha256": hashlib.sha256(args.library.read_bytes()).hexdigest(),
        "drawSamples": times,
        "drawMedians": {
            case: {
                side: {
                    metric: statistics.median(values)
                    for metric, values in metrics.items()
                }
                for side, metrics in samples.items()
            }
            for case, samples in times.items()
        },
    }
    args.output.write_text(json.dumps(proof, indent=2) + "\n")
    print(
        f"{len(observations)} WPF frames and labels match; {distinct} distinct pixel buffers"
    )


if __name__ == "__main__":
    main()
