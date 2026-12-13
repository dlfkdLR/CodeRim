#!/usr/bin/env python3
"""Compare source-level MobileAppModel.apply with isolated ActivityKit and relay effects."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[2]

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--archive',type=Path,required=True)
    parser.add_argument('--arch',choices=['arm64','x86_64'],default='arm64')
    parser.add_argument('--benchmark',type=Path)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='coderim-reconcile-') as tmp:
        # Compile the three Swift files together in CI. Keep the original code generation
        # for optional performance comparisons against earlier reports.
        optimization = [] if args.benchmark else ["-whole-module-optimization"]
        binaries={}
        for name in ['release','native','rust']:
            out=Path(tmp)/name;out.mkdir()
            def source(path):
                if name=='release':return subprocess.check_output(['git','-C',ROOT,'show','v2.1.41:'+path],text=True)
                return (ROOT/path).read_text()
            units=[]
            for filename in ['MobileModels.swift','MobileRelayClient.swift']:
                p=out/filename;p.write_text(source('Sources/CodeRimShared/'+filename));units.append(p)
            app=source('iOS/CodeRimMobile/MobileAppModel.swift')
            a=app.index('    private func apply(_ response:');b=app.index('\n    }',a)+len('\n    }')
            method=app[a:b].replace('private func apply','func apply').replace('Activity<CodeRimActivityAttributes>', 'FixtureActivity')
            start = app.index("    private var credential:")
            end = app.index("    private var client:", start)
            storage = app[start:end].replace("private var credential: MobileCredential?", "var credential: FixtureCredential?")
            fixture = (HERE / "fixture.swift").read_text().replace("/* product apply */", method)
            p = out / "fixture.swift"
            p.write_text(fixture.replace("/* product credential storage */", storage))
            units.append(p)
            flags=['-D','CODERIM_RUST_MOBILE_SELECTION','-I',ROOT/'Rust/bridge/include',args.archive.resolve(),'-framework','CoreGraphics','-lsqlite3'] if name=='rust' else []
            exe=out/'replay'
            subprocess.run(['swiftc','-swift-version','6','-O',*optimization,'-parse-as-library','-target',args.arch+'-apple-macosx14.0',*units,*flags,'-o',exe],check=True)
            if args.arch == "x86_64" and platform.machine() == "arm64":
                # Sign each temporary executable before Rosetta translates it on Apple Silicon.
                subprocess.run(["codesign", "--force", "--sign", "-", exe], check=True)
            binaries[name]=exe
        def run(key,*argv):
            return subprocess.check_output(['sandbox-exec','-p','(version 1)(allow default)(deny network*)',binaries[key],*argv])
        traces={k:run(k) for k in binaries};assert traces['release']==traces['native']==traces['rust']
        print(args.arch,len(traces['release'].splitlines()),hashlib.sha256(traces['release']).hexdigest())
        # The pinned release applies the pending response if the new login reused the old token.
        # The current app must keep the replacement login's snapshot and ActivityKit state.
        common = [b"0 true 3 1 1 1 true 1", b"3 false none 1 0 0 false 0"]
        for name in binaries:
            reconnect = (b"4 true 3 1 1 1 true 1" if name == "release"
                         else b"4 false new-login 1 0 0 false 0")
            lines = run(name, "retry-login").splitlines()
            if lines != [*common, reconnect]:
                raise AssertionError((name, "retry-login", lines))
        print("Verified a retry across unchanged, replaced and reactivated logins.")
        # The released model continues after an ActivityKit update even if a new login took over.
        for name in binaries:
            same_login = [b"false 1 true 3 1 1", b"false 2 true 3 1,1 1"]
            replaced_login = ([b"true 1 true new-login 1 1", b"true 2 true new-login 1,1 1"] if name == "release"
                              else [b"true 1 false new-login 1 0", b"true 2 false new-login 1,0 0"])
            lines = run(name, "activity-login").splitlines()
            if lines != same_login + replaced_login:
                raise AssertionError((name, "activity-login", lines))
        print("Verified the remaining activity updates and follow action after a login change.")
        # Canonically equal tokens can have different raw bytes and different activity owners.
        owners = [(0, 1), (0, 1), (2,), (3,), (4,)]
        for name in binaries:
            expected = []
            for eligible in owners:
                for index in range(5):
                    updates = ["0"] * 5
                    if index in eligible:
                        updates[index] = "1"
                    accepted = "true" if index in eligible else "false"
                    expected.append(f"{accepted} {''.join(updates)}".encode())
            lines = run(name, "encoding").splitlines()
            if lines != expected:
                raise AssertionError((name, "encoding", lines))
        print("Verified activity ownership across 25 stored and request token pairs.")
        if args.benchmark:
            timings={k:[] for k in binaries};apply={k:[[],[],[],[]] for k in binaries};digests=set()
            for pair in range(9):
                modes=list(binaries)
                for k in modes[pair%3:]+modes[:pair%3]:
                    checksum,nanos,count,*buckets=map(int,run(k,'bench').split())
                    for i, spent in enumerate(buckets): apply[k][i].append(spent/(count//4))
                    timings[k].append(nanos/count);digests.add(checksum)
            assert len(digests)==1
            args.benchmark.write_text(json.dumps({'nsPerScenario':timings,'medians':{k:statistics.median(v) for k,v in timings.items()},'applyNsByActivityCount':{k:dict(zip([0,1,3,7],map(statistics.median,v))) for k,v in apply.items()},'checksum':digests.pop()},indent=2)+'\n')
if __name__=='__main__':
    main()
