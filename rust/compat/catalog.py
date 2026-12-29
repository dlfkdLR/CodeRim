#!/usr/bin/env python3
"""Drive the native application using adapter output captured in a test build."""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CATALOG = ROOT / 'crates/contracts/resources/providers.json'


def verify_quantities(projections, rows, profile):
    """Compare native captions to structured counters before any UI formatting."""
    # Swift defaults to usage on macOS. The Windows profile shows balance.
    # Independently verify each direction against the original numeric field.
    preferred = 'used' if profile == 'macos' else 'left'
    results = {row['id']: row for row in rows}
    checked = 0
    for provider in projections['providers']:
        service = provider['id']
        windows = provider['limits']['windows']
        details = results[service]['details']
        if len(details) != len(windows):
            raise ValueError(f'Window count differs for {service}')
        for window, detail in zip(windows, details):
            parts = detail.split(' · ')
            used = window.get('usedPercent')
            # The Mac card pairs each counter with the corresponding percentage.
            # Check the two fields even if the adapter only supplied one count.
            if profile == 'macos' and used is not None:
                amount = math.floor(used + 0.5)
                pair = (amount, max(100 - amount, 0))
                for index, (key, direction) in enumerate([('usedCount', 'used'),
                                                           ('remainingCount', 'left')]):
                    percent = f'{pair[index]}%'
                    if window.get(key) is None:
                        expected = f'{percent} {direction}'
                        if expected not in parts:
                            raise ValueError(f'Missing {direction} percentage for {service} / {window["id"]}')
            for key, direction in [('usedCount', 'used'), ('remainingCount', 'left')]:
                n = window.get(key)
                if n is None:
                    continue
                unit = window['unit']
                noun = unit.removesuffix('s') if n == 1 else unit
                expected = f'{n:,} {noun} {direction}'
                if profile == 'macos' and used is not None:
                    expected += f' ({pair[0 if direction == "used" else 1]}%)'
                elif direction == preferred and used is not None:
                    percent = min(used, 1000) if preferred == 'used' else max(100 - used, 0)
                    expected += f' ({percent:.0f}%)'
                if expected not in parts:
                    raise ValueError(f'Missing {key} or unit for {service} / {window["id"]}')
                if window.get('usedPercent') is not None and '%' not in parts[0]:
                    raise ValueError(f'Missing percentage for {service} / {window["id"]}')
                checked += 1
    # Never relabel a used count as the balance or invent a quota.
    summaries = {
        'copilot': '85% used · 3 requests left',
        'elevenlabs': '30% used · 3K credits',
        'warp': '65% used · 13 requests',
        'ollama-local': '1 model used',
    } if profile == 'macos' else {
        'copilot': '15% left · 3 requests',
        'elevenlabs': '70% left · 7K credits',
        'warp': '35% left · 13 requests used',
        'ollama-local': '1 model used',
    }
    for service, expected in summaries.items():
        if results[service]['summary'] != expected:
            raise ValueError(f'Unexpected summary for {service}')
    return checked


def verify_cli(app, folder, env):
    """Compare the actual companion's text and v1 JSON with both adapter snapshots."""
    if app.name == 'CodeRim.exe':
        cli = app.with_name('CodeRimCLI.exe')
    elif app.parent.name == 'MacOS' and app.parent.parent.name == 'Contents':
        cli = app.parent.parent / 'Helpers/coderim-preview'
    else:
        cli = app.with_name('coderim-preview' + app.suffix)
    for profile in ('macos', 'windows'):
        source = folder / (profile + '.json')
        args = [cli, '--profile', profile, 'limits', '--snapshot', source]

        def read(*extra):
            return subprocess.run([*args, *extra], env=env, check=True, capture_output=True,
                                  encoding='utf-8', timeout=30).stdout

        projected = json.loads(source.read_bytes())['providers']
        actual = json.loads(read('--format', 'json'))['providers']
        if len(projected) != 68 or [p['id'] for p in actual] != [p['id'] for p in projected]:
            raise ValueError(f'Unexpected CLI provider list for {profile}')
        counts = displays = 0
        for before, after in zip(projected, actual):
            service = before['id']
            windows = before['limits']['windows']
            if len(windows) != len(after['limits']['windows']):
                raise ValueError(f'CLI window count changed for {service}')
            expected = []
            for window, output in zip(windows, after['limits']['windows']):
                for key in ('id', 'unit', 'usedCount', 'remainingCount', 'usedPercent', 'displayValue'):
                    if window.get(key) != output.get(key):
                        raise ValueError(f'CLI changed {key} for {service} / {window["id"]}')
                for key, direction in [('usedCount', 'used'), ('remainingCount', 'left')]:
                    n = window.get(key)
                    if n is None:
                        continue
                    unit = window['unit']
                    noun = unit.removesuffix('s') if n == 1 else unit
                    expected.append(f'{n:,} {noun} {direction}')
                    counts += 1
                if window.get('displayValue') and all(
                        window.get(k) is None for k in ('usedCount', 'remainingCount')):
                    expected.append(window['displayValue'])
                    displays += 1
            if expected:
                width = ['--width', '160', '--no-color'] if profile == 'macos' else []
                text = read('--provider', service, *width)
                for caption in expected:
                    if caption not in text:
                        raise ValueError(f'Missing {profile} CLI amount or unit for {service}')
                    text = text.replace(caption, '', 1)
        print(f'PASS {profile} CLI catalog, {len(actual)} providers, '
              f'{counts} exact counts and {displays} original display values')


def run(app, folder):
    folder.mkdir(parents=True, exist_ok=False)
    profile = {'darwin': 'macos', 'win32': 'windows'}[sys.platform]
    # Snapshot generation is confined to provider unit tests. The native binary
    # consumes only schema v1 data and has no dependency on the test transport.
    subprocess.run(['cargo', 'test', '--locked', '-p', 'coderim-providers', '--lib',
                    'matrix::desktop_catalog_projections', '--', '--exact'], check=True,
                   cwd=ROOT, env=dict(os.environ, CODERIM_CATALOG_FIXTURE_DIR=str(folder)))
    source = folder / (profile + '.json')
    if not source.is_file():
        raise RuntimeError('Missing projection file from the synthetic adapter test')
    out = folder / 'native'
    home = folder / 'empty-home'
    home.mkdir()
    env = dict(os.environ, HOME=str(home), CFFIXED_USER_HOME=str(home),
               USERPROFILE=str(home), LOCALAPPDATA=str(home / 'local'),
               APPDATA=str(home / 'roaming'), CODEX_HOME=str(home / 'codex'),
               CLAUDE_CONFIG_DIR=str(home / 'claude'), CODERIM_DATA_DIR=str(home / 'stable'),
               CODERIM_PREVIEW_DATA_DIR=str(home / 'preview'))
    env.pop("CODERIM_MACOS_TEST_CAPTURE_DIR", None)
    subprocess.run([app, '--self-test-catalog', out, source], env=env, check=True, timeout=360)
    rows = json.loads((out / 'verified.json').read_text(encoding='utf-8'))
    ids = {row['id'] for row in json.loads(CATALOG.read_text(encoding='utf-8'))}
    if len(rows) != 70 or {row['id'] for row in rows} != ids or len(ids) != 70:
        raise ValueError('Missing or repeated service in native results')
    for row in rows:
        if row['windows'] < 1:
            raise ValueError('No measurement for ' + row['id'])
    counts = verify_quantities(json.loads(source.read_text(encoding='utf-8')), rows, profile)
    verify_cli(app, folder, env)
    print(f"PASS native {profile} catalog, {len(ids)} providers, "
          f"{sum(r['windows'] for r in rows)} windows, {counts} exact counts")


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('app', type=Path, help='Native desktop executable')
    parser.add_argument('--output', type=Path, help='Retain results under a new directory')
    args = parser.parse_args()
    if args.output:
        run(args.app.resolve(), args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix='coderim-catalog-') as tmp:
            run(args.app.resolve(), Path(tmp).resolve() / 'catalog')
