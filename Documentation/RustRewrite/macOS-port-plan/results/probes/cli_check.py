#!/usr/bin/env python3
"""Recheck the packaged Mac CLI on an isolated desktop-flow snapshot."""
import argparse
import csv
import json
from pathlib import Path
import subprocess
import tempfile


def verify(executable, snapshot, out):
    exe = executable.resolve(strict=True)
    data = json.loads(snapshot.read_bytes())
    ids = [p['id'] for p in data['providers']]
    assert data['schemaVersion'] == 1 and len(set(ids)) == len(ids) == 70
    enabled = [p for p in data['providers'] if p['enabled']]
    assert [p['id'] for p in enabled] == ['codex', 'claude']
    records = []
    with tempfile.TemporaryDirectory(prefix='coderim-v1-') as scratch:
        root = Path(scratch).resolve()
        full = root/'mac-v1.json'
        full.write_bytes(snapshot.read_bytes())
        limited = root/'enabled.json'
        limited.write_text(json.dumps(dict(data, providers=enabled)))
        env = dict(PATH='/usr/bin:/bin', HOME=str(root), CFFIXED_USER_HOME=str(root),
                   TMPDIR=str(root)+'/', CODERIM_PREVIEW_DATA_DIR=str(root), TZ='UTC')

        def case(view, selector='', expected=0, source=full):
            args = [exe, view, '--json', '--snapshot', source]
            if selector:
                args += ['--provider', selector]
            if expected == 64:
                args += ['--not-a-flag']
            reply = subprocess.run(args, cwd=root, env=env, text=True, capture_output=True, timeout=10)
            assert reply.returncode == expected, (args[1], selector, reply.returncode, reply.stderr)
            value = json.loads(reply.stdout) if not expected else None
            rows = value if view == 'providers' else (value or {}).get('providers', [])
            records.append([view, selector, source.stem, expected, reply.returncode, len(rows)])
            return value

        catalog = case('providers')
        assert len(catalog) == 70
        assert case('doctor')['enabledProviders'] == 2
        for view in ('usage','limits','tokens'):
            current = case(view)['providers']
            all_rows = case(view, 'all')['providers']
            assert [p['id'] for p in current] == ['codex','claude']
            assert [p['id'] for p in all_rows] == ids
            for period in ('today','all-time'):
                assert [p['localUsage']['totals'][period]['totalTokens'] for p in current] == [1200,200]
            assert all(p['limits']['state'] == 'disabled' for p in all_rows[2:])
            for row in all_rows:
                one = case(view, row['id'])['providers']
                assert len(one) == 1 and one[0] == row, (view,row['id'])
            case(view, 'copilot', 69, limited)
            case(view, 'copilot', 64)
        assert full.read_bytes() == snapshot.read_bytes()
    assert len(records) == 224
    with out.open('w') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(['command','provider','source','expected','status','provider_count'])
        writer.writerows(records)
    print('PASS 224 CLI checks, 2 enabled, 70 total, 210 single-provider projections, 69/64 exits')


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', type=Path, help='mac-preview output path with desktop-flow')
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error('Keep assertions enabled.')
    verify(args.package/'CodeRim Preview.app/Contents/Helpers/coderim-preview',
           args.package/'desktop-flow/snapshot.json',args.out)

