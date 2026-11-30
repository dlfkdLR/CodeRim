#!/usr/bin/env python3
"""Compare real Windows activity readers on bounded, appended and rewritten transcript files."""

import argparse
import base64
import hashlib
import json
import os
import random
import statistics
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
STAMP = "2024-09-16T12:34:56+00:00"


def step(label, data=b"", *, append=False, repeat=1, age=0, cancel=False):
    if isinstance(data, str):
        data = data.encode()
    return {
        "Label": label,
        "Append": append,
        "Data": base64.b64encode(data).decode(),
        "Repeat": repeat,
        "AgeSeconds": age,
        "Cancel": cancel,
    }


def line(message, **extra):
    return (
        json.dumps(
            {"timestamp": STAMP, **message, **extra},
            separators=(",", ":"),
            ensure_ascii=False,
        )
        + "\n"
    )


def provider_histories(claude, rng):
    idle_codex = line({"type": "event_msg", "payload": {"type": "task_complete"}})
    busy_codex = line({"type": "event_msg", "payload": {"type": "task_started"}})
    user = line({"type": "user", "message": {"content": "yes"}})
    assistant = line({"type": "assistant", "message": {"stop_reason": "end_turn"}})
    category = []
    prefix = "claude" if claude else "codex"
    busy, idle = (user, assistant) if claude else (busy_codex, idle_codex)

    def case(name, *steps):
        category.append({"Name": f"{prefix}-{name}", "Claude": claude, "Steps": steps})

    case(
        "updates",
        step("empty"),
        step("incomplete", busy[:-1], append=True),
        step("complete", "\n", append=True),
        step("unchanged", append=True),
        step("append", idle, append=True),
        step("rewrite-same-length", busy),
        step("truncate"),
        step("regrow", idle, append=True),
        step("stale", append=True, age=-21601),
        step("canceled", append=True, cancel=True),
    )
    case(
        "oversized",
        step("begin", busy),
        step("huge-incomplete", b"x" * 8192, append=True, repeat=140),
        step("huge-complete", "\n", append=True),
        step("after", idle, append=True),
    )
    # Reverse block cuts through every part of the newest and oldest eligible lines.
    for distance in [-65536, -257, -1, 0, 1, 16, 1024, 65535]:
        n = 65536 + distance
        case(
            f"straddle-{n}",
            step("seed", busy + idle),
            step("suffix", b"x" * n + b"\n", append=True),
            step("fresh", busy, append=True),
        )
    for length in [1048575, 1048576, 1048577]:
        body = idle.rstrip("\n").encode()
        sized = body + b" " * (length - len(body)) + b"\n"
        case(
            f"limit-{length}",
            step("one", busy),
            step("boundary", sized, append=True),
        )
    samples = [
        b"\xff\xfe\xfa\n",
        b"null\n",
        b"{}\n",
        b'{"type":42}\n',
        b'"junk"\n',
        line({"type": "session_meta", "payload": {"id": "session-\uac70\uac04"}}),
        line(
            {
                "type": "user",
                "message": {"content": "[Request interrupted by user rest"},
            }
        ),
        line(
            {
                "type": "user",
                "message": {"content": [{"text": "[Request interrupted by user…"}]},
            }
        ),
        line(
            {"type": "assistant", "message": {"stop_reason": "tool_use"}},
            isSidechain=True,
        ),
        line({"type": "system", "subtype": "turn_duration"}),
        line({"type": "continued-in"}),
        busy.replace('"type"', r'"t\u0079pe"'),
        idle.replace('"timestamp"', r'"timest\u0061mp"'),
        busy.replace(STAMP, "2024-09-16T14:34:56+02:00"),
        busy.replace(STAMP, "not a date"),
        idle.replace(STAMP, "2024-09-16T12:36:00Z"),
        busy[:-1] + "\r\n",
        line(
            {
                "type": "noise",
                "payload": {"type": "task_started"},
                "detail": "event_msg",
            }
        ),
        busy[:-1] + "\x00\n",
        '{"type":"\\uD800","timestamp":"' + STAMP + '"}\n',
    ]
    for index in range(48):
        selected = [rng.choice(samples) for _ in range(rng.randrange(1, 24))]
        data = b"".join(x.encode() if isinstance(x, str) else x for x in selected)
        case(
            f"mix-{index}",
            step("prefix", busy),
            step("new", data, append=True),
            step("reset", data),
        )
    noise = line(
        {"type": "telemetry", "payload": {"type": "notice", "message": "unchanged"}}
    )
    for copies in [4, 100, 5000, 30000]:
        case(
            f"timing-{copies}",
            step("start", busy),
            step("noise", noise, append=True, repeat=copies),
            step("hot", append=True),
            step("new-boundary", idle, append=True),
        )
    return category


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--reference-source", type=Path, required=True)
    p.add_argument("--previous-source", type=Path)
    p.add_argument("--unconditional-source", type=Path)
    p.add_argument("--library", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--samples", type=int, default=5)
    p.add_argument("--cold-samples", type=int, default=12)
    args = p.parse_args()
    if min(args.samples, args.cold_samples) < 1:
        p.error("Sample counts must be positive")
    env = {
        **os.environ,
        "DOTNET_CLI_TELEMETRY_OPTOUT": "1",
        "DOTNET_TieredCompilation": "0",
        "TZ": "UTC",
    }
    report = {
        "runtime": "native .NET host; synthetic files and explicit UTC clock",
        "samples": args.samples,
        "coldSamples": args.cold_samples,
    }
    with tempfile.TemporaryDirectory(prefix="coderim-activity-tail-") as tmp:
        folder = Path(tmp)
        fixture = folder / "scenarios.json"
        rng = random.Random(408607)
        corpus = provider_histories(False, rng) + provider_histories(True, rng)
        fixture.write_text(json.dumps(corpus))
        sides = {}
        sources = {"legacy": args.reference_source.resolve()}
        if args.previous_source:
            sources["previous"] = args.previous_source.resolve()
        if args.unconditional_source:
            sources["unconditional"] = args.unconditional_source.resolve()
        sources["rust"] = ROOT
        report["sourceSha256"] = {
            side: hashlib.sha256(
                (
                    src / "Windows/src/CodeRim.Core/Services/ActivityReader.cs"
                ).read_bytes()
            ).hexdigest()
            for side, src in sources.items()
        }
        report["librarySha256"] = hashlib.sha256(args.library.read_bytes()).hexdigest()
        for side, src in sources.items():
            out = folder / side
            cmd = [
                "dotnet",
                "build",
                HERE / "TailProbe.csproj",
                "-c",
                "Release",
                "-m:1",
                "--artifacts-path",
                out,
                "-p:CodeRimSource=" + str(src),
            ]
            if side != "legacy":
                cmd.extend(
                    [
                        "-p:CodeRimRustAccounting=true",
                        "-p:CodeRimRustAccountingLibrary="
                        + str(args.library.resolve(strict=True)),
                    ]
                )
            subprocess.run(cmd, check=True, env=env)
            sides[side] = out / "bin/TailProbe/release/TailProbe.dll"
        fixtures = {"all": fixture}
        for provider in ("codex", "claude"):
            first = next(s for s in corpus if s["Name"] == provider + "-timing-4")
            cold = folder / (provider + "-cold.json")
            cold.write_text(json.dumps([{**first, "Steps": first["Steps"][:1]}]))
            fixtures[provider + "-cold"] = cold
        small = folder / "claude-small-only.json"
        first = next(s for s in corpus if s["Name"] == "claude-timing-4")
        small.write_text(
            json.dumps([{**first, "Name": f"small-{number}"} for number in range(128)])
        )
        fixtures["claude-small-only"] = small
        expected = {}
        times = {}
        metrics = {}
        native_load = {}
        sides_in_order = list(sides)
        for sample in range(max(args.samples, args.cold_samples)):
            rotation = (sample // 2) % len(sides)
            order = sides_in_order[rotation:] + sides_in_order[:rotation]
            if sample % 2:
                order.reverse()
            for side in order:
                for cohort, data in fixtures.items():
                    if sample >= (
                        args.cold_samples if cohort.endswith("-cold") else args.samples
                    ):
                        continue
                    raw = subprocess.check_output(
                        ["dotnet", sides[side], data, folder / "profile"], env=env
                    )
                    rows = json.loads(raw)
                    loads = []
                    batch = []
                    for row in rows:
                        ns = row.pop("ns", None)
                        allocated = row.pop("allocated", None)
                        loaded = (
                            row.pop("nativeBefore", None),
                            row.pop("nativeAfter", None),
                        )
                        if cohort != "all":
                            loads.append(loaded)
                        if (
                            cohort == "claude-cold"
                            and side == "rust"
                            and loaded != (False, False)
                        ):
                            raise ValueError(
                                "A small Claude transcript loaded the native bridge"
                            )
                        if (
                            side == "rust"
                            and row["Name"] == "claude-timing-30000"
                            and row["Label"] == "noise"
                            and loaded[1] is not True
                        ):
                            raise ValueError(
                                "The large Claude transcript never loaded the native bridge"
                            )
                        if cohort == "claude-small-only" and row["Name"] != "small-0":
                            batch.append((ns, allocated))
                        elif "-timing-" in row["Name"] and ns is not None:
                            key = (
                                cohort
                                if cohort != "all"
                                else row["Name"] + "/" + row["Label"]
                            )
                            times.setdefault(key, {}).setdefault(side, []).append(ns)
                            metrics.setdefault(key, {}).setdefault(side, []).append(
                                allocated
                            )
                    if (
                        cohort == "claude-small-only"
                        and side == "rust"
                        and (loads[0] != (False, False) or loads[-1][1] is not True)
                    ):
                        raise ValueError(
                            "Successive small transcripts failed to switch to the native reader"
                        )
                    if loads:
                        native_load.setdefault(cohort, {}).setdefault(side, []).append(
                            [loads[0][0], loads[-1][1]]
                        )
                    if batch:
                        times.setdefault(cohort, {}).setdefault(side, []).append(
                            statistics.median(n for n, _ in batch)
                        )
                        metrics.setdefault(cohort, {}).setdefault(side, []).append(
                            statistics.median(b for _, b in batch)
                        )
                    previous = expected.setdefault(cohort, rows)
                    if rows != previous:
                        raise ValueError(
                            f"{side} {cohort} sample {sample} differs from the public reader"
                        )
        observations = expected["all"]
        report.update(
            scenarios=len(corpus),
            operations=len(observations),
            outputSha256=hashlib.sha256(
                json.dumps(observations, sort_keys=True).encode()
            ).hexdigest(),
            exceptions=sum(bool(r.get("error")) for r in observations),
            firstCallNativeLoad=native_load,
            timed={
                key: {
                    side: {
                        "medianNs": statistics.median(v),
                        "managedBytes": statistics.median(metrics[key][side]),
                        "nsSamples": v,
                    }
                    for side, v in value.items()
                }
                for key, value in times.items()
            },
        )
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(
        f"{report['scenarios']} source histories, {report['operations']} identical observations"
    )


if __name__ == "__main__":
    main()
