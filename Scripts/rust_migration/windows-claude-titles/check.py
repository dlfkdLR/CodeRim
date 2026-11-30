"""Read controlled transcript files with the installed application's title cursor."""
import argparse
import hashlib
import json
import statistics
import subprocess
import tempfile
from contextlib import ExitStack
from pathlib import Path

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
quiet = b'{"type":"assistant","message":{"note":"fixture"}}\n'
generated = b'{"type":"ai-title","aiTitle":"generated"}\n'
custom = b'{"type":"custom-title","customTitle":" renamed " }\n'


def read(process, path, fresh=False):
    process.stdin.write(json.dumps({"Path": str(path), "New": fresh}) + "\n")
    process.stdin.flush()
    return json.loads(process.stdout.readline())


def facts(row):
    return {k: row[k] for k in ("title", "error", "offset", "count")}


def processes(programs, after_history, stack):
    result = {}
    for side, program in programs.items():
        command = program + (["--after-history"] if after_history else [])
        result[side] = stack.enter_context(subprocess.Popen(command, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE))
        stack.callback(result[side].stdin.close)
    return result


with tempfile.TemporaryDirectory(prefix="coderim-claude-title-") as tmp:
    root = Path(tmp)
    programs = {}
    for side, source in [("public", args.reference_source.resolve()), ("candidate", here.parents[2])]:
        folder = root / side
        cmd = ["dotnet", "build", here / "Title.csproj", "-c", "Release", "-m:1",
               "--artifacts-path", root / (side + "-build"), "-o", folder,
               "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
        if side == "candidate":
            cmd += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve())]
        subprocess.run(cmd, check=True, timeout=180)
        programs[side] = ["dotnet", str(folder / "Title.dll")]
    records = []
    repaired = []
    for hot in [False, True]:
        path = root / ("hot.jsonl" if hot else "cold.jsonl")
        with ExitStack() as stack:
            procs = processes(programs, hot, stack)
            def compare(p, fresh=False):
                result = {side: read(proc, p, fresh) for side, proc in procs.items()}
                records.append(facts(result["public"]))
                assert facts(result["candidate"]) == records[-1], (p, result)
            compare(path)
            for n in [0, 1, 510, 511, 512, 513, 65535, 65536, 65537, 1048575, 1048576, 1048577]:
                path.write_bytes(b" " * n)
                compare(path, True)
                for payload in [generated[:14], generated[14:], quiet * 61 + custom, generated]:
                    with path.open("ab") as out:
                        out.write(payload)
                    compare(path)
            for payload in [generated, quiet * 30,
                            b'{"type":"custom-title","customTitle":"old","customTitle":"last"}\n', custom]:
                with path.open("ab") as out:
                    out.write(payload)
                compare(path)
            for invalid in [b'{"type":"custom-title","customTitle":"\\ud800"}\n',
                            b'{"type":"ai-title","aiTitle":"bad\xff"}\n']:
                path.write_bytes(quiet * 30 + generated)
                compare(path, True)
                with path.open("ab") as out:
                    out.write(invalid)
                old = read(procs["public"], path)
                fixed = read(procs["candidate"], path)
                assert old["error"] == "System.InvalidOperationException"
                assert fixed["error"] is None and fixed["title"] == "generated" and fixed["offset"] == path.stat().st_size
                with path.open("ab") as out:
                    out.write(custom)
                old_next = read(procs["public"], path)
                fixed_next = read(procs["candidate"], path)
                assert fixed_next["error"] is None and fixed_next["title"] == "renamed"
                repaired.append({"afterHistory": hot, "publicError": old["error"], "publicNext": old_next["title"],
                                 "candidateRetained": fixed["title"], "candidateNext": fixed_next["title"]})
            for i in range(70):
                p = root / ("session-" + str(i) + ".jsonl")
                p.write_bytes(quiet * i + custom)
                compare(p)
    costs = {}
    for label, content in [("small", generated), ("normal", quiet * 2200 + custom),
                           ("many-titles", (quiet * 5 + generated) * 1000), ("large", quiet * 55000 + custom)]:
        path = root / (label + ".jsonl")
        path.write_bytes(content)
        for hot in [False, True]:
            key = label + ("-after-history" if hot else "-first")
            pairs = {side: [] for side in programs}
            for pair in range(3):
                ordering = list(programs) if pair % 2 == 0 else list(reversed(programs))
                for side in ordering:
                    with ExitStack() as stack:
                        p = processes({side: programs[side]}, hot, stack)[side]
                        rows = [read(p, path, True) for _ in range(7)]
                        assert all(r["title"] == ("generated" if label in ("small","many-titles") else "renamed") for r in rows)
                        pairs[side].append({"firstUs": rows[0]["elapsed"], "firstBytes": rows[0]["bytes"],
                            "repeatUs": statistics.median(x["elapsed"] for x in rows[1:]),
                            "repeatBytes": statistics.median(x["bytes"] for x in rows[1:]), "loaded": rows[0]["loaded"]})
            costs[key] = pairs
    args.output.write_text(json.dumps({"states": len(records), "sha256": hashlib.sha256(
        json.dumps(records, sort_keys=True).encode()).hexdigest(), "samples": costs, "repairedMalformedText": repaired}, indent=2) + "\n", encoding="utf-8")
