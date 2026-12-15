"""Compare the public WPF provider ring with the Rust-backed element on a Windows desktop."""

import argparse
from concurrent.futures import ThreadPoolExecutor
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


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", required=True, type=Path)
    parser.add_argument("--library", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    env = {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1"}
    directory = args.output.parent / (args.output.stem + "-frames")
    directory.mkdir(parents=True, exist_ok=True)
    reference = None
    times = {}
    proof = {
        "completed": False,
        "observations": [],
        "source": "HWND-mounted WPF element. RenderTargetBitmap at 96, 144 and 192 dpi with reduced motion and explicit rotation.",
        "architecture": platform.machine(),
        "bridgeSha256": hashlib.sha256(args.library.read_bytes()).hexdigest(),
        "drawSamples": times,
    }

    def execute(command):
        return subprocess.run(command, check=False, capture_output=True, env=env)

    def output(process, stage):
        if process.returncode:
            for label, data in [("stdout", process.stdout), ("stderr", process.stderr)]:
                (directory / (stage + "." + label + ".log")).write_bytes(data)
            message = (process.stderr or process.stdout).decode(errors="replace")[
                -5000:
            ]
            raise RuntimeError(f"{stage} exited {process.returncode}: {message}")
        return process.stdout

    def run(command, stage):
        proof["stage"] = stage
        return output(execute(command), stage)

    try:
        with tempfile.TemporaryDirectory(
            prefix="coderim-wpf-provider-ring-"
        ) as temporary:
            work = Path(temporary)

            def build(side, src):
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
                return execute(command)

            # Keep diagnostics and rendering on the main thread in public-first order.
            sources = {"public": args.reference_source.resolve(strict=True), "rust": ROOT}
            hosts = {}
            with ThreadPoolExecutor(max_workers=2) as pool:
                jobs = {side: pool.submit(build, side, src) for side, src in sources.items()}
                for side, job in jobs.items():
                    proof["stage"] = stage = "build-" + side
                    output(job.result(), stage)
                    hosts[side] = next((work / side / "bin/Probe").rglob("Probe.dll"))

            for sample in range(5):
                for side in list(hosts) if sample % 2 == 0 else list(reversed(hosts)):
                    command = ["dotnet", hosts[side]]
                    if sample == 0:
                        capture = directory / side
                        capture.mkdir(exist_ok=True)
                        command.append(capture)
                    result = json.loads(run(command, f"{side}-{sample}"))
                    actual = result["results"]
                    proof["observations"].append(
                        {
                            "sample": sample,
                            "side": side,
                            "count": len(actual),
                            "sha256": digest(actual),
                        }
                    )
                    for case, measurement in result["samples"].items():
                        for metric, value in measurement.items():
                            times.setdefault(case, {}).setdefault(side, {}).setdefault(
                                metric, []
                            ).append(value)
                    if reference is None:
                        reference = actual
                    if len(actual) != 576 or actual != reference:
                        index = next(
                            (
                                i
                                for i, (a, b) in enumerate(zip(actual, reference))
                                if a != b
                            ),
                            None,
                        )
                        proof["differentIndex"] = index
                        (directory / "public-reference.json").write_text(
                            json.dumps(reference)
                        )
                        (directory / (side + "-observed.json")).write_text(
                            json.dumps(actual)
                        )
                        if index is not None:
                            proof["different"] = {
                                "expected": reference[index],
                                "observed": actual[index],
                            }
                            for name, host in hosts.items():
                                capture = directory / ("difference-" + name)
                                capture.mkdir(exist_ok=True)
                                run(
                                    ["dotnet", host, capture, str(index)],
                                    "capture-" + name,
                                )
                            old = (
                                directory / "difference-public/mismatch.pbgra"
                            ).read_bytes()
                            new = (
                                directory / "difference-rust/mismatch.pbgra"
                            ).read_bytes()
                            if len(old) == len(new):
                                proof["differentPixels"] = sum(
                                    old[i : i + 4] != new[i : i + 4]
                                    for i in range(0, len(old), 4)
                                )
                        raise ValueError(
                            f"{side} sample {sample} differed from the public rendering; see frame diagnostics"
                        )
        distinct = len({row["rgba"] for row in reference})
        proof.update(
            frames=len(reference),
            distinctFrames=distinct,
            observationsSha256=digest(reference),
        )
        if distinct < 100:
            raise ValueError(
                f"Only {distinct} distinct captures across DPI/state fixtures"
            )
        proof["drawMedians"] = {
            case: {
                side: {
                    metric: statistics.median(values)
                    for metric, values in metrics.items()
                }
                for side, metrics in samples.items()
            }
            for case, samples in times.items()
        }
        proof.update(completed=True, stage="complete")
    except Exception as error:
        proof["failure"] = str(error)
        raise
    finally:
        args.output.write_text(json.dumps(proof, indent=2) + "\n")
    print(
        f"{len(reference)} WPF frames and labels match; {distinct} distinct pixel buffers"
    )


if __name__ == "__main__":
    main()
