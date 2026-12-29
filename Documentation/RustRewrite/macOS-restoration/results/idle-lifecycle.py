"""Second pass on the disposable copies from idle-instrument.py."""
from pathlib import Path
import re
root=Path.cwd()
assert root.name=='idle-check' and (root/'target').is_dir()
def update(name, change):
    path=tree/name
    assert not path.is_symlink() and tree in path.resolve().parents and path.stat().st_nlink==1
    old=path.read_text()
    text=change(old)
    assert text!=old
    path.write_text(text)
point="""
fn point(s:&str) {
    println!("POINT {}",s);
    let mut ack=String::new();
    if std::io::stdin().read_line(&mut ack).unwrap_or(0)==0 { std::process::exit(2); }
}
"""
for v in ('after','before'):
    tree=root/v
    assert tree.resolve().parent==root
    native='platform/macos/src/native/'
    def engine(s):
        assert 'let mut app = flow::idle(' in s
        s=s.replace('    let mut app = flow::idle(', '    point("engineStart");\n    let mut app = flow::idle(')
        s=s.replace('    let initial = app.render();','    point("engineOpen");\n    let initial = app.render();\n    point("engineRendered");')
        return s+point
    update('apps/desktop/src/engine/mod.rs',engine)
    def notch(s):
        fields='self.display_link.borrow().is_some() as usize, self.monitors.borrow().len()' if v=='after' else 'self.ticking.get() as usize,0'
        return s+'\nimpl Notch {pub(super) fn idle_state(&self)->(usize,usize){('+fields+')}}\n'
    update(native+'notch.rs',notch)
    def shell(s):
        s=s.replace('        let menu = menu::StatusMenu::new', '        point("appKit");\n        let menu = menu::StatusMenu::new')
        for field in ('settings','account_window','notch'):
            pat='            '+field+': ([^\\n]+::new\\([^\\n]+\\)),'
            s=re.sub(pat, lambda m:'            '+field+': {let val='+m[1]+'; point("'+field+'"); val},',s)
        s=s.replace('        let n=self.app.windows().count();','        point("settingsRendered");\n        let n=self.app.windows().count();')
        start=s.index('        if std::env::var("IDLE_TREATMENT")')
        end=s.index('        self.model.borrow_mut().request',start)
        s=s[:start]+'''        after(self.id,Duration::from_millis(1400),|owner|owner.lifecycle(0));
'''+s[end:]
        s=s.replace('        let _ = DispatchQueue::main().after(when, move || {','''        PENDING.fetch_add(1,Ordering::Relaxed);
        let _ = DispatchQueue::main().after(when, move || {
            PENDING.fetch_sub(1,Ordering::Relaxed);''')
        assert s.count('PENDING.fetch_sub')==1
        s+=point+"""
static PENDING:AtomicU64=AtomicU64::new(0);
impl Shell {
    fn lifecycle(&self,round:usize){
        const CYCLES:[usize;7]=[0,1,10,50,100,200,200];
        let windows=self.app.windows();
        let (ticks,monitors)=self.notch.idle_state();
        let mut row=format!("close{} {} {} {} {}",CYCLES[round],round,ticks,monitors,PENDING.load(Ordering::Relaxed));
        for i in 0..windows.count(){
            let win=windows.objectAtIndex(i);
            let p=Retained::as_ptr(&win) as usize;
            let who=if p==Retained::as_ptr(&self.settings.window) as usize {"settings"}
                else if p==Retained::as_ptr(&self.notch.panel) as usize {"notch"}
                ACCOUNT
                else {"system"};
            let class=win.class().name().to_string_lossy();
            let visible=win.isVisible() as u8;
            let alpha=win.alphaValue();
            let size=win.frame().size;
            row.push_str(&format!(" {p}:{who}:{class}:{visible}:{alpha}:{}:{}",size.width,size.height));
        }
        point(&row);
        if round+1==CYCLES.len(){println!("DONE");return}
        let repeats=CYCLES[round+1]-CYCLES[round];
        for _ in 0..repeats {
            autoreleasepool(|_|{
                self.settings.present(&self.app,true);
                assert!(self.settings.window.isVisible());
                self.settings.window.close();
                assert!(!self.settings.window.isVisible());
            });
        }
        after(self.id,Duration::from_millis(if repeats==0{2000}else{700}),move |owner|owner.lifecycle(round+1));
    }
}
"""
        if 'settings::DeferredSettings' in s:
            s=s.replace('p==Retained::as_ptr(&self.settings.window) as usize',
                        'self.settings.get().is_some_and(|s| p==Retained::as_ptr(&s.window) as usize)')
            s=s.replace('self.settings.present(&self.app,true);', 'self.show_settings();')
            s=s.replace('point("settingsRendered");', 'point("deferredStartup");')
        return s.replace('                ACCOUNT\n','                else if p==Retained::as_ptr(&self.account_window.window) as usize {"accounts"}\n' if v=='after' else '')
    update(native+'mod.rs',shell)
    def owner(s):
        needle='let class=win.class().name().to_string_lossy();'
        assert s.count(needle)==1
        return s.replace(needle, needle+"""
            let bundle=if who=="system" {
                // SAFETY: this class comes from the live retained window being inspected.
                unsafe{objc2_foundation::NSBundle::bundleForClass(win.class())}
                    .bundleIdentifier().map(|id|id.to_string()).unwrap_or_default()
            } else {String::from("-")};
        """).replace('{p}:{who}:{class}:{visible}', '{p}:{who}:{class}:{bundle}:{visible}')
    update(native+'mod.rs',owner)
    def deferred(s):
        head='pub fn render(&self, model: &DesktopState, reset: bool) {'
        assert s.count(head)==1
        return s.replace(head,head+"""
        if std::env::var_os("IDLE_DEFER").is_some() {
            return;
        }
        """)
    update(native+'settings.rs',deferred)
