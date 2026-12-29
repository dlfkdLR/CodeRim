#!/usr/bin/env python3
"""Verify local packaging inputs, test inclusion and binary identities."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import re
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def execute(*args):
    return subprocess.check_output(args, text=True).strip()


def desktop(build, source):
    manifest = json.loads((build/'macos-build.json').read_text())
    inputs = manifest.pop('inputs')
    expected = hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()
    assert expected == manifest['inputDigest']
    for name, checksum in inputs.items():
        assert digest(source/name) == checksum, name
    root = Path('CodeRim Preview.app/Contents')
    binaries = {}
    for name in ['MacOS/coderim-desktop', 'Helpers/coderim-preview', 'Helpers/coderim-claude-bridge',
                 'Frameworks/libCodeRimHostServices.dylib',
                 'PlugIns/CodeRimWidget.appex/Contents/MacOS/CodeRimWidget']:
        path = build/root/name
        assert sorted(execute('lipo', '-archs', path).split()) == ['arm64','x86_64']
        binaries[name] = digest(path)
        extracted = build/'isolated-install'/root/name
        if extracted.exists() or source == ROOT:
            assert binaries[name] == digest(extracted), name
    archives = {}
    for line in (build/'SHA256SUMS').read_text().splitlines():
        expected, name = line.split(None,1)
        assert digest(build/name) == expected, name
        archives[name] = expected
    return dict(manifest=manifest, inputs=len(inputs), sha256=binaries, archives=archives), inputs


def phone(build):
    binaries, tests = {}, {}
    for kind, directory in [('device','Release-iphoneos'),('simulator','Debug-iphonesimulator')]:
        app = build/kind/'DerivedData/Build/Products'/directory/'CodeRimPhone.app'
        binaries[kind] = {name: digest(app/name) for name in
                          ('CodeRimPhone', 'PlugIns/CodeRimLive.appex/CodeRimLive')}
    for name, count in [('PhoneTests',13), ('PhoneUITests',7)]:
        data = json.loads(execute('xcrun', 'xcresulttool', 'get', 'test-results', 'summary',
                                 '--path', build/(name+'.xcresult')))
        assert data['result'] == 'Passed'
        assert data['passedTests'] == data['totalTestCount'] == count
        assert data['skippedTests'] == data['failedTests'] == data['expectedFailures'] == 0
        device = data['devicesAndConfigurations'][0]['device']
        tests[name] = {k:device[k] for k in ('architecture','modelName','osVersion','osBuildNumber','platform')}
        tests[name]['passed'] = count
    return dict(sha256=binaries, tests=tests)


def test_names(log, output):
    body, count = log.read_text().split('Verified Rust tests:')
    tested = re.findall(r'^test (.+?) \.\.\. ok$', body, re.M)
    assert len(tested) == len(set(tested)) == int(count.split()[0])
    with (HERE.parents[2]/'macOS-recheck/features/tests.tsv').open() as f:
        subset = {row['test'] for row in csv.DictReader(f, delimiter='\t')}
    assert len(subset) == 478 and subset <= set(tested)
    with output.open('w') as f:
        writer = csv.writer(f, delimiter='\t', lineterminator='\n')
        writer.writerow(['test','result','in_previous_478'])
        for name in sorted(tested):
            writer.writerow([name,'ok',int(name in subset)])
    print(len(tested), 'workspace tests including', len(subset), 'previous tests')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('output','mac','ios','log'):
        parser.add_argument(arg, type=Path)
    parser.add_argument('--base', type=Path, nargs=2, metavar=('PREVIOUS_MAC','FROZEN_ROOT'))
    args = parser.parse_args()
    if not __debug__:
        parser.error('Keep assertions enabled.')
    out = args.output
    out.mkdir(exist_ok=True, parents=True)
    test_names(args.log, out/'tests.tsv')
    mac, inputs = desktop(args.mac, ROOT)
    results = dict(mac=mac, ios=phone(args.ios))
    before = {}
    if args.base:
        results['priorMac'], before = desktop(*args.base)
    with (out/'mac-inputs.tsv').open('w') as f:
        w = csv.writer(f, delimiter='\t', lineterminator='\n')
        w.writerow(['path','previous_sha256','candidate_sha256'])
        for name in sorted(inputs.keys() | before.keys()):
            w.writerow([name,before.get(name),inputs.get(name)])
    (out/'builds.json').write_text(json.dumps(results, indent=2)+'\n')
    print(mac['inputs'], 'Mac inputs verified, binary architectures and extracted files matched')


if __name__ == '__main__':
    main()
