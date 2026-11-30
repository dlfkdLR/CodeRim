"""Differential checks on synthetic Codex headers and the per-source importer."""

import base64
import hashlib
import itertools
import json
import subprocess


def compare(binaries, directory, env):
    def encode(value):
        return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()

    date = "2026-02-03T12:04:07.1234567+09:00"
    valid = {"type": "session_meta", "timestamp": date, "payload": {"id": "one"}}
    task = {"type": "event_msg", "timestamp": date, "ordinal": 31, "payload": {"type": "task_started", "started_at": 1770003000}}
    ignored = encode({"type": "response_item", "payload": {"type": "message", "content": []}})
    rows = [b"", b"null", b'[{"type":"session_meta"}]', ignored]
    values = [None, "", 4, 0, -1, 1_000_000_000_000, 1_000_000_000_001, 253_402_300_800,
              0.125, [], {}, "0", "01", "999999999999", "🧑‍💻", "e\u0301", "a" * 256, "b" * 257,
              "x\x00y", "  ", date, "2024-02-29", "2026-02-29", "Sat, 01 Nov 2025 10:31:12 GMT"]
    for base in (valid, task):
        for key in ("timestamp", "ordinal", "id", "parent_thread_id", "forked_from_id", "started_at", "subagent_history_start_ordinal"):
            for value in values:
                row = dict(base, payload=dict(base["payload"]))
                dest = row if key in ("timestamp", "ordinal") else row["payload"]
                dest[key] = value
                rows.append(encode(row))
    rows.extend([b'{"type":"session_meta","payload":{"id":"a","id":"b"}}', b'{"type":"task_started","type":"other"}',
                 b'{"type":"session_meta","payload":{"id":"\\ud800"}}', b'{"type":"session_meta","payload":{"id":"ok","unused":"\\ud800"}}',
                 b'{"type":"session_meta","payload":{"id":"bad\xff"}}', b'{"type":"session_meta","payload":{"id":null},"extension":[]}',
                 b'{"type":"session_meta","payload":{"id":"a"},"unused":' + 65 * b"[" + 65 * b"]" + b"}"])
    rows.extend(encode(valid).rjust(width, b" ") for width in (191, 192, 193, 8191, 8192, 8193))
    rows.extend(encode(task).ljust(width, b" ") for width in (191, 192, 193, 8191, 8192, 8193))
    ordinary = [encode(valid), encode(task), encode(dict(valid, payload=dict(id="child", parent_thread_id="parent", subagent_history_start_ordinal=5)))]
    fallback = [encode(dict(valid, payload=dict(id="한국어"))), encode(dict(task, ordinal="031")), ignored]
    b64 = lambda v: base64.b64encode(v).decode()
    query = directory / "header-query.json"
    query.write_text(json.dumps({"Rows": list(map(b64, rows)), "CostRows": {
        name:list(map(b64, records)) for name, records in
        [("ordinary", ordinary), ("mixed", ordinary + fallback), ("fallback", fallback), ("unrelated", [ignored])]
    }}), encoding="utf8")
    samples = {key:[] for key in binaries}
    reference = None
    checksums = None
    orders = list(itertools.permutations(binaries))
    for repeat in range(6):
        for side in orders[repeat % len(orders)]:
            result = json.loads(subprocess.check_output(["dotnet", binaries[side], "--headers", query], env=env))
            assert result["loaded"] == (side != "public"), side
            assert reference is None or reference == result["states"], (side, "header or persisted usage differed",
                next((i for i, (a, b) in enumerate(zip(reference or [], result["states"])) if a != b), None))
            reference = result["states"]
            folded = {k:v["checksum"] for k,v in result["costs"].items()}
            assert checksums is None or checksums == folded, (side, "header benchmark checksum")
            checksums = folded
            samples[side].append(result["costs"])
    return {"rows":len(rows), "orderedDigest": hashlib.sha256(json.dumps(reference, sort_keys=True).encode()).hexdigest(), "samples":samples}
