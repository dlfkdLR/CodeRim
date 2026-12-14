"""Time clean-process notification icon creation, first visible popup and isolated Rust decisions."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--previous-source", type=Path, required=True)
parser.add_argument("--previous-library", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
sources = {"public": args.reference_source.resolve(strict=True), "prior": args.previous_source.resolve(strict=True), "candidate": ROOT}
libs = {"prior": args.previous_library.resolve(strict=True), "candidate": args.library.resolve(strict=True)}
report = {"completed": False, "architecture": platform.machine(),
          "commits": {s: subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip() for s, root in sources.items()},
          "libraries": {s: hashlib.sha256(p.read_bytes()).hexdigest() for s, p in libs.items()}, "samples": []}
env = dict(os.environ, DOTNET_CLI_TELEMETRY_OPTOUT="1")
try:
    with tempfile.TemporaryDirectory(prefix="coderim-tray-startup-") as temporary:
        work = Path(temporary)
        def build(side, source):
            artifacts = work / side
            cmd = ["dotnet", "build", HERE / "TrayProbe.csproj", "-c", "Release", "-m:1", "-p:NuGetAudit=false",
                   "-p:CodeRimSource=" + str(source), "--artifacts-path", artifacts]
            if side in libs:
                cmd.extend(["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(libs[side])])
            subprocess.run(cmd, env=env, check=True)
            return next((artifacts / "bin/TrayProbe").rglob("TrayProbe.dll"))

        # The builds use separate artifact roots. Join in source order before timing any UI.
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = {side: pool.submit(build, side, source) for side, source in sources.items()}
            hosts = {side: job.result() for side, job in jobs.items()}

        # Each side runs twice in each position. All timings use an untouched process.
        for trial, order in enumerate(itertools.permutations(hosts)):
            for history in ((False, True) if trial % 2 == 0 else (True, False)):
                for phase in ("first-popup", "policy-cost"):
                    for side in order:
                        if phase == "policy-cost" and side == "public":
                            continue
                        cmd = ["dotnet", hosts[side], "--" + phase]
                        if history:
                            cmd.append("--after-history")
                        data = json.loads(subprocess.check_output(cmd, env=env, timeout=90))
                        uses_rust_history = history and side != "public"
                        assert data["bridgeBefore"] == uses_rust_history
                        assert data["bridgeAfter"] == (uses_rust_history or side == "prior")
                        if phase == "first-popup":
                            assert data["opened"] and data["painted"]
                        report["samples"].append(dict(trial=trial, phase=phase, history=history, side=side, data=data))
    medians = []
    for side, phase, history in itertools.product(hosts, ("first-popup", "policy-cost"), (False, True)):
        rows = [r["data"] for r in report["samples"] if (r["side"], r["phase"], r["history"]) == (side, phase, history)]
        if rows:
            assert len(rows) == 6
            medians.append(dict(side=side, phase=phase, history=history, values={
                k: statistics.median(row[k] for row in rows) for k in rows[0] if k.endswith(("Us", "Bytes"))}))
    report.update(medians=medians, completed=True)
finally:
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
