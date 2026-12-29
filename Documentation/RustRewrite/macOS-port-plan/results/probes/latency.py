#!/usr/bin/env python3
"""Time real AppKit actions in copies using the built-in isolated --self-test-flow."""
import argparse
import csv
import math
import os
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]


def once(text, old, new):
    assert text.count(old) == 1, old
    return text.replace(old, new)


def instrument(rust, dest):
    shutil.copytree(rust, dest, ignore=shutil.ignore_patterns('target','.build','__pycache__'))
    logos = Path('Sources/CodeRim/Resources/ProviderLogos')
    shutil.copytree(rust.parent/logos, dest.parent/logos)
    native = dest/'platform/macos/src/native'
    flow = dest/'apps/desktop/src/engine/flow.rs'
    flow.write_text(once(flow.read_text(), 'app.dispatch(action)?;', '''app.dispatch(action)?;
    app.tick();
    coderim_macos::first_model(app.render());'''))
    with (native.parent/'lib.rs').open('a') as h:
        h.write('\npub use native::first_model;\n')

    # Count workspace registrations and outstanding dispatch_after callbacks.
    path = native/'mod.rs'
    src = path.read_text() + '\n' + """// Counters are only linked in disposable copies.
static SCHEDULED:AtomicU64=AtomicU64::new(0);
static OBSERVING:AtomicU64=AtomicU64::new(0);
static PANEL_TICKS:AtomicU64=AtomicU64::new(0);
static PREVIEW_LINKS:AtomicU64=AtomicU64::new(0);
thread_local!{
    static PREVIEW_OBSERVERS:RefCell<std::collections::BTreeMap<usize,usize>>=RefCell::new(std::collections::BTreeMap::new());
}
fn preview_count()->usize {
    PREVIEW_OBSERVERS.with(|m|m.borrow().values().sum())
}
fn preview_delta(id:usize, add:bool){
    PREVIEW_OBSERVERS.with(|m|{
        if add { *m.borrow_mut().entry(id).or_default()+=1; }
        else { m.borrow_mut().remove(&id); }
    })
}
"""
    src = once(src, 'let _ = DispatchQueue::main().after(when, move || {',
               '''SCHEDULED.fetch_add(1,Ordering::Relaxed);
        let _ = DispatchQueue::main().after(when, move || {
            SCHEDULED.fetch_sub(1,Ordering::Relaxed);''')
    src = src.replace('center.addObserver_selector_name_object(',
                      'OBSERVING.fetch_add(1,Ordering::Relaxed); center.addObserver_selector_name_object(')
    src = once(src, '.removeObserver(&self.delegate)', '.removeObserver(&self.delegate); OBSERVING.store(0,Ordering::Relaxed)')
    path.write_text(src+'\npub use smoke::first_model;\n')

    providers = native/'settings/providers.rs'
    if providers.is_file() and 'fn submit_provider_page(' in providers.read_text():
        flush = 'objc2_quartz_core::CATransaction::flush();'
        providers.write_text(once(providers.read_text(), flush,
                                  flush+' crate::native::smoke::submitted_parent();'))

    path = native/'smoke.rs'
    src = path.read_text() + '\n' + (HERE/'lifecycle.rs').read_text()
    src = once(src,'// SAFETY: Native button and picker targets belong to the',
               '''let step_start = std::time::Instant::now();
                STEP.with(|value|value.set(Some(step_start)));
                // SAFETY: Native button and picker targets belong to the''')
    src = once(src, 'shell.apply(next);', '''shell.apply(next);
                let dispatch=step_start.elapsed().as_secs_f64()*1000.;
                let submitted=autoreleasepool(|_|{
                    let sheet=shell.picker.borrow();
                    let root=sheet.as_ref().and_then(|p|p.panel.contentView());
                    display_view(root.as_deref().unwrap_or(&content),step_start,true)
                });
                println!("STEP {} {:.6} {:.6} {:.6}",i+1,dispatch,submitted,step_start.elapsed().as_secs_f64()*1000.);''')
    start = src.index('pub fn verify_flow(')
    text = once(src[start:], 'shell.shutdown();',
              '''if result.is_ok() && std::env::var_os("LIFECYCLE").is_some(){cycles(&shell);}
        shell.shutdown();
        if std::env::var_os("LIFECYCLE").is_some(){read_gauges(&shell,"shutdown",100);}''')
    path.write_text(src[:start]+text)

    path = native/'notch.rs'
    src = path.read_text()
    src = once(src, 'fn tick(&self, link: &CADisplayLink) {', '''fn tick(&self, link: &CADisplayLink) {
        super::PANEL_TICKS.fetch_add(1,std::sync::atomic::Ordering::Relaxed);''')
    # Leave the actual monitor handles and display link in place, but avoid
    # showing content and never use the host's pointer to drive a synthetic UI.
    src = re.sub(r'self.panel.setAlphaValue\([^)]+\);','self.panel.setAlphaValue(0.);',src)
    src = once(src, 'self.panel.orderFrontRegardless();',
               'self.panel.setAlphaValue(0.); self.panel.setIgnoresMouseEvents(true); self.panel.orderFrontRegardless();')
    src += '''
impl Notch {
    pub(in crate::native) fn lifecycle_gauges(&self)->(usize,usize,usize){
        let deadlines=usize::from(self.fold_deadline.get().is_some())+usize::from(self.clear_deadline.get().is_some());
        (usize::from(self.display_link.borrow().is_some()),self.monitors.borrow().len(),deadlines)
    }
}
'''
    path.write_text(src)
    path = native/'notch/input.rs'
    src = once(path.read_text(), 'fn cursor(&self, model: &DesktopState) {',
               'fn cursor(&self, model: &DesktopState) { if std::env::var_os("HOME").is_some(){return;}')
    path.write_text(re.sub(r'self.panel.setIgnoresMouseEvents\([^)]+\);',
                            'self.panel.setIgnoresMouseEvents(true);', src))
    path = native/'notch/paint.rs'
    src = path.read_text()
    if 'center.removeObserver(self);' in src:
        src = once(src,'center.removeObserver(self);',
                   'center.removeObserver(self); crate::native::preview_delta(self as *const _ as usize, false);')
        src = src.replace('center.addObserver_selector_name_object(',
                          'crate::native::preview_delta(self as *const _ as usize, true); center.addObserver_selector_name_object(')
        src = once(src,'link.invalidate();',
                   'link.invalidate(); crate::native::PREVIEW_LINKS.fetch_sub(1,std::sync::atomic::Ordering::Relaxed);')
        src = once(src,'state.link.replace(Some(link));',
                   'state.link.replace(Some(link)); crate::native::PREVIEW_LINKS.fetch_add(1,std::sync::atomic::Ordering::Relaxed);')
        path.write_text(src)


def build(rust, dest):
    instrument(rust, dest)
    target = dest.parent/'target'
    subprocess.run(['cargo','build','--offline','--locked','--release','-p','coderim-desktop'],
                   cwd=dest, env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
                   check=True, timeout=1200)
    return target/'release/coderim-desktop'



def run(binary, work, cycles):
    home = work/'home'
    tmp = work/'tmp'
    for path in (home, tmp):
        path.mkdir(parents=True)
    env = dict(PATH='/usr/bin:/bin', HOME=str(home), CFFIXED_USER_HOME=str(home),
               TZ='UTC', LANG='en_US.UTF-8', TMPDIR=str(tmp)+'/',
               CODEX_HOME=str(home/'.codex'), CLAUDE_CONFIG_DIR=str(home/'.claude'),
               CODERIM_PREVIEW_DATA_DIR=str(home/'preview'))
    if cycles:
        env['LIFECYCLE'] = '1'
    # The normal isolated AppKit flow only uses a fake reader and a new data directory.
    log = subprocess.run(['/usr/bin/sandbox-exec', '-p',
                          '(version 1) (allow default) (deny network*)',
                          binary, '--self-test-flow', work/'fixture'], cwd=work, env=env,
                         stdout=subprocess.PIPE, text=True, check=True, timeout=180).stdout
    (work/'result.log').write_text(log)
    steps, gauges = [], []
    first = None
    for line in log.splitlines():
        if line.startswith('FIRST '):
            assert first is None
            _, delay, surface = line.split()
            first = float(delay)
        if line.startswith('STEP '):
            _, step, dispatch, submitted, cache = line.split()
            steps.append([int(step), first, float(dispatch), float(submitted), float(cache), surface])
            first = None
        if line.startswith('LIFE '):
            _, phase, *counts = line.split()
            gauges.append([phase, *map(int,counts)])
    assert steps and all(i==n and 0 < f <= a <= b <= c for n,(i,f,a,b,c,_) in enumerate(steps,1)), steps
    if cycles:
        assert len(gauges) == 9, gauges
    return steps, gauges


def write(path, header, rows):
    with path.open('w') as f:
        w = csv.writer(f, lineterminator='\n')
        w.writerow(header.split())
        w.writerows(rows)


def measure(work, binaries):
    steps, gauges = [], []
    for trial in range(1,7):
        for name in list(binaries)[::1 if trial%2 else -1]:
            points, trace = run(binaries[name], work/f'{name}-{trial}', trial==6)
            print(name, trial, len(points), flush=True)
            steps.extend([[name,trial,*p] for p in points])
            gauges.extend([[name,*p] for p in trace])
    write(work/'input.csv','build trial step first_ms settled_ms submitted_ms cached_ms surface',steps)
    write(work/'lifecycle.csv',
          'build phase cycles windows visible settings notch workspace preview_observers monitors '
          'dispatch_pending deadlines display_links preview_links ticks',gauges)
    for name in binaries:
        values = sorted(row[3] for row in steps if row[0] == name)
        p95 = values[math.ceil(len(values)*.95)-1]
        print(name, 'n',len(values),'median',median(values),'p95',p95,'max',max(values))
        if name=='new':
            assert p95 <= 100
            frames = [r for r in gauges if r[0]==name]
            assert len({tuple(r[3:10]) for r in frames[:6]}) == 1, frames
            assert all(not any(r[10:14]) for r in frames), frames
            assert all(not any(r[5:7]+r[9:14]) for r in frames[-3:]), frames
            assert len({r[14] for r in frames[4:]})==1
            assert all(r[8] == 0 for r in frames)
            assert frames[-1][7] == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('work', type=Path)
    parser.add_argument('--before', type=Path, help='Frozen R0 rust/ directory')
    args = parser.parse_args()
    work = args.work.resolve()
    sources = {'new':ROOT/'rust'}
    if args.before:
        sources = {'prev':args.before.resolve(), **sources}
    if not __debug__ or any(folder in work.parents for folder in sources.values()):
        parser.error('Use an empty work path outside rust/ and keep assertions enabled.')
    work.mkdir(parents=True)
    binaries = {name: build(rust,work/name/'rust') for name,rust in sources.items()}
    measure(work,binaries)


if __name__ == '__main__':
    main()

