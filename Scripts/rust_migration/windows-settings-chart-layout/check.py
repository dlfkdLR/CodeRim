"""Compare the real public and candidate Settings charts in an isolated, synthetic WPF dashboard."""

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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", type=Path, required=True)
    parser.add_argument("--library", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--timeline", action="store_true", help="Exercise the activity token and cost timeline")
    args = parser.parse_args()
    images = args.output.parent / (args.output.stem + "-frames")
    images.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1"}
    timed = {}
    report = {
        "completed": False,
        "platform": platform.machine(),
        "samples": timed,
        "observations": [],
    }

    def execute(command):
        return subprocess.run(command, check=False, capture_output=True, env=env)

    def output(p, stage):
        if p.returncode:
            (images / (stage + ".out")).write_bytes(p.stdout)
            (images / (stage + ".err")).write_bytes(p.stderr)
            raise RuntimeError(
                f"{stage} returned {p.returncode}: {(p.stderr or p.stdout).decode(errors='replace')[-3500:]}"
            )
        return p.stdout

    def run(command, stage):
        report["stage"] = stage
        return output(execute(command), stage)

    try:
        with tempfile.TemporaryDirectory(prefix="coderim-wpf-settings-charts-") as tmp:
            work = Path(tmp)

            def build(side, src):
                out = work / side
                cmd = [
                    "dotnet",
                    "build",
                    HERE / "Charts.csproj",
                    "-m:1",
                    "-c",
                    "Release",
                    "-p:CodeRimSource=" + str(src),
                    "--artifacts-path",
                    out,
                ]
                if side == "rust":
                    cmd += [
                        "-p:CodeRimRustAccounting=true",
                        "-p:CodeRimRustAccountingLibrary="
                        + str(args.library.resolve(strict=True)),
                    ]
                return execute(cmd)

            # Separate build trees can overlap. Keep diagnostics, focus and timing in order.
            sources = {"public": args.reference_source.resolve(strict=True), "rust": ROOT}
            hosts = {}
            with ThreadPoolExecutor(max_workers=2) as pool:
                jobs = {side: pool.submit(build, side, src) for side, src in sources.items()}
                for side, job in jobs.items():
                    report["stage"] = stage = "build-" + side
                    output(job.result(), stage)
                    hosts[side] = next((work / side / "bin/Charts").rglob("Charts.dll"))

            expected = None
            for i in range(5):
                for side in list(hosts) if i % 2 == 0 else list(reversed(hosts)):
                    profile = work / f"profile-{side}-{i}"
                    profile.mkdir()
                    cmd = ["dotnet", hosts[side], profile]
                    if i == 0:
                        directory = images / side
                        directory.mkdir(exist_ok=True)
                        cmd.append(directory)
                    if args.timeline:
                        cmd.append("--timeline")
                    data = json.loads(run(cmd, f"{side}-{i}"))
                    for b in data["bench"]:
                        key = f"{b['mode']}/{b['count']}"
                        if not args.timeline and b["retained"] != (side == "rust"):
                            raise ValueError(
                                "Unexpected WPF gridline lifetime in " + key
                            )
                        for metric in ["ns", "bytes"]:
                            timed.setdefault(key, {}).setdefault(side, {}).setdefault(
                                metric, []
                            ).append(b[metric])
                    observations = {k: data[k] for k in ("frames", "selections", "keyboard")}
                    if expected is None:
                        expected = observations
                    report["observations"].append(
                        {
                            "side": side,
                            "sample": i,
                            "sha256": hashlib.sha256(
                                json.dumps(observations, sort_keys=True).encode()
                            ).hexdigest(),
                        }
                    )
                    if observations != expected:
                        for label, records in [
                            ("reference", expected),
                            (side, observations),
                        ]:
                            (images / (label + "-observations.json")).write_text(
                                json.dumps(records)
                            )
                        raise ValueError(
                            "Released and candidate chart frames, hit targets, focus or selection differ"
                        )
                    if len(data["frames"]) != (96 if args.timeline else 60) or len(data["selections"]) != (12 if args.timeline else 18):
                        raise ValueError("Incomplete chart observations")
            report["frames"] = len(expected["frames"])
            report["distinctPixels"] = len(
                {row["pixels"] for row in expected["frames"]}
            )
            report["focusVerified"] = sum(
                s["focused"] and s["retainedFocus"] for s in expected["selections"]
            )
            report["selectedDateVerified"] = sum(
                s["day"] == s["selected"] for s in expected["selections"]
            )
            report["spaceVerified"] = sum(
                row["retained"] and row["selected"] != row["before"]
                for row in expected["keyboard"]
            )
            report["tabAndSpaceVerified"] = sum(
                row.get("traversed", True) and row["retained"] and row["selected"] != row["before"]
                for row in expected["keyboard"]
            )
            if (
                report["distinctPixels"] < 30
                or report["selectedDateVerified"] != (12 if args.timeline else 18)
                or report["focusVerified"] != (12 if args.timeline else 18)
                or report["spaceVerified"] != (12 if args.timeline else 6)
                or report["tabAndSpaceVerified"] < 6
            ):
                raise ValueError(
                    "Captured chart states or dispatched date commands are incomplete"
                )
            report["medians"] = {
                k: {
                    s: {m: statistics.median(v) for m, v in vals.items()}
                    for s, vals in pairs.items()
                }
                for k, pairs in timed.items()
            }
            report.update(completed=True, stage="complete")
    except Exception as error:
        report["error"] = str(error)
        raise
    finally:
        args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
