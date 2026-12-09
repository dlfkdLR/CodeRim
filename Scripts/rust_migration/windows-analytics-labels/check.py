"""Compare the dashboard's read-only session and project name lookup against the public implementation."""
import argparse
import ctypes
from contextlib import closing, contextmanager
import hashlib
import json
import math
import os
import platform
import re
import sqlite3
import statistics
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--reference-source', type=Path, required=True)
parser.add_argument('--library', type=Path, required=True)
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
reference = args.reference_source.resolve(strict=True)
library = args.library.resolve(strict=True)
sha = lambda b: hashlib.sha256(b).hexdigest()
env = dict(os.environ, DOTNET_CLI_TELEMETRY_OPTOUT='1')
report = {'architecture': platform.machine(), 'system': platform.system(), 'library': sha(library.read_bytes()),
          'commits': {name: subprocess.check_output(['git', '-C', source, 'rev-parse', 'HEAD'], text=True).strip()
                      for name, source in [('public', reference), ('candidate', ROOT)]}, 'cases': {}, 'performance': {}}
schema = ('CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,rollout_path TEXT,name TEXT,'
          'agent_nickname TEXT,project_id TEXT,source TEXT,archived INTEGER)')
def thread_id(i):
    raw = sha(f'synthetic-query-{i}'.encode())[:32]
    parts = [raw[:8],raw[8:12],raw[12:16],raw[16:20],raw[20:]]
    return '-'.join(s.upper() if n % 2 == 0 else s for n, s in enumerate(parts))

def variants(id):
    return list(dict.fromkeys([id, id.lower(), id.upper()]))

def digest(text):
    return sha(text.encode()).upper()

def db_bytes(path):
    return {p.name:sha(p.read_bytes()) for p in [path,Path(str(path)+'-wal')] if p.exists()}

@contextmanager
def database(path):
    with closing(sqlite3.connect(path)) as connection, connection:
        yield connection


def check_native_keys():
    u16, u64, u8 = ctypes.c_uint16, ctypes.c_uint64, ctypes.c_uint8
    loaded = ctypes.CDLL(str(library))
    keys = loaded.cr_windows_analytics_label_keys
    keys.argtypes = [ctypes.POINTER(u16), ctypes.c_size_t, ctypes.POINTER(u64), ctypes.POINTER(u8)]
    keys.restype = ctypes.c_int
    cases = 0
    guard = 0xad
    for i in range(256):
        text = (thread_id(i),thread_id(i).upper(),thread_id(i).lower(),'11111111-1111-4111-8111-111111111111')[i%4]
        utf16 = (u16 * len(text))(*map(ord,text))
        digests = [hashlib.sha256(s.encode('ascii')).digest() for s in variants(text)]
        for mask in range(1 << len(digests)):
            prefixes = (u64 * 64)()
            for n, value in enumerate(digests):
                if mask & (1 << n):
                    prefix = int.from_bytes(value[:2],'big') >> 4
                    prefixes[prefix // 64] |= 1 << (prefix % 64)
            expected = b''.join(value for value in digests
                                if prefixes[(int.from_bytes(value[:2],'big') >> 4) // 64]
                                & (1 << ((int.from_bytes(value[:2],'big') >> 4) % 64)))
            buf = (u8 * 98)(*([guard] * 98))
            out = ctypes.cast(ctypes.byref(buf,1),ctypes.POINTER(u8))
            if keys(utf16, len(text), prefixes, out) != len(expected) // 32:
                raise AssertionError(f"Incorrect digest count for input {i}, mask {mask}")
            if bytes(buf) != bytes([guard]) + expected + bytes([guard]) * (97 - len(expected)):
                raise AssertionError(f"Unexpected digest order or buffer overwrite for input {i}, mask {mask}")
            cases += 1
    invalid = (u16 * 1)(0x2002)
    overlong = (u16 * 38)(*utf16, ord("a"), ord("b"))
    for args in [(None,1,prefixes,out),(invalid,1,None,out),(invalid,1,prefixes,None),
                 (utf16,0,prefixes,out),(overlong,38,prefixes,out),(invalid,1,prefixes,out)]:
        before = bytes(buf)
        if keys(*args) != -1 or before != bytes(buf):
            raise AssertionError("Invalid key request was accepted or modified the output buffer")
    return {'orderedDigestAndGuardCases': cases, 'rejections': 6}

report['nativeKeys'] = check_native_keys()
args.output.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
with tempfile.TemporaryDirectory(prefix='coderim-analytics-labels-',dir=Path(tempfile.gettempdir()).resolve()) as temp:
    work = Path(temp)
    scan_root = work/'usage'
    scan_root.mkdir()
    usage = {'input_tokens':21,'output_tokens':4,'cached_input_tokens':0}
    lines = [{'type':'session_meta','payload':{'id':'synthetic-label-scan','cwd':'C:/fixture'}},
             {'type':'event_msg','timestamp':'2026-05-02T03:04:05Z','ordinal':1,'payload':{'type':'token_count',
              'info':{'last_token_usage':usage,'total_token_usage':usage}}}]
    (scan_root/'one.jsonl').write_text(''.join(json.dumps(row)+'\n' for row in lines),encoding='utf8')
    binaries = {}
    for side, source in [('public',reference),('candidate',ROOT)]:
        out = work/('build-'+side)
        command = ['dotnet','build',HERE/'Labels.csproj','-c','Release','-m:1','-p:NuGetAudit=false',
                   '-p:CodeRimSource='+str(source),'--artifacts-path',out]
        if side == 'candidate':
            command += ['-p:CodeRimRustAccounting=true','-p:CodeRimRustAccountingLibrary='+str(library)]
        subprocess.run(command,check=True,env=env)
        binaries[side]=out/'bin/Labels/release/CodeRim.Core.Tests.dll'
    def run(side,state,keys,runs=1,cancel=False,rows=True,desktop=None,preload=True):
        job=work/'query.json'
        job.write_text(json.dumps({'Keys':keys,'State':str(state),'Desktop':str(desktop) if desktop else None,
                                   'Cancel':cancel,'Runs':runs,'IncludeRows':rows,'ScanRoot':str(scan_root) if preload else None}),encoding='utf-8')
        result=json.loads(subprocess.check_output(['dotnet',binaries[side],job],env=env))
        initial = side == 'candidate' and preload
        if result['bridgeBefore'] is not initial or type(result['bridgeAfter']) is not bool:
            raise AssertionError(f"Unexpected bridge state for {side} (preload={preload})")
        if rows and result['bridgeAfter'] is not initial:
            raise AssertionError(f"Functional lookup changed the bridge state on {side}")
        count, samples, fingerprint = result['count'], result['samples'], result['digest']
        if type(count) is not int or count < 0 or not isinstance(samples, list):
            raise AssertionError(f"Invalid result shape on {side}")
        if cancel:
            if (result['error'] != 'cancelled' or samples or count != 0
                    or result['rows'] is not None or fingerprint is not None):
                raise AssertionError(f"Pre-cancelled lookup returned data on {side}")
            return result
        if (result['error'] is not None or len(samples) != runs
                or not isinstance(fingerprint, str) or not re.fullmatch(r'[0-9A-F]{64}', fingerprint)):
            raise AssertionError(f"Incomplete label lookup on {side}, expected {runs} samples")
        if rows:
            if not isinstance(result['rows'], list) or len(result['rows']) != count:
                raise AssertionError(f"Incorrect label row count on {side}")
        elif result['rows'] is not None:
            raise AssertionError(f"Unexpected benchmark rows on {side}")
        for sample in samples:
            elapsed, allocated = sample['elapsedUs'], sample['allocated']
            if (type(elapsed) not in (float, int) or not math.isfinite(elapsed) or elapsed < 0
                    or type(allocated) is not int or allocated < 0):
                raise AssertionError(f"Invalid measurement on {side}")
        return result
    def compare(label,state,keys,expected=None,**options):
        sides={s:run(s,state,keys,**options) for s in binaries}
        values={s:{k:v for k,v in r.items() if k not in ('samples','bridgeBefore','bridgeAfter')} for s,r in sides.items()}
        if values['public'] != values['candidate']:
            raise AssertionError(f"Public and candidate labels differ for {label}")
        if expected is not None:
            if values['public']['rows'] != expected:
                raise AssertionError(f"Unexpected public label rows for {label}")
        report['cases'][label]=values['candidate']
    state=work/'labels.sqlite';desktop=work/'desktop.sqlite'
    with database(state) as conn, database(desktop) as local:
        conn.execute('PRAGMA journal_mode=WAL')
        conn.execute(schema)
        conn.execute('CREATE TABLE projects(id TEXT,name TEXT)')
        conn.execute("INSERT INTO projects VALUES('p','Local project')")
        local.execute('CREATE TABLE local_thread_catalog(thread_id TEXT,host_id TEXT,display_title TEXT,source_updated_at REAL)')
        first=thread_id(1);second=thread_id(2);padded='\u2002'+thread_id(3)
        all_ids=[first,second,padded,'11111111-1111-4111-8111-111111111111']
        for i,id in enumerate(all_ids):
            conn.execute("INSERT INTO threads VALUES(?,?,?,'unused',?,NULL,'p',NULL,?)",(id,'Title '+str(i),'C:/sample', 'Explicit' if i==0 else None,i==1))
        local.execute("INSERT INTO local_thread_catalog VALUES(?,'local','Desktop title',19)",(second,))
        local.execute("INSERT INTO local_thread_catalog VALUES(?,'remote','Remote title',20)",(second,))
        conn.commit();local.commit()
        keys=[digest(v) for id in all_ids for v in variants(id)]
        mixed=[s.lower() for s in keys]+keys+['x','0'*64,'f'*63,'Ｇ'*64]
        before=(db_bytes(state),db_bytes(desktop))
        compare('original, case variants, whitespace, archived, title sources and numeric id',state,mixed,
                [[digest(v),['Explicit','Desktop title','Title 2','Title 3'][i],'Local project'] for i,id in enumerate(all_ids) for v in variants(id)],desktop=desktop)
        compare('empty request',state,[],[],desktop=desktop)
        compare('no match',state,['0'*64],[],desktop=desktop)
        compare('missing file',work/'missing.sqlite',mixed,[])
        compare('pre-cancel',state,mixed,cancel=True)
        if before != (db_bytes(state), db_bytes(desktop)):
            raise AssertionError("The label lookup modified the state or desktop database")
        conn.execute("INSERT INTO threads (id,title) VALUES(?,?)",(first.lower(),'Ambiguous'));conn.commit()
        compare('ambiguous matched ID',state,[digest(first.lower())],[])
        compare('unmatched ambiguous sibling',state,[digest(second)],[[digest(second),'Desktop title','Local project']],desktop=desktop)
    over=work/'over.sqlite'
    with database(over) as db:
        db.execute(schema);db.execute('INSERT INTO threads (id) VALUES(?)',(first,))
        db.executemany("INSERT INTO threads (id) VALUES('invalid')",( () for _ in range(50000)))
    compare('50001 rows discard earlier matches',over,[digest(first)],[])
    for size in [4,128,2048,8192]:
        source=work/f'size-{size}.sqlite'
        with database(source) as conn:
            conn.execute(schema)
            conn.executemany("INSERT INTO threads(id,title,cwd,archived) VALUES(?,?,?,?)",
                             ((thread_id(i),'Task '+str(i),'C:/Work/Project',i%2) for i in range(size)))
        densities = [('sparse',max(2,size//16)),('dense',2)]
        if size == 8192:
            densities.append(('dense-single',2))
        for density,stride in densities:
            keys=[digest(v).lower() for i in range(0,size,stride) for v in ([thread_id(i)] if density=="dense-single" else variants(thread_id(i)))]
            expected=len(keys)
            for i in range(5):
                keys.append(digest('absent-'+str(i)))
            for phase in (['after-scan','cold'] if size in (4,128,8192) else ['after-scan']):
                preload = phase=='after-scan'
                samples={s:[] for s in binaries}
                before=db_bytes(source)
                orders = [('public','candidate'),('candidate','public'),('candidate','public'),('public','candidate')]
                repetitions = 6 if size == 8192 and preload and density.startswith('dense') else 1
                for order in orders * repetitions:
                    comparable={}
                    for side in order:
                        r=run(side,source,keys,runs=6,rows=False,preload=preload)
                        if r['count'] != expected:
                            raise AssertionError(f"Unexpected lookup count for {size}-{density}-{phase} on {side}")
                        if r['bridgeAfter'] != (side == 'candidate' and (preload or size > 128)):
                            raise AssertionError(f"Unexpected final bridge state for {size}-{density}-{phase} on {side}")
                        comparable[side]=r['digest'];samples[side].append(r['samples'])
                    if comparable['public'] != comparable['candidate']:
                        raise AssertionError(f"Label digests differ for {size}-{density}-{phase}")
                if before != db_bytes(source):
                    raise AssertionError(f"Label lookup modified the {size}-{density}-{phase} database")
                medians={s:{name:{metric:statistics.median(q[metric] for proc in samples[s] for i,q in enumerate(proc)
                                                            if (i==0 if name=='first' else i>=2))
                                  for metric in ['elapsedUs','allocated']}
                            for name in ['first','warm']} for s in binaries}
                report['performance'][f'{size}-{density}-{phase}']={'rows':size,'requestedMatches':expected,'samples':samples,'medians':medians}
                args.output.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
                print(size,density,phase,{s:round(v['warm']['elapsedUs']) for s,v in medians.items()},flush=True)
args.output.write_text(json.dumps(report,indent=2)+'\n',encoding='utf-8')
