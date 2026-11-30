"""Compare the production tray's native menu, accessible commands, icon and lifecycle."""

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

    def run(command, stage, directory):
        report["stage"] = stage
        result = subprocess.run(command, cwd=directory, env=env, capture_output=True, timeout=300)
        if result.returncode:
            (images / (stage + ".out")).write_bytes(result.stdout)
            (images / (stage + ".err")).write_bytes(result.stderr)
            raise RuntimeError(f"{stage} returned {result.returncode}: {(result.stderr or result.stdout).decode(errors='replace')[-2000:]}")
        return result.stdout

    try:
        with tempfile.TemporaryDirectory(prefix="coderim-native-tray-") as temporary:
            sandbox = Path(temporary)
            hosts = {}
            for side, source in [("public", args.reference_source.resolve(strict=True)), ("rust", ROOT)]:
                output = sandbox / side
                cmd = ["dotnet", "build", HERE / "TrayProbe.csproj", "-m:1", "-c", "Release",
                       "-p:CodeRimSource=" + str(source), "--artifacts-path", output]
                if side == "rust":
                    cmd += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve(strict=True))]
                run(cmd, "build-" + side, sandbox)
                hosts[side] = next((output / "bin/TrayProbe").rglob("TrayProbe.dll"))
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
                    if data["bridgeBefore"] or data["bridgeAfter"] != (side == "rust"):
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
            for rows in shell.values():
                for observation in rows:
                    for control in (observation["control"], observation["visibleControl"]["registration"]):
                        if not control["absentBefore"] or not control["absentAfter"] or (control["added"] and not (control["modified"] and control["removed"])):
                            raise ValueError("The independent Win32 notification icon did not complete its own lifecycle")
            if any(r["unknownIdAccepted"] or (r["hasTaskbar"] and (not r["shellRegistered"] or not r["shellRemoved"]))
                   for rows in shell.values() for r in rows):
                raise ValueError("Explorer registration, unregistered control ID or removal failed. See shell control and session observations.")
            report.update(completed=True, stage="complete")
    except Exception as error:
        report["error"] = str(error)
        raise
    finally:
        args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
