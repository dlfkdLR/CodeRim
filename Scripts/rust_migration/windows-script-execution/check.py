"""Compare complete OpenRouter readings across first and reused client calls."""
import argparse
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import statistics
import subprocess
import tempfile

from compare_activity import compare_activity

parser = argparse.ArgumentParser()
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
here = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix="coderim-script-execution-") as scratch:
    root = Path(scratch)
    for side, source in [("public", args.reference_source.resolve()), ("candidate", here.parents[2])]:
        command = ["dotnet", "build", str(here / "Execution.csproj"), "-c", "Release", "-m:1",
                   "--artifacts-path", str(root / (side + "-artifacts")), "-o", str(root / side),
                   "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
        if side == "candidate":
            command += ["-p:UseOwned=true", "-p:CodeRimRustAccounting=true",
                        "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve())]
        subprocess.run(command, check=True, timeout=240)

    def today():
        return datetime.now(timezone.utc).date()

    def run_pair(day):
        fixture_date = (day - timedelta(days=2)).isoformat()
        runs = {side: json.loads(subprocess.check_output(
            ["dotnet", str(root / side / "Execution.dll"), fixture_date], timeout=180))
            for side in ["public", "candidate"]}
        return runs, compare_activity(root, args.library, day)

    day = today()
    try:
        runs, cases = run_pair(day)
    except (subprocess.CalledProcessError, AssertionError):
        if today() == day:
            raise
        day = today()
        runs, cases = run_pair(day)
    if today() != day:
        day = today()
        runs, cases = run_pair(day)

for release, candidate in zip(runs["public"], runs["candidate"], strict=True):
    for key in ["rows", "digest", "Visits"]:
        assert release[key] == candidate[key], (key, release["rows"], candidate["rows"])
for rows in runs.values():
    for row in rows:
        row["warmMedian"] = {key: statistics.median(x[key] for x in row["samples"][3:])
                             for key in ["elapsedUs", "allocated"]}
args.output.write_text(json.dumps({"utcDay": day.isoformat(), "runs": runs, "activityCases": cases}, indent=2) + "\n", encoding="utf-8")
