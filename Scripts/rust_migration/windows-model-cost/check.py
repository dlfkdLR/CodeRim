"""Compare complete Windows Analytics prices and coverage against the released app and its SQLite history."""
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
    parser.add_argument("--reference-source", required=True, type=Path)
    parser.add_argument("--library", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--rounds", default=7, type=int)
    args = parser.parse_args()
    library = args.library.resolve(strict=True)
    env = dict(os.environ, DOTNET_TieredCompilation="0", DOTNET_CLI_TELEMETRY_OPTOUT="1")
    with tempfile.TemporaryDirectory(prefix="coderim-model-cost-") as tmp:
        work = Path(tmp)
        sources = [("release", args.reference_source.resolve()), ("rust", ROOT)]

        def build(item):
            name, source = item
            out = work / name
            cmd = ["dotnet", "build", HERE / "CostContract.csproj", "-c", "Release", "-m:1",
                   "-p:CodeRimSource=" + str(source), "-p:NuGetAudit=false", "--artifacts-path", out]
            if name == "rust":
                cmd += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(library)]
            subprocess.run(cmd, check=True, env=env)
            return name, out / "bin/CostContract/release/CostContract.dll"

        with ThreadPoolExecutor(max_workers=2) as pool:
            binaries = dict(pool.map(build, sources))

        def run(name, operation):
            return subprocess.check_output(["dotnet", binaries[name], operation, work / "fixture.db"], env=env)

        run("release", "seed")
        release = run("release", "contract")
        candidate = run("rust", "contract")
        if release != candidate:
            for i, (a, b) in enumerate(zip(release.splitlines(), candidate.splitlines())):
                if a != b:
                    raise ValueError(f"Contract row {i} differs: {a[:360]!r} vs {b[:360]!r}")
            raise ValueError("Contract row count differs")
        def timeline(name, mode):
            return json.loads(subprocess.check_output(
                ["dotnet", binaries[name], mode, work / f"timeline-{name}.db"], env=env))
        timeline_states = {name: timeline(name, "timeline-states") for name in binaries}
        assert timeline_states["release"] == timeline_states["rust"]
        assert timeline_states["rust"]["sqlite"].startswith("List")
        assert timeline_states["rust"]["edge/4/ThirtyDays"].startswith("System.")
        timeline_cost = {name: timeline(name, "timeline-cost") for name in binaries}
        timeline_medians = {name: {str(case["size"]): {key: statistics.median(row[key] for row in case["samples"])
                            for key in ("elapsedUs", "bytes")} for case in results} for name, results in timeline_cost.items()}
        group_states = {name: timeline(name, "model-row-states") for name in binaries}
        assert group_states["release"] == group_states["rust"]
        entity_states = {name: timeline(name, "entity-states") for name in binaries}
        assert entity_states["release"] == entity_states["rust"]
        # Only the bridge copied into this temporary host is hidden for the mixed-install check.
        host_library = binaries["rust"].parent / library.name
        hidden = host_library.with_suffix(".unavailable")
        host_library.rename(hidden)
        try:
            sparse_without_bridge = timeline("rust", "model-row-sparse")
            assert sparse_without_bridge == group_states["release"]["512/distinct"]
        finally:
            hidden.rename(host_library)
        group_cost = {name: timeline(name, "model-row-cost") for name in binaries}
        samples = []
        for i in range(args.rounds):
            order = ("release", "rust") if i % 2 == 0 else ("rust", "release")
            pair = {name: json.loads(run(name, "bench")) for name in order}
            assert pair["release"]["check"] == pair["rust"]["check"]
            samples.append(pair)
        summary = []
        for i, first in enumerate(samples[0]["release"]["samples"]):
            row = {"name": first["name"]}
            for name in ("release", "rust"):
                row[name] = {key: statistics.median(s[name]["samples"][i][key] for s in samples) for key in ("ns", "bytes")}
            summary.append(row)
        result = {"system": platform.system(), "architecture": platform.machine(), "comparisons": len(release.splitlines()),
                  "referenceSha256": hashlib.sha256(release).hexdigest(), "librarySha256": hashlib.sha256(library.read_bytes()).hexdigest(),
                  "summary": summary, "samples": samples, "timeline": {"states": timeline_states["release"],
                  "medianPerBuild": timeline_medians, "samples": timeline_cost}}
        result["modelRows"] = {"cases": len(group_states["rust"]), "signatures": group_states["rust"],
                               "sparseWithoutBridge": sparse_without_bridge, "samples": group_cost}
        result["entityDetails"] = entity_states["rust"]
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
