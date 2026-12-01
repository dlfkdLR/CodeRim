"""Compare complete OpenRouter readings across first and reused client calls."""
import argparse
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import statistics
import subprocess
import tempfile

from compare_activity import compare_activity
from mixed_versions import compare_mixed, stage_mixed

parser = argparse.ArgumentParser()
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument("--previous-source", type=Path)
parser.add_argument("--previous-library", type=Path)
args = parser.parse_args()
if (args.previous_source is None) != (args.previous_library is None):
    parser.error("--previous-source and --previous-library must be supplied together")
here = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix="coderim-script-execution-") as scratch:
    root = Path(scratch)
    variants = [("public", args.reference_source.resolve(), None), ("candidate", here.parents[2], args.library)]
    if args.previous_source:
        variants.append(("previous", args.previous_source.resolve(), args.previous_library))
    for side, source, library in variants:
        command = ["dotnet", "build", str(here / "Execution.csproj"), "-c", "Release", "-m:1",
                   "--artifacts-path", str(root / (side + "-artifacts")), "-o", str(root / side),
                   "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
        if library is not None:
            command += ["-p:UseOwned=true", "-p:CodeRimRustAccounting=true",
                        "-p:CodeRimRustAccountingLibrary=" + str(library.resolve())]
        subprocess.run(command, check=True, timeout=240)

    if args.previous_library:
        stage_mixed(root, args.library, args.previous_library)

    def today():
        return datetime.now(timezone.utc).date()

    def run_pair(day):
        fixture_date = (day - timedelta(days=2)).isoformat()
        runs = {side: json.loads(subprocess.check_output(
            ["dotnet", str(root / side / "Execution.dll"), fixture_date], timeout=180))
            for side in ["public", "candidate"]}
        return (runs, compare_activity(root, args.library, day),
                compare_mixed(root, day, args.library.name) if args.previous_library else None)

    day = today()
    try:
        runs, cases, mixed = run_pair(day)
    except (subprocess.CalledProcessError, AssertionError):
        if today() == day:
            raise
        day = today()
        runs, cases, mixed = run_pair(day)
    if today() != day:
        day = today()
        runs, cases, mixed = run_pair(day)

    deepgram = {}
    for role in ["public", "candidate", *(["previous", "new-host-old-library", "old-host-new-library"] if args.previous_library else [])]:
        raw = subprocess.check_output(["dotnet", str(root / role / "Execution.dll"), "--deepgram-cases"],
                                      text=True, timeout=120)
        rows = [json.loads(line) for line in raw.splitlines()]
        assert len(rows) == 12 and len({row["name"] for row in rows}) == len(rows)
        readings = {row["name"]: row["digest"] for row in rows}
        for row in rows:
            path = "/v1/projects/project-one/usage/breakdown"
            assert row["calls"] == (["/v1/projects", path, "/v1/projects/project-two/usage/breakdown"]
                                    if row["name"] == "discovery" else [path]), (role, row["name"], row["calls"])
        if role != "public":
            assert readings == deepgram["public"]["readings"], (role, readings)
        deepgram[role] = {"readings": readings, "warmMedians": {
            row["name"]: {key: statistics.median(s[key] for s in row["samples"][3:])
                          for key in ("elapsedUs", "allocated")} for row in rows if len(row["samples"]) > 3}}

for release, candidate in zip(runs["public"], runs["candidate"], strict=True):
    for key in ["rows", "digest", "Visits"]:
        assert release[key] == candidate[key], (key, release["rows"], candidate["rows"])
for rows in runs.values():
    for row in rows:
        row["warmMedian"] = {key: statistics.median(x[key] for x in row["samples"][3:])
                             for key in ["elapsedUs", "allocated"]}
args.output.write_text(json.dumps({"utcDay": day.isoformat(), "runs": runs, "activityCases": cases, "mixedVersions": mixed, "deepgram": deepgram}, indent=2) + "\n", encoding="utf-8")
