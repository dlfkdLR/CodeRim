#!/usr/bin/env python3
"""Compare the product's actual bounded source read loops on disposable files."""
import argparse
import hashlib
import json
from pathlib import Path
import random
import resource
import statistics
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PUBLISHED = "14c332b30fd35cd266b40a4f9384b4b065b63707"
PREVIOUS = "f1de3fdc"
COLLECTOR = "Sources/CodeRim/Sources/CodexUsageCollector.swift"
BLOCK = 256 * 1024
MAXIMUM = 4 * BLOCK


def source(path, ref=None):
    if ref is None:
        return (ROOT / path).read_text()
    return subprocess.check_output(["git", "show", ref + ":" + path], cwd=ROOT, text=True)


def build(out, variant, arch, archive, previous=PREVIOUS):
    """Keep file reads, filtering, offsets and stop order from the corresponding source.
    Replace the database/ledger observers with per-row and per-commit digests."""
    out.mkdir()
    ref = {"public": PUBLISHED, "previous": previous, "candidate": None}[variant]
    collector = source(COLLECTOR, ref)
    if variant == "candidate":
        start = collector.index("        var readOffset = startingOffset")
        body = collector[start:collector.index("        #else", start)]
        begin = body.index("                    try await commitSourceBatch(&session,")
        end = body.index("                case .end", begin)
        body = body[:begin] + "                    states.append(session.save(parsedFingerprintAccumulator))\n" + body[end:]
        body = body.replace("        #if CODERIM_RUST_ACCOUNTING\n", "")
        # The product now reports the start of the chunk after charging the read.
        hook = "try Self.afterSourceReadForTesting?(source.url, chunkStartOffset)"
        if body.count(hook) != 1:
            raise ValueError("Expected one post-read hook in the candidate loop")
        body = body.replace(hook, "precondition(chunkStartOffset == readOffset - Int64(count))")
    else:
        marker = "var lineBuffer" if variant == "public" else "var lineBreaks"
        start = collector.index("        " + marker)
        body = "        var completedLineCount = 0\n" + collector[start:collector.index("        var finalStat", start)]
        begin = body.index("                    fingerprintBytesRead +=")
        end = body.index("                    completedLineCount = 0", begin)
        body = body[:begin] + "                    states.append(session.save(parsedFingerprintAccumulator))\n" + body[end:]
        # Both historical collectors returned their byte count directly after this loop.
        body += "\n        result.processedBytes = readOffset - startingOffset\n"
    body = "\n".join(line for line in body.splitlines() if "Self.afterSourceReadForTesting" not in line)
    published_session = source("Sources/CodeRim/Sources/SourceImportSession.swift", PUBLISHED)
    start = published_session.index("        guard line.containsASCII")
    selection = published_session[start:published_session.index("else { return }", start) + len("else { return }")]
    main = out / "main.swift"
    main.write_text((HERE / "main.swift").read_text().replace("// RELEASE_SELECTION", selection)
                    .replace("// PRODUCT_LOOP", body))
    cmd = ["swiftc", "-swift-version", "6", "-O", "-whole-module-optimization", "-warnings-as-errors",
           "-target", arch + "-apple-macos14.0", str(main)]
    if variant != "public":
        cmd += ["-D", "CODERIM_RUST_ACCOUNTING", "-I", str(ROOT / "Rust/bridge/include")]
        file = "SourceLineBreaks" if variant == "previous" else "SourceImportStream"
        swift = out / (file + ".swift")
        swift.write_text(source("Sources/CodeRim/Sources/" + swift.name, ref))
        cmd += [str(swift), str(archive)]
    exe = out / "scan"
    subprocess.run([*cmd, "-o", str(exe)], check=True)
    return exe


def fixtures(root):
    marker = b'"token_count"'
    def with_marker(size, prefix=b"!", suffix=marker):
        return prefix + b"x" * (size - len(prefix) - len(suffix)) + suffix

    mixed = (b'"session_meta"\n' + (b"{} ignored\r\n" * 329 + b'!"token_count"\n') * 5 +
             (b'!"token_count"\n' + b'\n') * 580 + b'\xff"task_started"\nlast')
    patterns = {
        "mixed": mixed,
        "quarantined": with_marker(MAXIMUM + BLOCK + 15, b'!"type":"assistant"') + b'\n' + mixed,
        "valid-at-limit": with_marker(MAXIMUM) + b'\n' + with_marker(MAXIMUM + 1) + b'\n' + mixed,
        "oversize-tail": b'normal\n' + with_marker(MAXIMUM + BLOCK + 1, prefix=marker, suffix=b'x'),
        "newline-boundary": with_marker(BLOCK - 1) + b'\n' + with_marker(BLOCK) + b'\n\n' + mixed,
        "skip-to-end": b'z' * (BLOCK * 2) + b'\n' + mixed + b'\n',
        "dense": (b'!"token_count"\n' * 1_000 + b'\n' * 1_000) * 10,
        "silent": (b'{"text":"routine synthetic activity"}\n' * 10_000 + b'!"token_count"\n') * 9,
        "no-lf": b'a' * (MAXIMUM * 3 + 7),
        "empty": b'',
    }
    for name, data in patterns.items():
        (root / name).write_bytes(data)
    passes = []
    for name, data in patterns.items():
        for provider in ["codex", "claude"]:
            base = {"file": str(root / name), "provider": provider, "start": 0,
                    "skipping": False, "expired": False}
            for budget in {0, 1, BLOCK - 1, BLOCK, BLOCK + 1, MAXIMUM, MAXIMUM + 1, len(data) + 1}:
                passes.append({**base, "budget": budget})
            passes.append({**base, "budget": len(data) + 1, "expired": True})
            if data:
                passes.append({**base, "start": min(len(data), BLOCK), "budget": len(data) + 1, "skipping": True})
    rng = random.Random(47821)
    for _ in range(100):
        name = rng.choice(list(patterns))
        passes.append({"file": str(root / name), "provider": rng.choice(["claude", "codex"]),
                       "start": rng.randrange(len(patterns[name]) + 1), "skipping": rng.choice([True, False]),
                       "budget": rng.randrange(2 * MAXIMUM), "expired": rng.randrange(5) == 0})
    return passes


def call(exe, cases):
    return subprocess.check_output([exe], input=json.dumps(cases).encode())


def compare(bins, cases):
    baseline = json.loads(call(bins["public"], cases))
    for side in ["previous", "candidate"]:
        other = json.loads(call(bins[side], cases))
        for i, (a, b) in enumerate(zip(baseline, other, strict=True)):
            if a != b:
                raise ValueError(f"{side} differed on {cases[i]}: {a} != {b}")
    digest = hashlib.sha256(json.dumps(baseline, sort_keys=True).encode()).hexdigest()
    return {"passes": len(cases), "intermediateAndFinalCommits": sum(len(x["states"]) for x in baseline),
            "semanticSha256": digest}


def bench(bins, inputs):
    output = {}
    for name, provider in [("dense", "codex"), ("silent", "codex"), ("silent", "claude"), ("quarantined", "claude")]:
        case = [{"file": str(inputs/name), "provider": provider, "start": 0, "skipping": False,
                 "budget": 128 * MAXIMUM, "expired": False}]
        samples = {side: [] for side in bins}
        digests = set()
        for i in range(7):
            order = list(bins)
            for side in order[i % 3:] + order[:i % 3]:
                with tempfile.TemporaryFile() as stderr:
                    before = resource.getrusage(resource.RUSAGE_CHILDREN)
                    start = time.monotonic_ns()
                    completed = subprocess.run(["/usr/bin/time", "-lp", bins[side]], input=json.dumps(case).encode(),
                                               stdout=subprocess.PIPE, stderr=stderr, check=True)
                    elapsed = (time.monotonic_ns() - start) / 1e6
                    after = resource.getrusage(resource.RUSAGE_CHILDREN)
                    stderr.seek(0)
                    timing = stderr.read().decode().splitlines()
                cpu = (after.ru_utime - before.ru_utime + after.ru_stime - before.ru_stime) * 1000
                footprint = next(int(t.split()[0]) for t in timing if "peak memory footprint" in t)
                samples[side].append([elapsed, cpu, footprint])
                digests.add(hashlib.sha256(completed.stdout).hexdigest())
        if len(digests) != 1:
            raise ValueError("Benchmark diverged")
        output[name + "/" + provider] = {"values": ["wallMs", "processCpuMs", "peakFootprintBytes"],
            "samples": samples, "medians": {s: list(map(statistics.median, zip(*vals))) for s, vals in samples.items()}}
    return output


if __name__ == "__main__":
    arg = argparse.ArgumentParser()
    arg.add_argument("archive", type=Path)
    arg.add_argument("previous_archive", type=Path)
    arg.add_argument("--previous", default=PREVIOUS)
    arg.add_argument("--arch", choices=["arm64", "x86_64"], required=True)
    arg.add_argument("--benchmark", action="store_true")
    a = arg.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-source-stream-") as d:
        root = Path(d)
        bins = {s: build(root/s, s, a.arch, a.previous_archive if s == "previous" else a.archive, a.previous)
                for s in ["public", "previous", "candidate"]}
        inputs = root / "fixtures"
        inputs.mkdir()
        report = compare(bins, fixtures(inputs))
        if a.benchmark:
            report["benchmarks"] = bench(bins, inputs)
        print(json.dumps(report))
