"""Compare the production tray's native menu, accessible commands, icon and lifecycle."""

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


def verify_shell_lifecycle(observation, attempt):
    if observation["hasTaskbar"] is not True:
        raise ValueError(f"{attempt}: the Windows taskbar was unavailable")
    if observation["unknownIdAccepted"] is not False:
        raise ValueError(f"{attempt}: Explorer accepted a change to an unregistered icon ID")
    for name, control in (("hidden", observation["control"]), ("visible", observation["visibleControl"]["registration"])):
        for operation in ("absentBefore", "added", "modified", "removed", "absentAfter"):
            if control[operation] is not True:
                raise ValueError(f"{attempt}: the {name} Win32 control failed at {operation}")
    bounds, modified = observation["shellResult"], observation["modified"]
    removed, modified_after = observation["removed"], observation["modifiedAfterDispose"]
    if type(bounds) is not int or type(removed) is not int or type(modified) is not bool or type(modified_after) is not bool:
        raise ValueError(f"{attempt}: incomplete Explorer registration measurements")
    if observation["shellRegistered"] is not True or (bounds != 0 and not modified):
        raise ValueError(f"{attempt}: Explorer did not confirm the app icon registration")
    if observation["shellRemoved"] is not True or removed == 0 or modified_after:
        raise ValueError(f"{attempt}: Explorer did not confirm the registered app icon was removed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", type=Path, required=True)
    parser.add_argument("--library", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    images = args.output.parent / (args.output.stem + "-frames")
    images.mkdir(parents=True, exist_ok=True)
    samples = {"public": [], "rust": []}
    shell = {"public": [], "rust": []}
    after_history = {"public": [], "rust": []}
    report = {"completed": False, "architecture": platform.machine(), "samples": samples, "shell": shell, "createAfterHistory": after_history}
    env = {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1"}

    def execute(command, directory):
        return subprocess.run(command, cwd=directory, env=env, capture_output=True, timeout=300)

    def output(result, stage):
        if result.returncode:
            (images / (stage + ".out")).write_bytes(result.stdout)
            (images / (stage + ".err")).write_bytes(result.stderr)
            raise RuntimeError(f"{stage} returned {result.returncode}: {(result.stderr or result.stdout).decode(errors='replace')[-2000:]}")
        return result.stdout

    def run(command, stage, directory):
        report["stage"] = stage
        return output(execute(command, directory), stage)

    try:
        with tempfile.TemporaryDirectory(prefix="coderim-native-tray-") as temporary:
            sandbox = Path(temporary)

            def build(side, source):
                artifacts = sandbox / side
                cmd = ["dotnet", "build", HERE / "TrayProbe.csproj", "-m:1", "-c", "Release",
                       "-p:CodeRimSource=" + str(source), "--artifacts-path", artifacts]
                if side == "rust":
                    cmd += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve(strict=True))]
                return execute(cmd, sandbox)

            # Only the isolated builds can overlap. Report in source order and
            # finish both builds before either host touches the notification area.
            sources = {"public": args.reference_source.resolve(strict=True), "rust": ROOT}
            hosts = {}
            with ThreadPoolExecutor(max_workers=2) as pool:
                jobs = {side: pool.submit(build, side, source) for side, source in sources.items()}
                for side, job in jobs.items():
                    report["stage"] = stage = "build-" + side
                    output(job.result(), stage)
                    hosts[side] = next((sandbox / side / "bin/TrayProbe").rglob("TrayProbe.dll"))

            expected = None
            for i in range(5):
                for side in list(hosts) if i % 2 == 0 else list(reversed(hosts)):
                    cmd = ["dotnet", hosts[side]]
                    if i == 0:
                        directory = images / side
                        directory.mkdir(exist_ok=True)
                        cmd.append(directory.resolve())
                    data = json.loads(run(cmd, f"{side}-{i}", sandbox))
                    if i == 0:
                        (images / f"{side}-native.json").write_text(json.dumps(data, indent=2))
                    observed = {k: data[k] for k in ("commands", "frames", "iconPixels", "records", "closedByKeyboard", "disposed", "iconClicks", "hasTaskbar", "shellRegistered", "shellRemoved")}
                    shell[side].append({k: data[k] for k in ("hasTaskbar", "shellResult", "removed", "modified", "modifiedAfterDispose", "unknownIdAccepted", "shellRegistered", "shellRemoved", "control", "visibleControl", "environment")})
                    if expected is None:
                        expected = observed
                        (images / "public-observations.json").write_text(json.dumps(observed, indent=2))
                    if observed != expected:
                        (images / f"{side}-{i}-observations.json").write_text(json.dumps(observed, indent=2))
                        raise ValueError("Tray menu, accessibility, shell icon pixels, keyboard callbacks or disposal differed")
                    if len(observed["frames"]) != 4 or len({f["pixels"] for f in observed["frames"]}) != 4:
                        raise ValueError("Missing distinct native checked/enabled states")
                    if data["bridgeBefore"] or data["bridgeAfter"]:
                        raise ValueError("Unexpected bridge state on cold tray creation")
                    if data["changeCount"] != (0 if side == "rust" else 128):
                        raise ValueError("Unexpected count of changed icon handles")
                    if data["afterGdi"] > data["priorGdi"] + 4:
                        raise ValueError("Repeated icon refresh accumulated GDI objects")
                    samples[side].append({k: data[k] for k in ("createUs", "createBytes", "refreshUs", "refreshBytes", "changeCount", "priorGdi", "afterGdi", "shellResult", "removed")})
            for i in range(5):
                for side in list(hosts) if i % 2 == 0 else list(reversed(hosts)):
                    row = json.loads(run(["dotnet", hosts[side], "--after-history"], f"after-history-{side}-{i}", sandbox))
                    after_history[side].append(row)
                    if row["bridgeBefore"] != (side == "rust") or row["bridgeAfter"] != (side == "rust"):
                        raise ValueError("Retained-history startup did not establish the expected bridge state")
            report["observationsSha256"] = hashlib.sha256(json.dumps(expected, sort_keys=True).encode()).hexdigest()
            report["medians"] = {s: {k: statistics.median(r[k] for r in rows) for k in rows[0]} for s, rows in samples.items()}
            for side, rows in shell.items():
                for attempt, observation in enumerate(rows, 1):
                    verify_shell_lifecycle(observation, f"{side} attempt {attempt}")
            report.update(completed=True, stage="complete")
    except Exception as error:
        report["error"] = str(error)
        raise
    finally:
        args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
