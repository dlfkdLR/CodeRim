"""Compare direct turn classification and real retained file reads using synthetic transcripts."""

import argparse
import base64
import datetime as dt
import hashlib
import itertools
import json
import os
import platform
import random
import statistics
import subprocess
import tempfile
from pathlib import Path

import header_cases
import event_key_cases
import source_context_cases

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--reference-source", type=Path, required=True)
parser.add_argument("--previous-source", type=Path)
parser.add_argument("--library", type=Path, required=True)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
reference = args.reference_source.resolve()
candidate = here.parents[2]
library = args.library.resolve()
env = dict(os.environ, DOTNET_CLI_TELEMETRY_OPTOUT="1", TZ="UTC")
now = dt.datetime.now(dt.timezone.utc).replace(microsecond=0)
stamp = now.isoformat()
rng = random.Random(2046)
lines = []
normal = []
asbytes = lambda x: json.dumps(x, ensure_ascii=False, separators=(",", ":")).encode()
b64 = lambda b: base64.b64encode(b).decode()
for k in ["user", "assistant", "system", "continued-in", "event_msg", "tool_use", "bridge-session", None]:
    for date in [
        stamp,
        "2025-01-02",
        "2026-02-29T10:00:00Z",
        "2025-01-01T20:13:44.1234567-05:30",
        "Sat, 01 Nov 2025 10:31:12 GMT",
        "",
        None,
        62,
        "\x00",
        "あ" * 513,
        {},
    ]:
        for data in [
            None,
            23,
            {"content": []},
            {"content": "[Request interrupted by user]"},
            {"stop_reason": "tool_use"},
            {"content": "[Request interrupted by user" + "x" * 520},
            {"content": [12, {"text": "[Request interrupted by user]"}, {"text": None}]},
        ]:
            value = {
                "type": k,
                "timestamp": date,
                "message": data,
                "payload": {"type": rng.choice(["task_started", "task_complete", "turn_aborted", "x"])},
                "subtype": "turn_duration",
                "isSidechain": rng.choice([True, False, False]),
            }
            lines += [asbytes(value)]
for _ in range(120):
    row = rng.choice(lines)
    lines.extend(
        [
            row.replace(b'"type":', b'"type":"x","type":', 1),
            row[: -rng.randrange(1, 8)],
            row.replace(b'"type":', b'"t\\u0079pe":', 1),
        ]
    )
lines.extend(
    [
        b"{",
        b"[]",
        b'""',
        b"null",
        b"5",
        b"{}",
        b"",
        b"\xff",
        b'{"type":"assistant","timestamp":"\\ud800"}',
        b'{"type":"user"}',
        b'{"type":"user","message":{}}',
        b'{"type":"user","message":false}',
        b'{"type":"assistant","timestamp":"x","other":' + b"[" * 65 + b"]" * 65 + b"}",
        b" " * 1048577,
    ]
)
for i in range(1300):
    k = i % 6
    r = (
        {
            "type": "assistant",
            "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "name": "fixture"}]},
        }
        if k == 0
        else {
            "type": "user",
            "message": {
                "content": [{"type": "text", "text": "[Request interrupted by user]" if i % 5 else "fixture"}]
            },
        }
        if k == 1
        else {
            "type": "event_msg",
            "payload": {"type": ["task_started", "task_complete", "turn_aborted"][i % 3]},
        }
        if k < 5
        else {"type": "system", "subtype": "turn_duration"}
    )
    r["timestamp"] = stamp
    normal.append(asbytes(r))


def steps():
    all = []
    for provider in ["codex", "claude"]:
        start = (
            asbytes({"type": "event_msg", "payload": {"type": "task_started"}, "timestamp": stamp})
            if provider == "codex"
            else asbytes({"type": "assistant", "message": {"stop_reason": "tool_use"}, "timestamp": stamp})
        )
        end = (
            asbytes({"type": "event_msg", "payload": {"type": "task_complete"}, "timestamp": stamp})
            if provider == "codex"
            else asbytes({"type": "assistant", "message": {"stop_reason": "end_turn"}, "timestamp": stamp})
        )
        noise = b'{"type":"unrelated","text":"fixture"}\n'
        plan = [
            ("write", noise * 200 + start + b"\n"),
            ("poll", b""),
            ("append", end[: len(end) // 2]),
            ("append", end[len(end) // 2 :] + b"\n"),
            ("append", b"malformed\n"),
            ("write", end + b"\n" + start + b"\n"),
            ("append", b"\n" + b"a" * (1048576 + 3) + b"\n" + end + b"\n"),
            ("delete", b""),
            ("write", start + b"\n"),
        ]
        all.extend(dict(Provider=provider, Action=k, Data=b64(v)) for k, v in plan)
    return all


def metadata_steps(directory):
    guid = "117a6637-2106-48d8-a831-f28062387bfb"
    filename = "rollout-" + guid.upper() + ".jsonl"
    bare = "session-header-no-uuid.jsonl"
    event = asbytes({"type": "event_msg", "payload": {"type": "task_started"}, "timestamp": stamp}) + b"\n"
    meta = lambda i: asbytes({"type": "session_meta", "payload": {"id": i}})
    header = meta("first")
    next_header = meta("later") + b"\n"
    timeline = []
    owners = []

    def add(body, owner, action="write", name=filename):
        timeline.append(dict(Provider="codex", Name=name, Action=action, Data=b64(body)))
        owners.append(owner)

    for position in (0, 1, 40, 4095, 4096, 4097, 65535, 65536, 65537, 69631, 69632, 69633):
        add(b" " * position + header + b"\r\n" + next_header + event, "first")
    for width in (1048575, 1048576, 1048577):
        add(header.ljust(width, b" ") + b"\n" + next_header + event, "first" if width <= 1048576 else "later")
    for value in ("", None, 5, [], "a\0b", "a" * 257, "x" * 256, "مستودع", "세션😀", " ", guid.upper()):
        expected = value if isinstance(value, str) and 0 < len(value) <= 256 and "\0" not in value else guid
        add(meta(value) + b"\n" + next_header + event, expected)
    for false_match in (
        b'{"type":"other","text":"session_meta"}',
        b'{"type":"session_meta","payload":null}',
        b'{"type":"session_meta"',
        b'{"type":"session_meta","type":"other","payload":{"id":"wrong"}}',
        b'{"type":"session\\u005fmeta","payload":{"id":"skipped"}}',
        b'\xff"session_meta"',
    ):
        add(false_match + b"\n" + next_header + event, "later")
    add(b'{"type":"session_meta","payload":{"id":"old","id":"new"}}\n' + event, "new")
    add(event + header, str(directory / bare), name=bare)
    add(b"\n", "first", action="append", name=bare)
    add(event + meta("other") + b"\n", "other", name=bare)
    add(b"", "other", action="poll", name=bare)
    add(b"", "cancelled", action="cancel", name=bare)
    add(b"", "other", action="poll", name=bare)
    add(event, guid)
    add(b"", None, action="delete")
    add(event, guid)
    return timeline, owners


def verify_metadata(states, owners):
    assert len(states) == len(owners)
    for index, (state, owner) in enumerate(zip(states, owners)):
        if owner == "cancelled":
            assert state == {"error": "OperationCanceledException"}, (index, state)
        else:
            assert state["CodexThreadId"] == owner, (index, state, owner)
            expected_hash = hashlib.sha256(owner.encode("utf8")).hexdigest().upper() if owner else None
            assert state["UsageSessionId"] == expected_hash, (index, state, owner)


def benchmarks():
    result = []
    for provider in ["claude", "codex"]:
        metadata = (
            asbytes({"type": "session_meta", "payload": {"id": "1244c9c9-abf0-478e-a4d2-90e402761584"}})
            + b"\n"
            if provider == "codex"
            else b""
        )
        record = (
            asbytes(
                {"type": "assistant", "timestamp": stamp, "message": {"stop_reason": "tool_use"}}
                if provider == "claude"
                else {"type": "event_msg", "timestamp": stamp, "payload": {"type": "task_started"}}
            )
            + b"\n"
        )
        noise = b'{"type":"progress","text":"fixture"}\n'
        for k in [1, 2200]:
            data = metadata + noise * k + record
            result.append(
                {"Provider": provider, "Bytes": len(data), "Data": b64(data), "Append": b64(record)}
            )
    return result


sources = [("public", reference)]
if args.previous_source:
    sources.append(("previous", args.previous_source.resolve()))
sources.append(("candidate", candidate))

report = {
    "system": platform.system(),
    "architecture": platform.machine(),
    "source": {
        s: subprocess.check_output(["git", "-C", p, "rev-parse", "HEAD"], text=True).strip()
        for s, p in sources
    },
    "shapes": {},
}
with tempfile.TemporaryDirectory(
    prefix="coderim-turn-records-", dir=Path(tempfile.gettempdir()).resolve()
) as folder:
    e = Path(folder)
    binaries = {}
    for side, path in sources:
        out = e / ("build-" + side)
        cmd = [
            "dotnet",
            "build",
            here / "TurnRecords.csproj",
            "-c",
            "Release",
            "-m:1",
            "-p:NuGetAudit=false",
            "-p:CodeRimSource=" + str(path),
            "--artifacts-path",
            out,
        ]
        if side != "public":
            cmd += ["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(library)]
        subprocess.run(cmd, env=env, check=True)
        binaries[side] = out / "bin/TurnRecords/release/CodeRim.Core.Tests.dll"
    files = e / "files"
    files.mkdir()
    (files / "load.jsonl").write_bytes(
        b'{"x":0}\n' * 1000
        + asbytes({"type": "assistant", "timestamp": stamp, "message": {"stop_reason": "tool_use"}})
        + b"\n"
    )
    fingerprints = {}
    for side, binary in binaries.items():
        run = json.loads(subprocess.check_output(["dotnet", binary, "--fingerprint", files], env=env))
        assert run["loaded"] == (side != "public")
        fingerprints[side] = run
        for key in ["entries", "outcomes", "digest"]:
            assert run[key] == fingerprints["public"][key], (side, key)
    report["fingerprints"] = fingerprints
    report["parsedHeaders"] = header_cases.compare(binaries, files, env)
    report["eventKeys"] = event_key_cases.compare(binaries, files, env)
    report["sourceContext"] = source_context_cases.compare(binaries, files, env)
    header_steps, header_owners = metadata_steps(files)
    for shape, data, passes, fs, bc, load, n in [
        ("compat", lines, 1, steps(), [], True, 1),
        ("metadata", [], 1, header_steps, [], True, 1),
        ("typical", normal, 9, [], [], True, 6),
        ("real-files", [], 1, [], benchmarks(), False, 12),
    ]:
        ss = {s: [] for s in binaries}
        expected = None
        job = e / "query.json"
        job.write_text(
            json.dumps(
                {
                    "Directory": str(files),
                    "Load": load,
                    "Now": stamp,
                    "Lines": list(map(b64, data)),
                    "Passes": passes,
                    "FileSteps": fs,
                    "Benchmarks": bc,
                }
            ),
            encoding="utf8",
        )
        orders = list(itertools.permutations(binaries))
        for i in range(n):
            for side in orders[i % len(orders)]:
                r = json.loads(subprocess.check_output(["dotnet", binaries[side], job], env=env))
                assert r["loaded"] == (side != "public")
                if shape == "metadata":
                    verify_metadata(r["fileStates"], header_owners)
                results = [
                    r["states"],
                    r["fileStates"],
                    [
                        {k: v for k, v in x.items() if k not in ("elapsedUs", "allocated")}
                        for x in r["fileCosts"]
                    ],
                ]
                assert expected is None or expected == results, (shape, side, "released outcomes differed")
                expected = results
                ss[side].append({"calls": r["samples"], "files": r["fileCosts"]})
        report["shapes"][shape] = {
            "processesPerSide": n,
            "lines": len(data),
            "returned": len(expected[0]),
            "fileStates": len(expected[1]),
            "fileReads": len(expected[2]),
            "digest": hashlib.sha256(json.dumps(expected).encode()).hexdigest(),
            "samples": ss,
        }
        args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
