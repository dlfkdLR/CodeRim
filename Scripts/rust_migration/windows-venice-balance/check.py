"""Compare official quota requests and projections with the bundled v2.1.41 scripts."""
import argparse
import base64
import hashlib
import json
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--previous-library", type=Path)
parser.add_argument("--provider", choices=("venice", "synthetic", "crof", "clinepass", "clawrouter"), default="venice")
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()

def venice_cases():
    base = {"canConsume": True, "consumptionCurrency": "DIEM", "balances": {"diem": 2.625}, "diemEpochAllocation": 8}
    ordinary = json.dumps(base, separators=(",", ":"))
    cases = [{"Body": ordinary}]
    for amount in [0, -0.003, -1.125, 0.0625, 2.675, 2.625, 10**20, 10**21,
                   "0x9", "0b110", "0o17", "0x1fffffffffffff", "0o7777777777777", "   ", "3e-32", True, [], None]:
        for currency, key in [("USD", "usd"), ("DIEM", "diem")]:
            cases.append({"Body": json.dumps(base | {"consumptionCurrency": currency, "balances": {key: amount}})})
    for value in [False, {}, None, [], base | {"canConsume": False}, base | {"balances": []}, [True, "USD", {"usd": 4.5}, None],
                  base | {"balances": [4.5, 3.2]}, [False, None, {"diem": 7}, None]]:
        cases.append({"Body": json.dumps(value)})
    for status in [200, 201, 301, 401, 403, 429, 500]:
        for body in ["", "invalid", ordinary]:
            cases.append({"Status": status, "Body": body})
    large_outcomes = {}
    for status in [200, 401, 403]:
        for size in [2**21-1, 2**21, 2**21+1]:
            if size <= 2**21:
                large_outcomes[len(cases)] = "Ready" if status == 200 else "NeedsAuth"
            cases.append({"Status": status, "Body": ordinary.ljust(size), "Declared": 5})
        cases.append({"Status": status, "Body": "{}", "Declared": 2**21+1})
    for raw in [b'{"canConsume":true,"balances":{"usd":4},"x":"\\ud800"}',
                b'{"canConsume":true,"balances":{"usd":1,"usd":5}}',
                b'{"canConsume":true,"balances":{"usd":5},"unused":"\xff"}']:
        cases.append({"Raw": base64.b64encode(raw).decode()})
    for keys in [[None], [" "], ["first", " "], ["first", "rotation"]]:
        cases.append({"Body": ordinary, "Keys": keys})
    for reason in ["timeout", "network", "io"]:
        cases.append({"Body": ordinary, "Error": reason})
    for cancel in ["before", "inside"]:
        cases.append({"Body": ordinary, "Cancel": cancel})
    return cases, large_outcomes


if args.provider == "clawrouter":
    from clawrouter_cases import examples
    cases, large_outcomes = examples()
elif args.provider == "clinepass":
    from clinepass_cases import examples
    cases, large_outcomes = examples()
elif args.provider == "crof":
    from crof_cases import examples
    cases, large_outcomes = examples()
elif args.provider == "synthetic":
    from synthetic_cases import examples
    cases, large_outcomes = examples()
else:
    cases, large_outcomes = venice_cases()

# The host's JSON parser also counts containers inside fields the projection ignores.
ordinary = json.loads(cases[0]["Body"])
for levels in (62, 63, 64, 65):
    for kind in ("array", "object", "mixed"):
        unused = 'text containing [brackets], {braces} and "quotes"'
        for index in range(levels):
            unused = [unused] if kind == "array" or (kind == "mixed" and index % 2) else {"nested": unused}
        cases.append({"Body": json.dumps(ordinary | {"unused": unused})})


def run(program, selection):
    content = "".join(json.dumps(row) + "\n" for row in selection).encode()
    data = subprocess.check_output(program, input=content, timeout=120).splitlines()
    assert len(data) == len(selection)
    return [json.loads(row) for row in data]


def observation(row):
    return {key: value for key, value in row.items() if key not in ("bytes", "ms")}


with tempfile.TemporaryDirectory(prefix="coderim-venice-") as tmp:
    root = Path(tmp)
    programs = {}
    rows = {}
    for side, source in (("public", args.reference_source.resolve()), ("candidate", here.parents[2])):
        output = root / side
        build = ["dotnet", "build", str(here / "Venice.csproj"), "-c", "Release", "-m:1",
                 "--artifacts-path", str(root / (side + "-build")), "-o", str(output),
                 "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
        if side == "candidate":
            build += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve())]
        subprocess.run(build, check=True, timeout=240)
        programs[side] = ["dotnet", str(output / "Venice.dll"), args.provider]
        rows[side] = [observation(x) for x in run(programs[side], cases)]

    fallback = None
    if args.previous_library:
        mixed = root / "current-host-previous-bridge"
        shutil.copytree(root / "candidate", mixed)
        shutil.copyfile(args.previous_library, mixed / args.library.name)
        observed = [observation(row) for row in run(["dotnet", str(mixed / "Venice.dll"), args.provider], cases)]
        stable = [i for i in range(len(cases)) if i not in large_outcomes]
        mismatches = [i for i in stable if observed[i] != rows["public"][i]]
        assert not mismatches, (args.provider, "previous bridge", mismatches)
        for i in large_outcomes:
            # Jint's allocation limit depends on process history. The recorded
            # states expose any difference while every request stays comparable.
            assert {k: v for k, v in observed[i].items() if k != "result"} == {
                k: v for k, v in rows["public"][i].items() if k != "result"}, i
        if args.provider == "clawrouter":
            # A previous library may first be detected on a padded response.
            # Every following request must still use the same account and
            # bounded transport, even on a process that began with this input.
            good = rows["public"][0]["result"]
            unauthorized = next(row["result"] for row in rows["public"] if row["result"].get("state") == "NeedsAuth")
            for i, state in large_outcomes.items():
                assert observed[i]["result"] == (good if state == "Ready" else unauthorized), i
            padded = next(i for i, state in large_outcomes.items() if state == "Ready" and len(cases[i]["Body"]) == 2**21)
            repeated = run(["dotnet", str(mixed / "Venice.dll"), args.provider], [cases[padded]] * 5)
            assert all(observation(row) == observed[padded] for row in repeated), padded
        fallback = {"stableComparisons": len(stable), "requestsCompared": len(cases),
                    "stableDifferences": mismatches,
                    "publicAndMixedStatesUnderMemoryPressure": {
                        i: [rows["public"][i]["result"]["state"], observed[i]["result"]["state"]] for i in large_outcomes},
                    "bridgeSha256": hashlib.sha256(args.previous_library.read_bytes()).hexdigest(),
                    "allObservationsSha256": hashlib.sha256(json.dumps(observed, sort_keys=True).encode()).hexdigest()}
        if args.provider == "clawrouter":
            fallback["firstPaddedThenRepeatedComparisons"] = len(repeated)

    differences = []
    large_states = {}
    for i, (reference, candidate) in enumerate(zip(rows["public"], rows["candidate"])):
        if i in large_outcomes:
            # The Jint resource limit can reject the same bounded body depending
            # on process allocation history. Verify the native result and the
            # entire request separately from this observed public-state variation.
            state = large_outcomes[i]
            large_states[i] = [reference["result"]["state"], candidate["result"]["state"]]
            expected = rows["public"][0]["result"] if state == "Ready" else next(
                item["result"] for item in rows["public"] if item["result"].get("state") == "NeedsAuth")
            if candidate["result"] != expected or reference["result"]["state"] not in (state, "Error"):
                differences.append(i)
            elif reference["result"]["state"] == state and reference["result"] != expected:
                differences.append(i)
            elif {k: v for k, v in reference.items() if k != "result"} != {k: v for k, v in candidate.items() if k != "result"}:
                differences.append(i)
        elif reference != candidate:
            differences.append(i)
    metrics = {side: [] for side in programs}
    for pair in range(7):
        for side in (list(programs) if pair % 2 == 0 else reversed(programs)):
            samples = run(programs[side], [cases[0]] * 15)
            assert all(observation(x) == rows["public"][0] for x in samples)
            metrics[side].append({"firstMs": samples[0]["ms"], "firstBytes": samples[0]["bytes"],
                                  "warmMs": statistics.median(x["ms"] for x in samples[1:]),
                                  "warmBytes": statistics.median(x["bytes"] for x in samples[1:])})
    assert rows["public"][0]["result"]["state"] == "Ready" and rows["public"][0]["Calls"] == 1
    result = {"count": len(cases), "differences": differences, "boundedLargeStates": large_states,
              "sampleDifferences": [{"case": i, **{s: r[i] for s, r in rows.items()}} for i in differences[:5]],
              "sha256": {s: hashlib.sha256(json.dumps(r, sort_keys=True).encode()).hexdigest() for s, r in rows.items()},
              "cost": metrics, "medians": {s: {k: statistics.median(row[k] for row in a) for k in a[0]}
                                          for s, a in metrics.items()}}
    if fallback is not None:
        result["previousBridge"] = fallback
    args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    assert not differences, differences
