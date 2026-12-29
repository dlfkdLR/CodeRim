"""Instrument temporary Rust source copies only. Never run production bundles."""
import re
from pathlib import Path
base = Path.cwd()
assert base.name == 'idle-check' and (base/'target').is_dir()
for which in ('after','before'):
    tree = base/which
    assert not tree.is_symlink() and tree.resolve().parent == base
    def edit(rel,transform):
        p=tree/rel
        assert not p.is_symlink() and tree in p.resolve().parents and p.stat().st_nlink==1
        old=p.read_text()
        new=transform(old)
        assert old!=new,rel
        p.write_text(new)
    main='apps/desktop/src/engine/'
    native='platform/macos/src/native/'
    load='load_for(&paths.root, paths.profile)' if which=='after' else 'load(&paths.root)'
    edit(main+'flow.rs',lambda s:s+"""
pub(super) fn idle(wake: Sender<Action>) -> Result<App> {
    let root = std::env::current_dir()?;
    assert_eq!(std::env::var("HOME").unwrap(), root.to_str().unwrap());
    let trial = std::env::var("IDLE_TREATMENT")?;
    assert!(matches!(trial.as_str(), "collapsed" | "hidden" | "closed"));
    let paths=seed(root.join("fake"),Profile::Mac)?;
    let (mut prefs,_)=Settings::"""+load+"""?;
    prefs.connect("codex")?;
    prefs.visible = trial!="hidden";
    prefs.cadence=Cadence::Automatic;
    prefs.ko=false;
    prefs.save(&paths.root)?;
    let mut app=App::open(paths,wake,Some(Arc::new(Empty)),reading)?;
    app.effect=None;
    Ok(app)
}
""")
    def change(s):
        a=s.index('    let mut app = App::open(',s.index('pub fn run()'))
        b=s.index('    let initial = app.render();',a)
        return s[:a]+'    let mut app = flow::idle(actions.clone()).map_err(|e| e.to_string())?;\n'+s[b:]
    edit(main+'mod.rs',change)
    edit(native+'menu.rs',lambda s:s[:s.index('pub(super) struct StatusMenu {')]+"""
pub(super) struct Dummy;
impl Dummy { pub fn menu(&self,_:MainThreadMarker)->Option<Retained<NSMenu>>{ None } }
pub(super) struct StatusMenu {
    pub(super) item: Dummy,
    pub(super) automatic: std::cell::Cell<Option<bool>>,
}
impl StatusMenu {
    pub fn new(_:MainThreadMarker,_:&Delegate,_:&DesktopState)->Result<Self,String>{
        Ok(Self{item:Dummy,automatic:std::cell::Cell::new(None)})
    }
    pub fn update(&self,_:&Delegate,_:&DesktopState){}
    pub fn remove(&self){}
    pub fn set_automatic(&self,_:Option<bool>,_:&Delegate,_:&DesktopState){}
}
""")
    def shell(s):
        assert 'Shell::install(mtm, initial, events, false)?' in s
        s=s.replace('Shell::install(mtm, initial, events, false)?','Shell::install(mtm, initial, events, true)?')
        anchor='        self.settings.render(&self.model.borrow(), true);'
        if 'settings::DeferredSettings' in s:
            anchor='        self.reposition();\n        self.present_request();'
            assert s.count(anchor)==1
            s=s.replace(anchor, '        self.reposition();\n        assert!(self.settings.get().is_none());\n        self.present_request();')
            anchor='        assert!(self.settings.get().is_none());'
        assert s.count(anchor)==1
        s=s.replace(anchor,anchor+"""
        assert!(self.smoke);
        if std::env::var("IDLE_TREATMENT").unwrap()=="closed" {
            for _ in 0..100 {
                self.settings.present(&self.app,true);
                assert!(self.settings.window.isVisible());
                self.settings.window.orderOut(None);
                assert!(!self.settings.window.isVisible());
            }
        }
        println!("READY");
""")
        if 'settings::DeferredSettings' in s:
            s=s.replace('self.settings.present(&self.app,true);', 'self.show_settings();')
        s=s.replace('self.delegate.observe();','')
        return s.replace('self.present_request();','self.model.borrow_mut().request = None;')
    edit(native+'mod.rs',shell)
    def notch(s):
        s=re.sub(r'self.panel.setAlphaValue\([^)]+\);','self.panel.setAlphaValue(0.);',s)
        s=s.replace('self.watch();','')
        assert s.count('self.panel.orderFrontRegardless();')==1
        return s.replace('self.panel.orderFrontRegardless();','self.panel.setAlphaValue(0.); self.panel.setIgnoresMouseEvents(true); self.panel.orderFrontRegardless();')
    edit(native+'notch.rs',notch)
    if which=='after':
        edit(native+'notch/input.rs',lambda s:s.replace('setIgnoresMouseEvents(!inside)','setIgnoresMouseEvents(true)'))
    def quiet(s):
        s=s.replace('let now = Timestamp::now().to_string();','let now=Timestamp::from_second(Timestamp::now().as_second()-3600).unwrap().to_string();')
        return s.replace(r'{first}\n{work}\n{user}\n{tool}\n{use_row}\n',r'{first}\n{use_row}\n')
    edit(main+'flow.rs',quiet)
    def lifecycle(s):
        s=s.replace('        if std::env::var("IDLE_TREATMENT").unwrap()=="closed" {','        let n=self.app.windows().count();\n        if std::env::var("IDLE_TREATMENT").unwrap()=="closed" {')
        s=s.replace('self.settings.window.orderOut(None);','self.settings.window.close();')
        s=s.replace('println!("READY");','println!("READY {} {}",n,self.app.windows().count());')
        s=s.replace('fn apply(&self, next: DesktopState) {','''fn apply(&self, next: DesktopState) {
        assert!(next.rings.iter().all(|r|r.activity==coderim_presentation::RingActivity::Idle));
        assert_eq!(next.visible,std::env::var("IDLE_TREATMENT").unwrap()!="hidden");
''')
        return s
    edit(native+'mod.rs',lifecycle)
