#!/usr/bin/env python3
"""Differential of the complete production Codex source ledger, including reopen and load failures."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import base64
import hashlib
import importlib.util
import itertools
import json
from pathlib import Path
import random
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("selection", HERE.parent / "import-selection/check.py")
selection = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(selection)
STAMP = 1787788800
EMPTY = {"quality": "exact"}
MAX = 2**63 - 1


def row(kind, payload, ordinal=None, sec=0):
    stamp = f"2026-08-27T00:00:{sec:02d}.750Z" if sec is not None else None
    value = {"type": kind, "payload": payload, "timestamp": stamp}
    if ordinal is not None:
        value["ordinal"] = ordinal
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode()


def meta(**extra):
    return row("session_meta", {"id": "child", "model": " GPt-5.5 ", "cwd": "/tmp/가/./leaf", **extra})


def usage(n, cached=0, written=None, output=1):
    value = {"input_tokens": n, "cached_input_tokens": cached, "output_tokens": output}
    if written is not None:
        value["cache_write_input_tokens"] = written
    return value


def token(cumulative, last=None, ordinal=None, sec=0):
    return row("event_msg", {"type": "token_count", "info": {
        "last_token_usage": last, "total_token_usage": cumulative}}, ordinal, sec)


def seed(n, *, cached=1, written=None, output=1, sec=0):
    return {"high": {"inputTokens": n, "cachedInputTokens": cached, "cacheWriteInputTokens": written,
                     "outputTokens": output}, "observed": STAMP + sec + .75, "quality": "partial"}


def scenario(rows, **settings):
    return {"rows": [base64.b64encode(r).decode() for r in rows], "initial": EMPTY, "loaded": EMPTY,
            "images": 0, "startOffset": 0, "failFirstLoad": False, **settings}


def image(ordinal=None, sec=1):
    return row("response_item", {"type": "message", "role": "user", "content": [{"type": "input_image"}]*2}, ordinal, sec)


def task(ordinal, started):
    return row("event_msg", {"type": "task_started", "started_at": started}, ordinal)


def fixtures():
    valid, restored = [], []
    contexts = [row("turn_context", {"model": " GPT-5.2 ", "cwd": "/tmp/가//two"}),
                row("turn_context", {"model": "!", "cwd": None})]
    increments = [token(usage(4), usage(4), 0), token(usage(4), usage(1), 1),
                  token(None, usage(8), 2), token(usage(272_005), usage(272_001), 3, 1),
                  token(usage(544_007, 1, 2), usage(1), 4, 2), token(usage(4), usage(4), 5, 1),
                  token(usage(5, 7, 3), usage(1), 6, 3), token(usage(1), None, None, 4),
                  token(None, None, 8, 3), token(None, None, 9, None)]
    lineage = [meta(), meta(forked_from_id="origin"), meta(parent_thread_id="parent"),
               meta(parent_thread_id="parent", subagent_history_start_ordinal=3), meta(subagent_history_start_ordinal=0),
               meta(id=None, subagent_history_start_ordinal=MAX)]
    for metadata, cutoff, resume in itertools.product(lineage, [None, STAMP + .75, STAMP + 2.76], [None, 5]):
        rows = [metadata, image(None, 0), increments[0], task(0, STAMP - .01), *contexts,
                task(None, STAMP + .01), *increments[1:5], image(3), image(4, 3), meta(id="late"),
                *increments[5:], task(5, None), image(9, 4)]
        valid.append(scenario(rows, cutoff=cutoff, resumeAt=resume))
    for start, prior, fail, saturated in itertools.product([0, 41], [None, hashlib.sha256(b"child").hexdigest()],
                                                         [True, False], [MAX-1, 0]):
        valid.append(scenario([meta(), image(), *increments, *contexts], startOffset=start, previousID=prior,
                              loaded=seed(9), initial=seed(4), failFirstLoad=fail, images=saturated))
    rng = random.Random(5679012)
    for idx in range(64):
        rows = [rng.choice(lineage)]
        for _ in range(28):
            numbers = [None, 0, 1, 12, 272_000, 272_001, MAX-12, MAX]
            def sample():
                n = rng.choice(numbers)
                return usage(n, rng.choice([0, 1, 12]), rng.choice([None, 0, 1, 17]), rng.randrange(5)) if n is not None else None
            ord_ = rng.choice([None, 0, 1, 3, 4, MAX])
            t = rng.randrange(8)
            rows.append(rng.choice([token(sample(), sample(), ord_, t), token(sample(), sample(), ord_, t),
                                    image(ord_, t), task(ord_, STAMP + rng.randrange(-2, 3)), rng.choice(lineage),
                                    rng.choice(contexts), b'{"message":"ordinary"}']))
        valid.append(scenario(rows, resumeAt=idx % 27, cutoff=STAMP+2 if idx % 3 else None))
    # The Rust decoder delegates noncanonical grammar and out-of-range civil dates.
    # Force those paths through the same importer and compare the resulting retained state.
    base = token(usage(10), usage(10), 1).decode()
    for stamp in ["1969-12-31T23:59:59Z", "2100-01-01T00:00:00Z", "2026-08-27T00:00:00+14:00",
                  "2026-08-27T00:00:00.123456789Z", "2026-08-27T00:00:00.123456789012Z", "bad-date"]:
        text = base.replace("2026-08-27T00:00:00.750Z", stamp)
        unknown = json.loads(text)
        unknown["extra_field"] = "유니코드"
        rows = [meta(), text.encode(), json.dumps(unknown).encode(), text.replace("00:", r"\u0030\u0030:").encode(),
                base.encode(), image(3, 1), token(None, None, 9, None)]
        valid.append(scenario(rows, resumeAt=4))
    for damaged, inherited, cutoff, reopen in itertools.product(
            [seed(-1), seed(1, cached=-1), seed(2, written=-1), seed(2, output=-1)],
            [False, True], [None, STAMP+2.75], [None, 4]):
        metadata = meta(subagent_history_start_ordinal=2) if inherited else meta()
        rows = [metadata, token(usage(5), usage(5), 1, 0), token(usage(7), usage(2), 2, 1),
                token(None, usage(10), 4, 1), token(usage(8), None, 5, 3), token(usage(12), usage(4), 6, 4)]
        restored.append(scenario(rows, loaded=damaged, cutoff=cutoff, resumeAt=reopen))
    return valid, restored


def workloads():
    rows = [token(usage(i, i//4, i//8, i//2), usage(1), i, 1) for i in range(1, 3001)]
    duplicate = [token(usage(37), usage(1), 1, 1)] * 3000
    return {
        "incremental": scenario([meta(), *rows]),
        "duplicates": scenario([meta(), *duplicate]),
        "inherited": scenario([meta(parent_thread_id="parent", subagent_history_start_ordinal=1500), *rows]),
        "cutoff": scenario([meta(), *rows], cutoff=STAMP + 1.75),
        "mixed": scenario([meta(), *(r for i, t in enumerate(rows) for r in (
            image(i) if i % 4 == 0 else task(i, STAMP), t))]),
    }


def execute(exe, fixtures, path, mode):
    path.write_text(json.dumps(fixtures, separators=(",", ":")))
    return json.loads(subprocess.check_output([exe, path, mode]))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--arch", choices=("arm64", "x86_64"), required=True)
    p.add_argument("--archive", type=Path, required=True)
    p.add_argument("--previous-source", type=Path, required=True)
    p.add_argument("--previous-archive", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--benchmark", action="store_true")
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-ledger-") as path:
        work = Path(path)
        # Each compiler stages its own inputs. Resolve in reference order and
        # join both workers before comparing outputs or taking timings.
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = {name: pool.submit(selection.build, work/name, args.arch, archive,
                                      source_root=root, driver=HERE/"main.swift")
                    for name, root, archive in [("published", selection.ROOT, None),
                        ("previous", args.previous_source.resolve(), args.previous_archive.resolve()),
                        ("candidate", selection.ROOT, args.archive.resolve())]}
            binaries = {name: job.result() for name, job in jobs.items()}
        report = exercise(binaries, work, args.benchmark)
        args.output.write_text(json.dumps(report, indent=2) + "\n")


def exercise(binaries, work, benchmark):
    valid, restored = fixtures()
    report = {}
    for label, fixtures_, keys in [("compatible", valid, list(binaries)), ("damaged", restored, ["previous", "candidate"])]:
        results = {k: execute(binaries[k], fixtures_, work/"input.json", "compare") for k in keys}
        expected = results[keys[0]]
        for k, observations in results.items():
            for index, (left, right) in enumerate(zip(expected, observations, strict=True)):
                for line, (ref, actual) in enumerate(zip(left, right, strict=True)):
                    if ref != actual:
                        raise ValueError(f"{label} fixture {index}, row {line}, {k}: " +
                                         str({v:(ref[v],actual[v]) for v in ref if ref[v]!=actual[v]}))
        snapshots = [s for run in expected for s in run]
        report[label] = {"references": keys, "scenarios": len(fixtures_), "rows": len(snapshots),
                         "events": sum(len(s["events"]) for s in snapshots), "evidence": sum(len(s["evidence"]) for s in snapshots),
                         "failedReads": sum(s["failed"] for s in snapshots),
                         "sha256": hashlib.sha256(json.dumps(expected, sort_keys=True).encode()).hexdigest()}
    if benchmark:
        report["workloads"] = measure(binaries, work)
    return report


def measure(binaries, work):
    results = {}
    for label, value in workloads().items():
        samples = {k: [] for k in binaries}
        last = None
        for i in range(7):
            for k in list(binaries)[::1 if i % 2 == 0 else -1]:
                snap = execute(binaries[k], [value], work/"input.json", "bench")[0][0]
                samples[k].append([snap.pop("wallNs")/1e6, snap.pop("cpuUs")/1e3])
                if last is not None and last != snap:
                    raise ValueError(f"{label} timed output changed")
                last = snap
        results[label] = {"rows": len(value["rows"]), "result": last, "samplesWallCpuMs": samples,
            "medianWallCpuMs": {k: list(map(statistics.median, zip(*v))) for k,v in samples.items()}}
    return results


if __name__ == "__main__":
    main()
