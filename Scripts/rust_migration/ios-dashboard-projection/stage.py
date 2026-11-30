"""Add generated inputs only in a separate Xcode test copy. Normal views and model are copied verbatim."""
from pathlib import Path
import argparse,shutil
p=argparse.ArgumentParser();p.add_argument('source',type=Path);p.add_argument('destination',type=Path);p.add_argument('--stable-display',action='store_true');a=p.parse_args()
s=a.source.resolve();d=a.destination.resolve();d.mkdir(parents=True,exist_ok=True)
shutil.copytree(s/'iOS',d/'iOS',dirs_exist_ok=True)
for name in ['Sources','Rust','Tests']:
 if (s/name).is_dir() and not (d/name).exists() and not (d/name).is_symlink():
  (d/name).symlink_to(s/name,target_is_directory=True)
here=Path(__file__).resolve().parent
app=d/'iOS/CodeRimMobile/CodeRimMobileApp.swift';text=app.read_text()
text=text.replace('    var selectedID = "codex"', '    var qaDisconnected = false\n    var qaRepaired = false\n    var selectedID = "codex"')
marker='        return try JSONDecoder().decode(Response.self, from: JSONEncoder().encode(response))'
assert text.count(marker)==1
text=text.replace(marker,(here/'scenario.swift.txt').read_text()+marker)
marker='        if path == "/v1/view" {'
assert text.count(marker)==1
text=text.replace(marker,'''        if path == "/v1/pairing/claim", qaDisconnected, ProcessInfo.processInfo.environment["CODERIM_QA_DASHBOARD"] != nil {
            qaDisconnected=false; qaRepaired=true; revision += 2
            return try JSONDecoder().decode(Response.self,from:Data(#"{"deviceID":"restored","name":"Replacement Mac","platform":"macOS"}"#.utf8))
        }
        if method == "DELETE", path.hasPrefix("/v1/devices/"), ProcessInfo.processInfo.environment["CODERIM_QA_DASHBOARD"] != nil {
            qaDisconnected = true
            return try JSONDecoder().decode(Response.self,from:Data(#"{"ok":true}"#.utf8))
        }
'''+marker)
if a.stable_display:
 # Same accessibility trait and refresh age in both test products. Production path comparisons run separately.
 settings=d/'iOS/CodeRimMobile/MobileSettingsView.swift'
 original=settings.read_text()
 flag=r'@Environment(\.accessibilityReduceMotion) private var reduceMotion'
 assert original.count(flag)==1
 settings.write_text(original.replace(flag,'private let reduceMotion = true'))
 model=d/'iOS/CodeRimMobile/MobileAppModel.swift'
 old=model.read_text()
 assert old.count('lastRefresh = Date()')==1
 model.write_text(old.replace('lastRefresh = Date()', 'lastRefresh = Date().addingTimeInterval(-3600)'))
app.write_text(text)
ui=d/'iOS/CodeRimMobileUITests/MobileUITests.swift';ui.write_text(ui.read_text()+'\n'+(here/'simulator-tests.swift.txt').read_text())
