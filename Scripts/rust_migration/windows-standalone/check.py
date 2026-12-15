#!/usr/bin/env python3
"""Run the native Rust Windows companion beside the existing CLI on private synthetic files."""
import argparse
import copy
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from large_history import with_history
from provider_stream import fallback_streams, valid_streams
from watch_frames import compare_watch_frames

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from windows_cli_fixture import private_fixture

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',type=Path,required=True)
p.add_argument('--output',type=Path,required=True)
p.add_argument('--rid',choices=['win-x64','win-arm64'])
p.add_argument('--synthetic-hook-install',action='store_true')
p.add_argument('--artifacts',type=Path)
args=p.parse_args()
binary=args.binary.resolve(strict=True)
here=Path(__file__).resolve().parent
repo=here.parents[2]
suffix='.exe' if os.name=='nt' else ''
with private_fixture("coderim-standalone-cli-") as base:
    bin_dir=base/'app';data=base/'data';data.mkdir();bin_dir.mkdir()
    env=dict(os.environ,CODERIM_DATA_DIR=str(data),DOTNET_CLI_TELEMETRY_OPTOUT='1')
    # Real Windows CI compares the released self-contained publishing configuration. Keep
    # the Mac development harness framework-dependent and use its explicit .NET runtime.
    # Build developer-only tools in separate directories to avoid overwriting the oracle.
    legacy_dir=base/'oracle'
    cli=repo/'Windows/src/CodeRim.CLI/CodeRim.CLI.csproj'
    publish=['dotnet','publish',str(cli),'-c','Release','-m:1','--nologo','-o',str(legacy_dir)]
    if args.rid:publish+=['-r',args.rid,'--self-contained','true']
    subprocess.run(publish,check=True,env=env)
    fixture_project=here.parent/'windows-cli/OfflineContract.csproj'
    for path,out in [(fixture_project,base/'fixture'),(here/'CodeRimSnapshotHost.csproj',bin_dir)]:
        if path==here/'CodeRimSnapshotHost.csproj' and args.rid:
            build=['dotnet','publish',str(path),'-r',args.rid,'--self-contained','true','-p:PublishSingleFile=true','-p:IncludeNativeLibrariesForSelfExtract=true']
        else:build=['dotnet','build',str(path)]
        subprocess.run([*build,'-c','Release','-m:1','--nologo','-o',str(out)],check=True,env=env)
    incumbent=legacy_dir/('CodeRimCLI'+suffix)
    host=bin_dir/('CodeRimSnapshotHost'+suffix)
    native=bin_dir/('CodeRimRustCLI'+suffix)
    shutil.copy2(binary,native)
    # Legacy routing uses this exact sibling. The apphost is framework-dependent on Mac;
    # provide its own matching .NET manifest and dependencies next to the helper.
    for src in legacy_dir.iterdir():
        dst=bin_dir/src.name
        if src.is_file() and not dst.exists():
            try:os.link(src,dst)
            except OSError:shutil.copy2(src,dst)
    oracle=[str(incumbent)]
    candidate=[str(native)]
    def execute(exe,argv,run_env):
        v=subprocess.run([*exe,*map(str,argv)],env=run_env,capture_output=True,timeout=20)
        return v.returncode,v.stdout,v.stderr
    cases=[]
    def compare(label,argv,run_env=env,registry=cases):
        a=execute(oracle,argv,run_env);b=execute(candidate,argv,run_env)
        if a!=b:
            raise AssertionError((label,a[0],b[0],a[1][:700],b[1][:700],a[2][:300],b[2][:300]))
        registry.append(dict(label=label,status=a[0],stdout=hashlib.sha256(a[1]).hexdigest(),stderr=hashlib.sha256(a[2]).hexdigest()))
        return b[1]
    def check_round_trip(snapshot, path, label, values, registry):
        path.write_text(json.dumps(snapshot), encoding='utf8')
        argv = ['usage', '--snapshot', path, '--format', 'json']
        compare(label, argv, native_env, registry)
        status, stdout, stderr = execute(candidate, argv, native_env)
        assert status == 0 and not stderr
        limits = json.loads(stdout)['providers'][0]['limits']
        rows = limits['costUsage']['entries']
        assert [row['cost'] for row in rows] == values
        assert [row['estimatedCost'] for row in rows] == [math.nextafter(v, 0.0) for v in values]
        assert [window['usedPercent'] for window in limits['windows']] == [abs(v) for v in values]
    fixture=base/'fixture'/'OfflineContract.dll'
    for label,providers,windows in [('small',1,1),('medium',8,4),('large',35,7),('empty',0,0)]:
        subprocess.run(['dotnet',str(fixture),'write',str(data/(label+'.json')),str(providers),str(windows)],env=env,check=True)
    (data/'snapshot.json').write_bytes((data/'small.json').read_bytes())
    originals=json.loads((data/'medium.json').read_bytes())
    native_cases=[]
    # Physically take away the compatibility reader to prove which cases the Rust
    # executable can finish by itself. The installed executable is left untouched.
    hidden=host.with_suffix('.fixture-away')
    host.rename(hidden)
    try:
        for label,argv in [('help',['help']),('version',['--version']),('path',['path']),('path literal',['path','--snapshot','folder/example.json']),('period error',['--period','yesterday']),('watch error',['--watch','3601']),('missing value',['--format']),('unknown provider',['--provider','fake','--version']),('unknown command',['snapshot'])]:
            compare('native '+label,argv,registry=native_cases)
        # On Unix use a known portable culture. On Windows this exercises
        # the real OS time zone and user locale of the hosted runner.
        native_env=env if os.name=='nt' else dict(env,LANG='en_US.UTF-8',LC_ALL='en_US.UTF-8',TZ='UTC')
        for label in ('small','medium','large','empty'):
            for cmd in ('tokens','limits','usage'):
                for fmt in ('text','json'):
                    compare('native '+label+' '+cmd+' '+fmt,[cmd,'--snapshot',data/(label+'.json'),'--format',fmt,'--period','week'],native_env,native_cases)
        source=(data/'medium.json').read_text(encoding='utf8')
        # DateTimeOffset accepts UTC Z and emits +00:00, trimming sub-tick digits.
        # Replace every owned-writer timestamp to cover nested local usage and limits.
        extra = data / 'native-extra.json'
        extra.write_text(json.dumps(dict(originals, futureProperty={"text":"synthetic", "items":[1, False, None]})), encoding='utf8')
        for cmd in ('usage', 'tokens', 'limits'):
            for fmt in ('json', 'text'):
                compare('native root extension '+cmd+' '+fmt, [cmd, '--snapshot', extra, '--format', fmt], native_env, native_cases)
        extended = copy.deepcopy(originals)
        for node, key in [(extended, 'fixture-extension'),
                          (extended['providers'][0], '作者.설정'),
                          (extended['providers'][0]['limits'], 'display:title'),
                          (extended['providers'][0]['limits']['windows'][0], 'rate/ⓦ')]:
            node[key] = {'extra': 'SYNTHETIC_PRIVATE'}
        punctuation = data / 'punctuated-fields.json'
        punctuation.write_text(json.dumps(extended, ensure_ascii=False), encoding='utf8')
        for cmd in ('usage', 'tokens', 'limits'):
            for fmt in ('json', 'text'):
                compare('native punctuated fields ' + cmd + ' ' + fmt,
                        [cmd, '--snapshot', punctuation, '--format', fmt], native_env, native_cases)
        alias = dict(originals, SchemaVersion=33)
        alias_path = data / 'typed-extension'
        alias_path.write_text(json.dumps(alias), encoding='utf8')
        status, _, error = execute(candidate, ['usage', '--snapshot', alias_path], native_env)
        assert status and b'compatibility component' in error
        # Account labels are private display metadata. The public CLI validates them
        # even for hidden/cached providers and omits them from every rendering.
        accounts = copy.deepcopy(originals)
        accounts['providers'][0]['limits']['account'] = {
            'source': 'QA source', 'label': 'SYNTHETIC_PRIVATE', 'region': 'global'}
        accounts['providers'][0]['cachedLimits']['account'] = {
            'source': '한' * 85 + 'a', 'label': None, 'region': 'bigmodel-cn'}
        accounts['providers'][4]['limits']['account'] = {'source': 'offline fixture'}
        account_path = data / 'display-accounts.json'
        account_path.write_text(json.dumps(accounts, ensure_ascii=False), encoding='utf8')
        for cmd in ('usage', 'tokens', 'limits'):
            for fmt in ('json', 'text'):
                argv = [cmd, '--snapshot', account_path, '--format', fmt]
                compare('native display metadata ' + cmd + ' ' + fmt, argv, native_env, native_cases)
                status, stdout, stderr = execute(candidate, argv, native_env)
                assert status == 0 and b'SYNTHETIC_PRIVATE' not in stdout + stderr
        # Removing the helper above also detects any silent delegation to the CLR.
        cost_snapshot = copy.deepcopy(originals)
        midpoint = float.fromhex('0x1.6500000000000p-13')
        cost_snapshot['providers'][0]['limits']['windows'][0]['usedPercent'] = midpoint
        history = {
            'currency': 'USD', 'historyDays': 30, 'historyLabel': 'Fixture credits',
            'windowEnd': '2024-03-01', 'allowCredits': True,
            'entries': [
                {'date': '2024-02-29', 'model': 'synthetic', 'cost': -1.25, 'requests': 0},
                {'date': '0001-01-01', 'estimatedCost': midpoint, 'inputTokens': 2**63 - 1},
            ],
        }
        cost_snapshot['providers'][0]['limits']['costUsage'] = history
        cost_snapshot['providers'][0]['cachedLimits']['costUsage'] = history
        cost_path = data / 'cost-history.json'
        cost_path.write_text(json.dumps(cost_snapshot), encoding='utf8')
        for cmd in ('usage', 'limits', 'tokens'):
            for fmt in ('json', 'text'):
                compare(f'native cost history {cmd} {fmt}', [cmd, '--snapshot', cost_path,
                        '--format', fmt], native_env, native_cases)
        extended = copy.deepcopy(cost_snapshot)
        provider = extended['providers'][0]
        provider['limits']['account'] = {'source': 'QA', 'label': 'SYNTHETIC_PRIVATE', 'futureRegion': 'test'}
        for node in (provider, provider['localUsage'], provider['localUsage']['totals']['today'],
                     provider['limits'], provider['limits']['windows'][0], provider['cachedLimits'],
                     provider['limits']['costUsage'], provider['limits']['costUsage']['entries'][0]):
            node['futureMetadata'] = {'notes': ['SYNTHETIC_PRIVATE', 1]}
        sparse = copy.deepcopy(originals)
        provider = sparse['providers'][0]
        for key in ('updatedAt', 'message', 'plan', 'costUsage', 'state'):
            provider['limits'].pop(key, None)
        provider['limits']['windows'] = [{'name': 'Window', 'id': 'window'}]
        provider['localUsage']['totals']['today'] = {}
        for name, fixture_data in [('nested-fields', extended), ('sparse-records', sparse)]:
            file = data / (name + '.json')
            file.write_text(json.dumps(fixture_data), encoding='utf8')
            for command in ('usage', 'limits', 'tokens'):
                for fmt in ('json', 'text'):
                    argv = [command, '--snapshot', file, '--format', fmt]
                    compare(f'native {name} {command} {fmt}', argv, native_env, native_cases)
                    code, stdout, stderr = execute(candidate, argv, native_env)
                    assert code == 0 and not stderr and b'SYNTHETIC_PRIVATE' not in stdout
        # These exact values and their adjacent doubles must survive both readers.
        round_trip = copy.deepcopy(cost_snapshot)
        round_trip['providers'] = round_trip['providers'][:1]
        limits = round_trip['providers'][0]['limits']
        values = [2.0**-25, -2.0**-25, 2.0**-958, -2.0**-958, 1e-305, 1e21]
        limits['costUsage']['entries'] = [
            {'date': '2024-02-29', 'cost': v, 'estimatedCost': math.nextafter(v, 0.0)}
            for v in values
        ]
        limits['windows'] = [dict(limits['windows'][0], id=f'q{i}', usedPercent=abs(v))
                             for i, v in enumerate(values)]
        check_round_trip(round_trip, data/'round-trip.json', 'native binary64 export', values, native_cases)
        round_trip['generatedAt'] = '2023-06-15T09:20:10'
        check_round_trip(round_trip, data/'round-trip-local.json', 'native local binary64 export', values, native_cases)
        round_trip['generatedAt'] = '2023-06-15T09:20:10-00:00'
        check_round_trip(round_trip, data/'round-trip-zero-offset.json', 'native zero offset binary64', values, native_cases)
        stamp = originals['generatedAt']
        for index, value in enumerate(('2024-11-03T01:30-04', '2024-02-29T23:59Z', '2024-10-06T02:14:29.+10:30',
                                       '2024-03-10T02:30:00.1234567891234567-07:00')):
            path = data / f'offset-{index}.json'
            path.write_text(source.replace(stamp, value), encoding='utf-8')
            for fmt in ('json', 'text'):
                compare(f'native explicit offset {index} {fmt}', ['usage', '--snapshot', path, '--format', fmt], native_env, native_cases)
        for index, value in enumerate(('2024-02-29', '2024-02-29T23:59', '2024-11-03T01:30:00',
                                       '2024-03-10T02:30:00.1234567891234567')):
            path = data / f'wall-{index}.json'
            path.write_text(source.replace(stamp, value), encoding='utf-8')
            for fmt in ('json', 'text'):
                compare(f'native local {index} {fmt}', ['usage', '--snapshot', path, '--format', fmt], native_env, native_cases)
        for index, value in enumerate(('1970-01-01T00:00:00Z', '2024-02-29T23:59:59.00000000Z',
                                       '2024-03-01T00:00:00.12000Z', '2023-06-15T09:20:10.1234567891234567Z')):
            path = data / f'utc-{index}.json'
            path.write_text(source.replace(stamp, value), encoding='utf-8')
            for fmt in ('json', 'text'):
                compare(f'native UTC {index} {fmt}', ['usage', '--snapshot', path, '--format', fmt], native_env, native_cases)
        for charset,bom in [('utf-8',b'\xef\xbb\xbf'),('utf-16-be',b'\xfe\xff'),('utf-16-le',b'\xff\xfe'),('utf-32-be',b'\0\0\xfe\xff'),('utf-32-le',b'\xff\xfe\0\0')]:
            blob=data/charset;blob.write_bytes(bom+source.encode(charset))
            compare('native BOM '+charset,['usage','--snapshot',blob,'--format','json'],registry=native_cases)
        if os.name=='posix':
            for culture in ('ko_KR.UTF-8','de_DE.UTF-8'):
                for cmd in ('usage','limits','tokens'):
                    compare('native '+culture+' '+cmd,[cmd,'--snapshot',data/'medium.json'],dict(env,LC_ALL=culture,LANG=culture,TZ='UTC'),native_cases)
        histories = {}
        for size, count, hidden_cost, model_length in (("at-512", 512, False, 0), ("past-512", 513, False, 0),
                ("ten-thousand", 10000, False, 0), ("hidden", 10000, True, 0), ("large-file", 3500, False, 700)):
            sample = with_history(originals, count, hidden=hidden_cost, model_size=model_length)
            history_file = data / ("history-" + size + ".json")
            # A reader accepts escaped JSON field names and UTF-16 on disk as well.
            contents = json.dumps(sample, separators=(",", ":"))
            if size == "large-file":
                contents = contents.replace('"entries":', '"entr\\u0069es":')
            history_file.write_bytes(contents.encode("utf-16" if size == "large-file" else "utf-8"))
            histories[size] = history_file
            for command, output in (("usage", "json"), ("limits", "text"), ("tokens", "json")):
                compare(f"native history {size} {command} {output}", [command, "--snapshot", history_file, "--format", output],
                        native_env, native_cases)
                assert native_cases[-1]["status"] == 0
        catalog = json.loads((repo/'Windows/src/CodeRim.Core/Resources/providers.json').read_bytes())
        provider_ids = [item['id'] for item in catalog]
        stream_path = data/'provider-stream.json'
        for label, wire in valid_streams(provider_ids):
            stream_path.write_bytes(wire)
            commands = [('tokens', 'json')]
            if label in ('large-active-and-cached-windows', 'providers-first-escaped-key'):
                commands = [(cmd, fmt) for cmd in ('usage', 'tokens', 'limits') for fmt in ('text', 'json')]
            for cmd, fmt in commands:
                argv = [cmd, '--snapshot', stream_path, '--format', fmt]
                both_names = label.startswith('escaped-provider-names-')
                if label != 'zero-providers' and not both_names:
                    argv += ['--provider', 'codex']
                stdout = compare(f'stream {label} {cmd} {fmt}', argv, native_env, native_cases)
                assert native_cases[-1]['status'] == 0
                if both_names:
                    names = [row['name'] for row in json.loads(stdout)['providers']]
                    assert names == ['codex 🧪', 'claude\nprovider'], names
    finally: hidden.rename(host)
    for label, wire, expected in fallback_streams(provider_ids):
        stream_path.write_bytes(wire)
        argv = ['tokens', '--provider', 'codex', '--snapshot', stream_path, '--format', 'json']
        compare('stream fallback ' + label, argv, native_env)
        assert cases[-1]['status'] == expected, label
    invalid_histories = [("over-count", with_history(originals, 10001)),
                         ("hidden-negative", with_history(originals, 513, hidden=True))]
    invalid_histories[1][1]["providers"][0]["cachedLimits"]["costUsage"]["entries"][-1]["inputTokens"] = -1
    for label, invalid_history in invalid_histories:
        path = data / (label + ".json")
        path.write_text(json.dumps(invalid_history), encoding="utf8")
        compare("reject history " + label, ["tokens", "--snapshot", path, "--format", "json"])
        assert cases[-1]["status"] == 1

    for name, stamp in [('floor', '0001-01-01T00:00:00.0000001-00'),
                        ('early', '0042-02-03T12:30+00'),
                        ('ceiling', '9999-12-31T09:59:59.9999999-14')]:
        path = data / ('calendar-' + name + '.json')
        path.write_text(json.dumps(dict(originals, generatedAt=stamp)), encoding='utf8')
        zones = [('en_US', 'America/St_Johns'), ('de_DE', 'Europe/Berlin'),
                 ('ko_KR', 'Asia/Kathmandu')] if os.name == 'posix' else [(None, None)]
        for culture, zone in zones:
            display_env = dict(env, LC_ALL=culture + '.UTF-8', TZ=zone) if culture else env
            compare(f'calendar {name} {culture}', ['usage', '--snapshot', path], display_env)
    # A case variant of a known property exercises the managed stdin fallback.
    round_trip['SchemaVersion'] = 33
    check_round_trip(round_trip, data/'round-trip-typed-extension.json', 'typed binary64 export', values, cases)
    for mode in ('usage','tokens','limits'):
        for period in ('today','week','month','all-time'):
            for fmt in ('text','json'):
                compare(mode+period+fmt,[mode,'--snapshot',data/'medium.json','--provider','codex','--period',period,'--format',fmt])
    for idx,argv in enumerate([[],['--help'],['usage','--help'],['version','--format','xml'],['--provider','codex','--provider','bad'],
        ['--watch','-1'],['--watch','999999999999999'],['--watch','bad'],['--watch','2','--version'],['--no-color','--pretty','--version'],
        ['--snapshot',''],['tokens','--snapshot',data/'missing'],['limits','--snapshot',data/'absent'/'file'],['unknown'],['--what'],
        ['claude-connect','--help'],['claude-disconnect','--version'],['claude-status','--bad'],['claude-session-start','--help']]):
        compare('options'+str(idx),argv)
    # Unknown wire shapes and all supported BOMs are compared using the real typed
    # reader receiving the original bytes on stdin. Hooks/foreign accounts never run.
    def variant(label,mutate):
        wire=copy.deepcopy(originals);mutate(wire)
        target=data/label;target.write_text(json.dumps(wire,ensure_ascii=False),encoding='utf8');return target
    unusual=[variant('extra',lambda v:v.update(unknown={'more':[1]})),
             variant('local-wall-clock', lambda v:v.update(generatedAt='2026-01-02T03:04:05')),
             alias_path,
             variant('negative-zero-offset', lambda v:v.update(generatedAt='2026-01-02T03:04:05-00:00')),
             variant('bad-disabled',lambda v:v['providers'][4]['localUsage']['totals']['week'].update(cachedInputTokens=99999999)),
             variant('escaped',lambda v:v['providers'][0].update(name='é e\u0301 · 한글 😀 +<>&\'"\\')),
             variant('null-local',lambda v:v['providers'][0].update(localUsage=None)),
             variant('alias-date',lambda v:v.update(generatedAt='2023-06-15T09:20:10.123456789Z')),
             variant('private-label',lambda v:v['providers'][0]['limits'].update(account=dict(label='SYNTHETIC_PRIVATE',source='Example')))]
    # Validation covers cached histories even when the command selects another provider.
    for field, bad_value in [('date', '1900-02-29'), ('requests', -1), ('model', 'x' * 1025)]:
        wire = copy.deepcopy(originals)
        bad = copy.deepcopy(history)
        bad['entries'][-1][field] = bad_value
        wire['providers'][4]['cachedLimits']['costUsage'] = bad
        path = data / f'invalid-cost-{field}.json'
        path.write_text(json.dumps(wire), encoding='utf8')
        argv = ['tokens', '--provider', 'codex', '--snapshot', path, '--format', 'json']
        compare('invalid cached cost history ' + field, argv)
        assert cases[-1]['status'] == 1
    for index, metadata in enumerate([
        {'source': ''}, {'source': None}, {'label': 'missing source'},
        {'source': ' QA'}, {'source': 'QA', 'label': 'a' * 257},
        {'source': 'QA', 'label': 'inside\u0085text'}, {'source': 'QA', 'region': 'unsupported'},
        {'source': 'QA', 'region': []}, {'source': 'QA', 'label': 'ends\u00a0'},
    ]):
        wire = copy.deepcopy(originals)
        # Exercise validation before both the command and provider filters.
        provider = wire['providers'][0 if index % 2 else 4]
        field = 'cachedLimits' if index % 2 else 'limits'
        provider[field]['account'] = metadata
        path = data / f'invalid-account-{index}.json'
        path.write_text(json.dumps(wire), encoding='utf8')
        argv = ['tokens', '--provider', 'codex', '--snapshot', path, '--format', 'json']
        compare(f'invalid display metadata {index}', argv)
        assert cases[-1]['status'] == 1
    text=(data/'medium.json').read_text(encoding='utf8')
    for charset,bom in [('utf-8',b'\xef\xbb\xbf'),('utf-16-be',b'\xfe\xff'),('utf-16-le',b'\xff\xfe'),('utf-32-be',b'\0\0\xfe\xff'),('utf-32-le',b'\xff\xfe\0\0')]:
        path=data/charset;path.write_bytes(bom+text.encode(charset));unusual.append(path)
    malformed={'invalid-json':b'{','empty-file':b'', 'over-limit':b'x'*(8*1024*1024+1),'wrong-root':b'[]',
        'odd-be':b'\xfe\xff'+text.encode('utf-16-be')+b'\x00',
        'unpaired-be':b'\xfe\xff'+text.replace('sample','sam\ud800ple',1).encode('utf-16-be','surrogatepass'),
        'utf32-range':b'\0\0\xfe\xff'+text.encode('utf-32-be')+b'\0\x11\0\0',
        'duplicate-schema':text.replace('"schemaVersion": 1,','"schemaVersion": false,"schemaVersion": 1,',1).encode('utf8')}
    for name,payload in malformed.items():path=data/name;path.write_bytes(payload);unusual.append(path)
    for path in unusual:
        for cmd,fmt in [('tokens','text'),('usage','json')]:
            compare(path.name+cmd,[cmd,'--snapshot',path,'--format',fmt])
    # Redirected textual rendering uses the actual platform culture (xUnit startup
    # hooks are for the test process only). The Rust binary defers custom CLR cultures.
    for culture in ('en-US','de-DE','ko-KR','ar-SA'):
        # A published single-file app cannot reliably load a framework-dependent startup
        # hook using unsupported probing paths. Use the matching original managed entry
        # point for this explicit cross-culture dimension only on ordinary assemblies.
        if args.rid:continue
        cultured=dict(env,DOTNET_STARTUP_HOOKS=str(fixture),CODERIM_QA_CLI_CULTURE=culture,TZ='UTC')
        compare('custom culture '+culture,['usage','--snapshot',data/'small.json'],cultured)
    # A new file identity takes effect on the next iteration; the second frame takes
    # the memory-to-stdin compatibility path and never needs to reopen the original name.
    console_result = None
    if os.name == 'nt':
        private = subprocess.STARTUPINFO()
        private.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        private.wShowWindow = subprocess.SW_HIDE
        receipt = base / 'private-console.json'
        probe = subprocess.run([sys.executable, here/'console_check.py', incumbent, native, data/'small.json', receipt],
                               env=env, creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=private,
                               capture_output=True, timeout=100)
        if probe.returncode:
            raise RuntimeError("Private Windows console fixture failed: " + probe.stderr.decode('utf8', 'backslashreplace'))
        console_result = json.loads(receipt.read_text(encoding='utf8'))
        watch_results = console_result.pop('redirectedWatch')
    else:
        watch_env = dict(env, LC_ALL='en_US.UTF-8', TZ='UTC')
        watch_results = compare_watch_frames(incumbent, native, data/'small.json', watch_env, None)
    hook_results={}
    if args.synthetic_hook_install:
        assert os.name=='nt' and args.rid
        for label,exe in [('legacy',oracle),('rust',candidate)]:
            config=base/(label+'-synthetic-hook');config.mkdir();settings=config/'settings.json'
            original={'schema':'synthetic','statusLine':{'type':'command','command':'echo CodeRim synthetic original'}}
            settings.write_text(json.dumps(original),encoding='utf8')
            isolated=dict(env,CLAUDE_CONFIG_DIR=str(config))
            blocked=execute(exe,['claude-connect'],isolated)
            linked=execute(exe,['claude-connect','--replace-statusline'],isolated)
            installed=json.loads(settings.read_bytes())
            removed=execute(exe,['claude-disconnect'],isolated)
            assert blocked[0]==1 and linked[0]==removed[0]==0 and installed['statusLine']!=original['statusLine']
            assert json.loads(settings.read_bytes())==original
            hook_results[label]=[hashlib.sha256(x[1]+x[2]).hexdigest() for x in [blocked,linked,removed]]
        assert hook_results['legacy']==hook_results['rust']
    def process_sample(exe,argv):
        start=time.perf_counter()
        with tempfile.TemporaryFile() as output:
            child=subprocess.Popen([*exe,*map(str,argv)],env=fairenv,stdout=output,stderr=subprocess.PIPE)
            if hasattr(os,'wait4'):
                _,status,usage=os.wait4(child.pid,0);child.returncode=os.waitstatus_to_exitcode(status)
                rss=usage.ru_maxrss*(1 if sys.platform=='darwin' else 1024);cpu=usage.ru_utime+usage.ru_stime
            else:
                import ctypes
                from ctypes import wintypes
                class Counters(ctypes.Structure):
                    _fields_=[('cb',wintypes.DWORD),('faults',wintypes.DWORD),('peak',ctypes.c_size_t),('other',ctypes.c_size_t*7)]
                kernel=ctypes.WinDLL('kernel32',use_last_error=True)
                handle=wintypes.HANDLE(int(child._handle));child.wait(timeout=30)
                metric=kernel.K32GetProcessMemoryInfo;metric.argtypes=[wintypes.HANDLE,ctypes.POINTER(Counters),wintypes.DWORD]
                memory=Counters();memory.cb=ctypes.sizeof(memory);rss=memory.peak if metric(handle,ctypes.byref(memory),memory.cb) else None
                times=kernel.GetProcessTimes;times.argtypes=[wintypes.HANDLE]+[ctypes.POINTER(wintypes.FILETIME)]*4
                moments=[wintypes.FILETIME() for _ in range(4)]
                if not times(handle,*(ctypes.byref(t) for t in moments)):raise ctypes.WinError(ctypes.get_last_error())
                cpu=sum((t.dwHighDateTime<<32)+t.dwLowDateTime for t in moments[2:])/10_000_000
            if child.returncode:raise AssertionError(child.stderr.read()[:200])
            output.seek(0);digest=hashlib.sha256(output.read()).hexdigest()
        return dict(wallMs=(time.perf_counter()-start)*1000,cpuMs=cpu*1000,peakRss=rss,checksum=digest)
    fairenv=env if os.name=='nt' else dict(env,LANG='en_US.UTF-8',LC_ALL='en_US.UTF-8',TZ='UTC')
    bench={}
    for label,argv in [('version',['version']),('tokens-text',['tokens','--snapshot',data/'small.json']),
        ('usage-json',['usage','--snapshot',data/'medium.json','--format','json']),('limits-text',['limits','--snapshot',data/'large.json']),
        ('native-utf16',['tokens','--snapshot',data/'utf-16-be']),
        ('native-utc-epoch',['usage','--snapshot',data/'utc-0.json','--format','json']),
        ('native-utc-fraction',['usage','--snapshot',data/'utc-3.json','--format','json']),
        ('native-root-extension',['tokens','--snapshot',data/'extra']),
        ('native-cost-history',['usage','--snapshot',cost_path,'--format','json']),
        ('native-full-cost-history',['usage','--snapshot',histories['ten-thousand'],'--format','json']),
        ('native-display-account',['usage','--snapshot',data/'display-accounts.json','--format','json']),
        ('native-nested-fields',['usage','--snapshot',data/'nested-fields.json','--format','json']),
        ('native-sparse-records',['usage','--snapshot',data/'sparse-records.json','--format','json']),
        ('native-local-wall-clock',['tokens','--snapshot',data/'local-wall-clock']),
        ('native-negative-zero-offset',['tokens','--snapshot',data/'negative-zero-offset']),
        ('native-punctuated-fields',['tokens','--snapshot',punctuation]),
        ('typed-extension',['tokens','--snapshot',data/'typed-extension'])]:
        samples={m:[] for m in ['legacy','rust']}
        for pair in range(7):
            for mode in (('legacy','rust') if pair%2==0 else ('rust','legacy')):
                samples[mode].append(process_sample(oracle if mode=='legacy' else candidate,argv))
        assert len({r['checksum'] for side in samples.values() for r in side})==1
        if label=='typed-extension':
            # The elapsed time includes the child. Parent-only process RSS/CPU is not a tree measurement.
            for sample in samples['rust']:sample.pop('cpuMs');sample.pop('peakRss')
        bench[label]=samples
    args.output.write_text(json.dumps(dict(native=native_cases,cases=cases,watch=watch_results,console=console_result,syntheticHooks=hook_results,benchmarks=bench,binarySha256=hashlib.sha256(binary.read_bytes()).hexdigest()),indent=2)+'\n')
    if args.artifacts:
        args.artifacts.mkdir(parents=True,exist_ok=True)
        for source in [native,host,repo/'Rust/windows-cli/THIRD-PARTY-NOTICES.txt',repo/'Rust/windows-cli/README.md']:
            shutil.copy2(source,args.artifacts/source.name)
    print(f'{len(native_cases)} native-alone and {len(cases)} complete candidate CLI comparisons.')
