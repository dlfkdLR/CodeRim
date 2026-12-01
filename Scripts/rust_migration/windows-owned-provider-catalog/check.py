"""Compare official settings and adapter calls using only the packaged scripts and an in-process HTTP fixture."""
import argparse
import hashlib
import json
import statistics
import subprocess
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
repo = here.parents[2]
parser = argparse.ArgumentParser()
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="coderim-owned-script-") as temp:
    root = Path(temp)
    programs = {}
    for side, tree in (("public", args.reference_source.resolve()), ("candidate", repo)):
        output = root / side
        command = ["dotnet", "build", str(here / "Catalog.csproj"), "-c", "Release", "-m:1", "--nologo",
                   "--artifacts-path", str(root / (side + "-build")), "-o", str(output),
                   "-p:CoreProject=" + str(tree / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
        if side == "candidate":
            command += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve())]
        subprocess.run(command, check=True, timeout=240)
        programs[side] = ["dotnet", str(output / "Catalog.dll")]

    receipts = {}
    for label, ids in (("official", []), ("firstReading", ["--read"]), ("one", ["openrouter"]), ("unmatched", ["ollama", "OPENROUTER", "unknown"])):
        times = {side: [] for side in programs}
        sizes = {side: [] for side in programs}
        expected = None
        for pair in range(7):
            for side in (list(programs) if pair % 2 == 0 else reversed(programs)):
                result = json.loads(subprocess.check_output([*programs[side], *ids], timeout=60))
                times[side].append(result.pop("elapsed"))
                sizes[side].append(result.pop("allocated"))
                if expected is None:
                    expected = result
                assert result == expected, (label, side, pair)
        if label == "official":
            assert len(expected["fields"]) == 12
            assert sum(len(item["definition"]["Settings"]) for item in expected["fields"]) == 31
        receipts[label] = {"samplesMs": times, "allocatedBytes": sizes,
                           "medianMs": {s: statistics.median(a) for s, a in times.items()},
                           "medianAllocatedBytes": {s: statistics.median(a) for s, a in sizes.items()},
                           "resultSha256": hashlib.sha256(json.dumps(expected, sort_keys=True).encode()).hexdigest()}
    args.output.write_text(json.dumps(receipts, indent=2) + "\n", encoding="utf-8")
