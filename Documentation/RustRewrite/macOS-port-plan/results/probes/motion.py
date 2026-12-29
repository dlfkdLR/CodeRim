#!/usr/bin/env python3
"""Synthetic frame comparison. Only disposable source copies receive probe code."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
RUST = ROOT / 'rust'

def run(*args, cwd=ROOT, log=None, **opts):
    return subprocess.run(args, cwd=cwd, check=True, timeout=600, text=True, stdout=log, **opts)


def rust_probe(work):
    dest = work / 'rust'
    logos = Path('Sources/CodeRim/Resources/ProviderLogos')
    shutil.copytree(ROOT/logos, work/logos)
    shutil.copytree(RUST, dest, ignore=shutil.ignore_patterns('target','.build','__pycache__'))
    mac = dest / 'platform/macos'
    def append(path, code):
        with (mac/path).open('a') as h:
            h.write('\n'+code+'\n')
    append('src/native/notch/scene.rs', '''pub(super) fn values(d:&Drawing)->(f64,f64,f64) {
        let c=&d.cells[0];
        (c.value.value(d.time), c.spin.value(d.time), c.press.value(d.time))
    }''')
    append('src/native/notch.rs', (HERE/'notch_replay.rs').read_text())
    append('src/native/mod.rs', 'pub use notch::run_probe;')
    append('src/lib.rs', 'pub use native::run_probe;')
    append('examples/replay.rs', 'fn main(){coderim_macos::run_probe()}')
    run('cargo','build','--offline','--locked','-p','coderim-macos','--example','replay',cwd=dest, env=dict(os.environ, CARGO_TARGET_DIR=str(dest/'target')))
    return dest/'target/debug/examples/replay'


def capture(work, binary, *args, output, ko=False):
    home = work/'home'
    tmp = work/'tmp'
    for p in (home, tmp, work/'fixture/codex', work/'fixture/claude'):
        p.mkdir(parents=True, exist_ok=True)
    env = dict(PATH='/usr/bin:/bin', HOME=str(home), CFFIXED_USER_HOME=str(home),
               TMPDIR=str(tmp)+'/', TZ='UTC', LANG='en_US.UTF-8',
               CODEX_HOME=str(work/'fixture/codex'), CLAUDE_CONFIG_DIR=str(work/'fixture/claude'))
    private = ['.codex', '.claude', 'Library/Keychains',
               'Library/Application Support/CodeRim', 'Library/Application Support/CodexMeter',
               'Library/Application Support/CodeRim Preview']
    paths = ' '.join(f'(subpath {json.dumps(str(Path.home()/p))})' for p in private)
    policy = '(version 1) (allow default) (deny network*) (deny file-read* file-write* '+paths+')'
    with output.open('w') as log:
        run('/usr/bin/sandbox-exec', '-p', policy, binary, work, *args,
            '-AppleLanguages', '(ko)' if ko else '(en)', '-AppleLocale', 'ko_KR' if ko else 'en_US', env=env, log=log)


def swift_probes(work):
    build = ROOT/'.build/coderim-build'
    products = build/'out/Products/Debug'
    obj = build/'out/Intermediates.noindex'
    arch = platform.machine()
    links = obj/f'CodeRim.build/Debug/CodeRimTests-p.build/Objects-normal/{arch}/CodeRimTests.LinkFileList'
    inputs = [x for x in shlex.split(links.read_text()) if Path(x).parent != links.parent]
    assert inputs and all(Path(name).is_file() for name in inputs), 'Build Swift tests first'
    for bundle in ['CodeRim_CodeRim.bundle', 'CodexBar_CodexBarCore.bundle']:
        shutil.copytree(products/bundle, work/bundle)
    sdk = subprocess.check_output(['xcrun', '--sdk', 'macosx', '--show-sdk-path'], text=True).strip()
    run('xcrun', 'swiftc', '-j', '2', '-parse-as-library', '-package-name', 'coderim',
        '-swift-version', '6', '-target', arch+'-apple-macosx14.0', '-sdk', sdk, '-I', products,
        '-F', products, '-I', ROOT/'Sources/CSQLite', '-I', build/'checkouts/CodexBar/Sources/CSQLite3',
        '-Xcc', '-fmodule-map-file='+str(obj/'GeneratedModuleMaps/CQuickJS.modulemap'),
        HERE/'NotchReplay.swift', *inputs, '-Xlinker', '-dead_strip', '-Xlinker', '-rpath',
        '-Xlinker', products, '-framework', 'Sparkle', '-lsqlite3', '-o', work/'NotchReplay')
    for probe in ('CompareMasks', 'CompareSheet'):
        run('xcrun', 'swiftc', '-O', HERE/f'{probe}.swift', '-o', work/probe)


def table(path):
    with path.open() as f:
        return list(csv.DictReader(f))


def write_csv(path, rows):
    with path.open('w') as f:
        w = csv.DictWriter(f, list(rows[0]), lineterminator='\n')
        w.writeheader()
        w.writerows(rows)


def same_frame(work, live, clocked, sample):
    # Changing only the Swift time source must leave the replayed Rust
    # image unchanged. Check the bytes, including the in-flight ring.
    name = '-'.join(sample[k] for k in ('series', 'stage', 'requested_ms'))+'.png'
    assert (work/live/'rs'/name).read_bytes() == (work/clocked/'rs'/name).read_bytes(), name


def collect(path):
    rows = table(path/'trace.csv')
    for row in rows:
        assert row['swift_capture_ms'] == row['rust_sample_ms']
        assert row['swift_visible'] == row['rust_visible'] == 'false'
        centers = ''.join(str(i+1) if s == '1' else '-' for i, s in enumerate(row['rust_target_live']))
        assert row['rust_current_center_hit'] == centers, row
        for side in ('swift', 'rust'):
            if row[side+'_card_along'] == '-999.0000':
                row[side+'_card_along'] = ''
    # Each A..J experiment uses an independent view. Retain its last snapshot.
    measured = {r['series']: r for r in rows if r['series'] != 'K'}
    return list(measured.values()), [r for r in rows if r['series'] == 'K']


def verify(measured, fixed):
    old = {r['series']: r for r in table(HERE.parents[2]/'macOS-recheck/motion/samples.csv')}
    assert len(measured) == len(old) == 90
    for row in measured:
        reference = old[row['series']]
        for key in ('stage','requested_ms','swift_capture_ms'):
            assert row[key] == reference[key], (key, row)
    if fixed:
        assert len(fixed) == 85
        assert len({r['stage'] for r in fixed}) == 5
    for r in measured + fixed:
        assert abs(float(r['swift_handle_length'])-float(r['rust_handle_length'])) < 0.01
        assert abs(float(r['swift_handle_depth'])-float(r['rust_handle_depth'])) < 0.01
        assert abs(float(r['swift_depth'])-float(r['rust_depth'])) <= (2 if r['stage']=='reopen' else 1), r
        if r['stage'] in ('first','dismiss'):
            assert abs(float(r['swift_card_alpha'])-float(r['rust_card_alpha'])) <= .08, r
        if r['stage'] == 'third' and r['requested_ms'] == '700':
            assert abs(float(r['swift_card_along'])-float(r['rust_card_along'])) <= 1, r
        label = {'read':'90%', 'clear':'0%'}.get(r['stage'], '60%')
        assert r['rust_label'] == label, r


def clock_samples(target):
    # The comparison report rounds to four decimal places. Swift's original
    # monotonic timestamps retain the precision needed for pixel replay.
    rows = []
    for line in (target/'sw.txt').read_text().splitlines():
        fields = line.split()
        rows.append(dict(series=fields[0], stage=fields[5], requested_ms=fields[6],
                         trigger_interval_ms=fields[7], swift_capture_ms=fields[9]))
    return rows


def replay(work, binary, subdir, reference=None, live=False, observed=None, reversals=False):
    target = work/subdir
    for lang in ('sw','rs'):
        (target/lang).mkdir(parents=True)
    if reference:
        with (target/'sw.txt').open('w') as log:
            for part in ['sparse','switch']:
                src = reference/part
                lines = (src/'sw.txt').read_text()
                log.write(lines)
                for line in lines.splitlines():
                    row = line.split()
                    png = f'{row[0]}-{row[5]}-{row[6]}.png'
                    for lang in ('sw','rs'):
                        dst = target/('prior' if lang == 'rs' else 'sw')
                        dst.mkdir(exist_ok=True)
                        shutil.copyfile(src/lang/png, dst/png)
    else:
        if observed is None:
            shutil.copyfile(HERE/'times.csv', target/'times.csv')
        else:
            # Reuse setup samples too. Reversals depend on the actual time
            # between triggers, not just the last capture timestamp.
            write_csv(target/'times.csv', [r for r in observed if r['series'] != 'K'])
        flags = [] if live else ['--clocked']
        if reversals:
            flags.append('--reversals-only')
        capture(target, work/'NotchReplay', *flags, output=target/'sw.txt')
    capture(target, binary, output=target/'rs.txt')
    with (target/'trace.csv').open('w') as log:
        run(work/'CompareMasks', target, log=log)
    return collect(target)


def present(work, out, exact=False, live=False):
    out.mkdir(parents=True, exist_ok=True)
    rows, grid = collect(work/'matched')
    verify(rows, grid)
    r2, g2 = collect(work/'duplicate')
    verify(r2, g2)
    for group, data in [('clocked',rows), ('fixed',grid)]:
        write_csv(out/f'{group}.csv', data)
    hashes = []
    for path in sorted((work/'matched/sw').glob('*.png')):
        for side in ('sw','rs'):
            def digest(part):
                return hashlib.sha256((work/part/side/path.name).read_bytes()).hexdigest()
            first, second = digest('matched'), digest('duplicate')
            hashes.append(dict(image=path.name, side=side, first=first, second=second, equal=first==second))
    assert len(hashes) == 578
    write_csv(out/'repeat.csv', hashes)
    assert all(row['equal'] for row in hashes), 'Capture drift. See repeat.csv.'
    if exact:
        history, _ = collect(work/'exact')
        verify(history, [])
        write_csv(out/'timed.csv', history)
    if live:
        measured, _ = collect(work/'live')
        write_csv(out/'wall.csv', measured)
        clocked, _ = collect(work/'wall_clocked')
        assert len(clocked) == len(measured) == 90
        for r, live_row in zip(clocked, measured):
            for field in ('series', 'stage', 'requested_ms', 'swift_capture_ms'):
                assert r[field] == live_row[field]
            same_frame(work, 'live', 'wall_clocked', r)
        write_csv(out/'wall-clocked.csv', clocked)
    run(work/'CompareSheet', work/'matched', out, *([work/'exact'] if exact else []))
    print('PASS 90 timed pairs, 85 fixed pairs, 114 setup pairs twice, 578 repeat comparisons')


def compare_reversals(work, binary):
    rows = []
    for repeat in range(1, 7):
        path = f'reversal-{repeat}'
        live, _ = replay(work, binary, path, live=True, reversals=True)
        fixed, _ = replay(work, binary, path+'-clocked',
                          observed=clock_samples(work/path), reversals=True)
        assert len(live) == len(fixed) == 8
        for row, other in zip(live, fixed):
            for key in ('series', 'trigger_interval_ms', 'swift_capture_ms', 'rust_depth'):
                assert row[key] == other[key], (key, row, other)
            same_frame(work, path, path+'-clocked', row)
            rows.append(dict(repeat=repeat, series=row['series'],
                             interval_ms=row['trigger_interval_ms'],
                             capture_ms=row['swift_capture_ms'],
                             swift_depth=row['swift_depth'],
                             swift_clocked_depth=other['swift_depth'],
                             rust_depth=row['rust_depth']))
        print('Compared reversal set', repeat, flush=True)
    write_csv(work/'results/reversals.csv', rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('work', type=Path, help='New, empty work path outside rust/')
    parser.add_argument('--reference', type=Path, help='Optional prior sparse and switch render directories')
    parser.add_argument('--live', action='store_true', help='Include wall-time jitter diagnostics')
    parser.add_argument('--reversals', action='store_true', help='Repeat eight live and clocked reversals six times')
    args = parser.parse_args()
    work = args.work.resolve()
    if RUST in work.parents or not __debug__:
        parser.error('Use a new working directory outside rust/ and keep assertions enabled.')
    work.mkdir(parents=True)
    swift_probes(work)
    binary = rust_probe(work)
    for name in ['matched','duplicate']:
        replay(work, binary, name)
    if args.reference:
        replay(work, binary, 'exact', args.reference.resolve())
    if args.live:
        replay(work, binary, 'live', live=True)
        replay(work, binary, 'wall_clocked', observed=clock_samples(work/'live'))
    present(work, work/'results', bool(args.reference), args.live)
    if args.reversals:
        compare_reversals(work, binary)


if __name__ == '__main__':
    main()

