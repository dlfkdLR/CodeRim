"""Run the disposable engine and shell probes under isolated macOS homes."""
import ctypes, json, platform, selectors, shutil, subprocess, sys, tempfile, time
from pathlib import Path
ROOT=Path.cwd()
assert ROOT.name=="idle-check"
sys.path.insert(0,str(ROOT/'after/compat/baseline/macos'))
import panel
lib=ctypes.CDLL(None,use_errno=True)
ratio=panel.clock_ratio(lib)
def start(edition,state,home):
    home.mkdir()
    program=home/'app-idle'
    shutil.copy2(ROOT/(edition+'-idle'),program)
    env={'HOME':str(home),'TMPDIR':str(home),'CFFIXED_USER_HOME':str(home),'PATH':'/usr/bin:/bin:/usr/sbin:/sbin','TZ':'UTC','LANG':'en_US.UTF-8','IDLE_TREATMENT':state}
    profile='(version 1)(allow default)(deny network*)(deny file-read* file-write* (subpath (param "HOST")))(allow file-read* file-write* (subpath (param "SYNTH")))'
    profile+="".join("(allow file-read-metadata (literal "+json.dumps(str(d))+"))" for d in home.parents)
    child=subprocess.Popen(['/usr/bin/sandbox-exec','-D','HOST='+str(Path.home()),'-D','SYNTH='+str(home),'-p',profile,program],cwd=home,env=env,stdout=subprocess.PIPE,stderr=(home/'err').open('wb'))
    try:
        with selectors.DefaultSelector() as ready:
            ready.register(child.stdout,selectors.EVENT_READ)
            if not ready.select(8) or (line:=child.stdout.readline().split())[:1]!=[b"READY"]:
                raise RuntimeError((home/'err').read_text()[-1000:])
        child.counts=list(map(int,line[1:]))
        assert len(child.counts)==2
        return child
    except BaseException:
        child.kill()
        child.wait()
        raise

def snapshot(home):
    s=json.loads((home/'fake/snapshot.json').read_text())
    codex=next(row for row in s['providers'] if row['id']=='codex')
    assert codex['enabled'] and 'Synthetic local test' in json.dumps(codex),str(codex)[:350]
    assert codex["localUsage"]["totals"]["all-time"]["totalTokens"]==1200 and codex["limits"]["windows"][0]["usedPercent"]==60
    assert len([r for r in s["providers"] if r["enabled"]])==1
    return codex

def main(secs,pairs):
    rows=[]
    result=dict(seconds=secs,pairs=pairs,system=platform.mac_ver()[0],arch=platform.machine(),cpu=panel.sysctl('machdep.cpu.brand_string'),nsPerTick=ratio,samples=rows)
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        running={}
        try:
            for pair in range(pairs):
                for state in ('collapsed','hidden','closed'):
                    for edition in (('before','after') if pair%2==0 else ('after','before')):
                        folder=Path(tmp)/f'{edition}-{state}-{pair}'
                        proc=start(edition,state,folder)
                        running[proc]=(edition,state,pair,folder)
                        print('ready',edition,state,pair,flush=True)
            time.sleep(4)
            for _,_,_,home in running.values(): snapshot(home)
            initial={p:panel.stats(lib,p) for p in running}
            time.sleep(secs)
            end={p:panel.stats(lib,p) for p in running}
            for p,(edition,state,pair,home) in running.items():
                b,e=initial[p],end[p]
                elapsed=(e['at']-b['at'])/1e9
                cpu=(e['cpu_ticks']-b['cpu_ticks'])*ratio/1e6
                row=dict(windows=p.counts,edition=edition,state=state,pair=pair+1,seconds=round(elapsed,3),cpuMs=round(cpu,4),oneCorePct=round(cpu/elapsed/10,5),pkg=e['packageIdleWakeups']-b['packageIdleWakeups'],irq=e['interruptWakeups']-b['interruptWakeups'],residentMiB=round(e['residentBytes']/1048576,3),footprintMiB=round(e['footprintBytes']/1048576,3))
                snapshot(home)
                rows.append(row)
                print(row,flush=True)
        finally:
            for p in running:
                if p.poll() is None: p.terminate()
            for p in running:
                try: p.wait(timeout=3)
                except subprocess.TimeoutExpired: p.kill();p.wait()
    (ROOT/f'result-{secs}-{pairs}.json').write_text(json.dumps(result,indent=2)+'\n')
if __name__=='__main__': main(int(sys.argv[1]),int(sys.argv[2]))
