"""Exercise CodeRim's normal scan, durable import and reopened SQLite histories in separate processes."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

from stored_sessions import compare_stored_sessions

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--reference-source', type=Path, required=True)
parser.add_argument('--library', type=Path, required=True)
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
ref = args.reference_source.resolve(strict=True)
lib = args.library.resolve(strict=True)
env = dict(os.environ, DOTNET_CLI_TELEMETRY_OPTOUT='1')
proof = dict(architecture=platform.machine(), system=platform.system(),
             reference=subprocess.check_output(['git', '-C', ref, 'rev-parse', 'HEAD'], text=True).strip(),
             library=hashlib.sha256(lib.read_bytes()).hexdigest())
with tempfile.TemporaryDirectory(prefix='coderim-scan-merge-') as temporary:
    work = Path(temporary)
    binaries = {}
    for name, source in [('public', ref), ('candidate', ROOT)]:
        out = work / ('build-' + name)
        cmd = ['dotnet', 'build', HERE / 'MergeComparison.csproj', '-c', 'Release', '-m:1', '-p:NuGetAudit=false',
               '-p:CodeRimSource=' + str(source), '--artifacts-path', out]
        if name == 'candidate':
            cmd.extend(['-p:CodeRimRustAccounting=true', '-p:CodeRimRustAccountingLibrary=' + str(lib)])
        subprocess.run(cmd, check=True, env=env)
        binaries[name] = out / 'bin/MergeComparison/release/CodeRim.Core.Tests.dll'

    def run(side, mode, fixture, database, *arguments):
        return json.loads(subprocess.check_output(['dotnet', binaries[side], mode, fixture, database, *arguments], env=env))

    proof['storedSessions'] = compare_stored_sessions(work, run)

    for mode in ['revision', 'scan']:
        outputs = {side: run(side, mode, work / ('sources-' + side), work / (side + '.sqlite')) for side in binaries}
        if outputs['public'] != outputs['candidate']:
            for i, (a, b) in enumerate(zip(outputs['public'], outputs['candidate'])):
                if a != b:
                    raise ValueError(f'{mode} record {i} public={a}, candidate={b}')
            raise ValueError(f'{mode} output lengths differ')
        proof[mode] = outputs['candidate']
    reopens = [run(side, 'reopen', work, work / (owner + '.sqlite')) for side in binaries for owner in binaries]
    assert all(rows == reopens[0] for rows in reopens)
    proof['crossOpenedHistories'] = reopens[0]
    samples = {side: [] for side in binaries}
    for i, order in enumerate([('public', 'candidate'), ('candidate', 'public'), ('public', 'candidate')]):
        for side in order:
            rows = run(side, 'bench', work / f'bench-{i}-{side}', work / 'unused.sqlite')
            samples[side].append(rows)
    proof['benchmark'] = samples
    proof['medians'] = {side: {
        provider: {
            phase: {field: statistics.median(row[field] for trial in samples[side] for row in trial
                                             if row['provider'] == provider and (row['i'] == 0 if phase == 'first' else row['i'] >= 3))
                    for field in ('elapsed', 'bytes')}
            for phase in ['first', 'cached']} for provider in ['codex', 'claude']} for side in samples}
    proof['warmDirectories'] = {}
    for count in (2, 80, 480):
        samples = {side: [] for side in binaries}
        expected = None
        for order in [('public', 'candidate'), ('candidate', 'public')]:
            for side in order:
                rows = run(side, 'warm-directory', work / f'warm-{count}', work / 'unused.sqlite', str(count))
                for row in rows:
                    observed = [row[k] for k in ('SourceCount', 'n', 'sessions', 'eventHash', 'sessionHash')]
                    assert observed[:3] == [count, (count+4)//5, count]
                    assert expected is None or observed == expected
                    expected = observed
                samples[side].extend(rows)
        proof['warmDirectories'][count] = {
            'observed': expected, 'samplesPerSide': len(samples['public']),
            'medians': {side: {key: statistics.median(row[key] for row in rows)
                               for key in ('microseconds', 'allocated', 'cpu')} for side, rows in samples.items()}}
    proof['heapTrials'] = {side: [] for side in binaries}
    for i, order in enumerate([('public', 'candidate'), ('candidate', 'public'), ('public', 'candidate')]):
        for side in order:
            rows = run(side, 'heap', work / f'heap-{i}-{side}', work / 'unused.sqlite', '8192')
            assert [r['initial'] for r in rows] == [8192,8192] and all(len(r['samples']) == 6 for r in rows)
            proof['heapTrials'][side].append(rows)
args.output.write_text(json.dumps(proof, indent=2) + '\n', encoding='utf-8')
