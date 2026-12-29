"""Run the disposable engine and shell probes under isolated macOS homes."""
import ctypes, json, selectors, shutil, subprocess, sys, tempfile
from pathlib import Path
ROOT=Path.cwd()
assert ROOT.name=="idle-check"
sys.path.insert(0,str(ROOT/'after/compat/baseline/macos'))
import panel
lib=ctypes.CDLL(None,use_errno=True)
def start(edition,state,home):
    home.mkdir()
    program=home/'app-idle'
    shutil.copy2(ROOT/(edition.lstrip('~')+'-detail'),program)
    env={'HOME':str(home),'TMPDIR':str(home),'CFFIXED_USER_HOME':str(home),'PATH':'/usr/bin:/bin:/usr/sbin:/sbin','TZ':'UTC','LANG':'en_US.UTF-8','IDLE_TREATMENT':state}
    if edition.startswith("~"): env["IDLE_DEFER"]="1"
    profile='(version 1)(allow default)(deny network*)(deny file-read* file-write* (subpath (param "HOST")))(allow file-read* file-write* (subpath (param "SYNTH")))'
    profile+="".join("(allow file-read-metadata (literal "+json.dumps(str(d))+"))" for d in home.parents)
    child=subprocess.Popen(['/usr/bin/sandbox-exec','-D','HOST='+str(Path.home()),'-D','SYNTH='+str(home),'-p',profile,program],cwd=home,env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=(home/'err').open('wb'))
    return child

def snapshot(home):
    s=json.loads((home/'fake/snapshot.json').read_text())
    codex=next(row for row in s['providers'] if row['id']=='codex')
    assert codex['enabled'] and 'Synthetic local test' in json.dumps(codex),str(codex)[:350]
    assert codex["localUsage"]["totals"]["all-time"]["totalTokens"]==1200 and codex["limits"]["windows"][0]["usedPercent"]==60
    assert len([r for r in s["providers"] if r["enabled"]])==1
    return codex

def measure(edition, trial, home):
    p=start(edition, "closed", home)
    rows=[]
    identifiers={}
    try:
        with selectors.DefaultSelector() as sel:
            sel.register(p.stdout,selectors.EVENT_READ)
            for _ in range(30):
                if not sel.select(10): raise RuntimeError('No event for ten seconds')
                line=p.stdout.readline().decode().split()
                if line==['DONE']: break
                if not line or line[0]!='POINT':
                    raise RuntimeError(str(line)+(home/'err').read_text()[-650:])
                counters=panel.stats(lib,p)
                row=dict(stage=line[1],rss=round(counters['residentBytes']/1048576,3),footprint=round(counters['footprintBytes']/1048576,3))
                if line[1].startswith('close'):
                    snapshot(home)
                    row.update(step=int(line[2]),ticks=int(line[3]),monitors=int(line[4]),deferred=int(line[5]),windows=[])
                    for value in line[6:]:
                        identifier,owner,cls,bundle,visible,alpha,width,height=value.split(':')
                        uid=identifiers.setdefault(identifier,len(identifiers)+1)
                        row['windows'].append([uid,owner,cls,int(visible),float(alpha),float(width),float(height),bundle])
                rows.append(row)
                print(edition,trial,row,flush=True)
                if edition.startswith('~') and row['stage']=='close0': break
                p.stdin.write(b'next\n')
                p.stdin.flush()
            assert [r['step'] for r in rows if 'step' in r]==list(range(1 if edition.startswith('~') else 7))
    finally:
        if p.poll() is None: p.terminate()
        try: p.wait(timeout=3)
        except subprocess.TimeoutExpired: p.kill();p.wait()
    return dict(edition=edition,trial=trial,results=rows)
if __name__=='__main__':
    assert set(sys.argv[1:]) <= {'before','after','~before','~after'}
    output=[]
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        for i,v in enumerate(sys.argv[1:],1):
            output.append(measure(v,i,Path(tmp)/str(i)))
            (ROOT/'traces.json').write_text(json.dumps(output,indent=2)+'\n')
