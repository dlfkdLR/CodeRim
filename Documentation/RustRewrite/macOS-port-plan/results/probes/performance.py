#!/usr/bin/env python3
"""Offline R7 replay. All builds use disposable source copies, never installed apps."""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
RUST = ROOT / 'rust'
sys.path.insert(0, str(RUST / 'compat/baseline/macos'))
from benchmark import prepare


def run(*cmd, cwd=None, capture=True):
    return subprocess.run(cmd, cwd=cwd, timeout=900, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def copy_tree(src, dest):
    shutil.copytree(src, dest, ignore=shutil.ignore_patterns('target', '.build', '__pycache__'))


def build(tree, example, package='coderim-storage'):
    run('cargo', 'build', '--offline', '--locked', '--release', '-p', package,
        '--example', example, cwd=tree)
    return tree / 'target/release/examples' / example


def sha(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def measure(binaries, out, tmp):
    results = {'binaries': {k: sha(v) for k, v in binaries.items()}}
    for n in [10000, 100000]:
        folder = tmp / str(n)
        folder.mkdir()
        data = prepare(folder, n)
        rows = []
        for i in range(6):
            order = ['before', 'current']
            if i % 2:
                order.reverse()
            for label in order:
                sample = run(sys.executable, '-B', RUST / 'compat/measure.py', binaries[label],
                             '--sample', folder / f'{i}-{label}', str(n))
                rows.append(dict(label=label, repeat=i + 1, **json.loads(sample)))
        stats = {name: {key: median(s[key] for s in rows if s['label'] == name)
                        for key in rows[0] if key not in ('label', 'repeat')}
                 for name in binaries}
        results[n] = dict(input=sha(data), bytes=data.stat().st_size, samples=rows, medians=stats)
        print(n, stats)
    (out/'collector.json').write_text(json.dumps(results, indent=2) + '\n')

def experiment(tree, out, tmp):
    other = tmp / 'experimental'
    copy_tree(tree, other)
    run('git', 'apply', '--no-index', HERE/'read-clone.patch', cwd=other)
    run('cargo', 'check', '--offline', '-p', 'coderim-storage', cwd=other)
    test = run('cargo', 'test', '--offline', '--release', '--locked', '-p', 'coderim-storage',
               '--lib', 'held_views_and_cleanup', '--', '--nocapture', cwd=other)
    held = [line for line in test.splitlines() if line.startswith('HELD,')]
    assert len(held) == 3
    (out/'held.csv').write_text('type,inputs,captures,logical_blocks_512,setup_including_fixture_ns,validate_ns\n'
                                + '\n'.join(held) + '\n')
    for name, source in [('strict', tree), ('clone', other)]:
        rows = run(build(source, 'live_collection'))
        samples = list(csv.DictReader(io.StringIO(rows)))
        assert len(samples) == 36
        assert all(int(r['tokens']) == 1350 for r in samples if r['attempt'] == '4')
        times = [sum(int(r['nanoseconds']) for r in samples if r['run'] == str(i) and int(r['bytes']) == 66 << 20) for i in range(1, 7)]
        print(name, 'four-pass median (ns)', median(times))
        (out/f'{name}.csv').write_text(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--before', type=Path, help='Frozen R0 rust/ checkout')
    parser.add_argument('--clone', action='store_true', help='Run the separate APFS experiment')
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='coderim-collection-') as work:
        temp = Path(work)
        tree = temp / 'current'
        copy_tree(RUST, tree)
        if args.before:
            base = temp / 'base'
            copy_tree(args.before, base)
            measure({'before': build(base, 'collect'), 'current': build(tree, 'collect')},
                    args.output, temp)
        if args.clone:
            experiment(tree, args.output, temp)
        (args.output/'pages.csv').write_text(run(build(tree, 'search_pages', 'coderim-runtime')))


if __name__ == '__main__':
    main()

