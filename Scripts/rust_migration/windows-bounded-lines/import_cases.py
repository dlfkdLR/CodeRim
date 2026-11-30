"""Compare complete/partial reads, frozen prefix digests and actual imported accounting rows."""
import hashlib
import json
import subprocess


def compare(binaries, directory, dotnet, env):
    directory.mkdir()

    def line(obj):
        return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"

    header = line(dict(type="session_meta", payload=dict(id="bounded-fixture", model="gpt-5", cwd=r"C:\fixture\work")))

    def codex(i):
        def usage(n):
            return dict(input_tokens=17*n, cached_input_tokens=3*n, output_tokens=5*n)
        return line(dict(type="event_msg", ordinal=i, timestamp=f"2026-01-16T12:{i//60:02d}:{i%60:02d}Z",
                         payload=dict(type="token_count", info=dict(last_token_usage=usage(1), total_token_usage=usage(i+1)))))

    def claude(i):
        return line(dict(type="assistant", sessionId="synthetic", timestamp="2026-05-01T03:04:05Z",
                         message=dict(role="assistant", id="turn-"+str(i), model="claude-test",
                                      usage=dict(input_tokens=17, output_tokens=6))))

    ignored = line(dict(type="response_item", payload=dict(type="message", message="generated " * 114)))
    fixtures = {
        "codex-empty": b"", "codex-short": header + codex(0),
        "codex-regular": header + b"".join(codex(i) for i in range(920)),
        "claude-regular": b"".join(claude(i) for i in range(1250)),
        "codex-ignored": ignored * 1024 + header + codex(0),
        "codex-crlf": (header + codex(0) + b"\n").replace(b"\n", b"\r\n"),
        "codex-boundary-oversize": b" " * 1048577 + b"\n" + header + codex(0),
        "codex-boundary-split": header + b" " * (65536 - len(header) - 13) + codex(0) + codex(1)[:-1],
    }
    for name, source in fixtures.items():
        (directory / (name + ".jsonl")).write_bytes(source)
    states = None
    timings = {key: [] for key in binaries}
    sides = list(binaries)
    for shift in range(len(sides)):
        for side in sides[shift:] + sides[:shift]:
            run = json.loads(subprocess.check_output([dotnet, binaries[side], "import", directory], env=env))
            assert states is None or run["states"] == states, (side, "frozen import mismatch")
            states = run["states"]
            timings[side].append(run["costs"])
    assert states["codex-regular"][0]["count"] == 920 and states["claude-regular"][0]["count"] == 1250
    assert all(rows[0]["prefix"].lower() == hashlib.sha256(fixtures[name]).hexdigest()
               for name, rows in states.items())
    assert states["codex-boundary-oversize"][0]["Partial"] and states["codex-boundary-split"][0]["Partial"]
    return dict(sha256=hashlib.sha256(json.dumps(states, sort_keys=True, separators=(",", ":")).encode()).hexdigest(),
                records={name: rows[0]["count"] for name, rows in states.items()},
                cases=sum(len(rows) for rows in states.values()), timing=timings)
