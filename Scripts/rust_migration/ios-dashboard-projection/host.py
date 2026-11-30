"""Build a Swift command-line comparison from the shipping dashboard declarations."""
import argparse
import re
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument('checkout', type=Path)
parser.add_argument('model_checkout', type=Path, help='Use the same public wire decoder in all host drivers.')
parser.add_argument('output', type=Path)
parser.add_argument('arch', choices=['arm64','x86_64'])
parser.add_argument('--archive', type=Path)
args = parser.parse_args()
host = Path(__file__).resolve().parent
view = (args.checkout/'iOS/CodeRimMobile/MobileDashboardView.swift').read_text()
model = (args.checkout/'iOS/CodeRimMobile/MobileAppModel.swift').read_text()
island = (args.checkout/'iOS/CodeRimLiveActivity/CodeRimLiveViews.swift').read_text()
quota = next(line.strip() for line in island.splitlines() if 'static func drawsQuota(' in line)
code = 'import Foundation\n#if CODERIM_RUST_MOBILE_FROM_SOURCE\nimport CCodeRimMobile\n#endif\nenum IslandReading {\n'+quota+'\n}\n'
if 'struct MobileDashboardPresentation' in view:
    code += view[view.index('struct MobileDashboardPresentation'):view.index('/// What the connected computers')]
    cache = model[model.index('    private var cachedDashboard:'):model.index('    var selectionOptions:')]
    code += '''final class HostModel {
        var devices: [MobileDevice] = [] { didSet { cachedDashboard = nil } }
        var providers: [MobileProviderOption] = [] { didSet { cachedDashboard = nil } }
        var state = MobileActivityState.disconnected { didSet { cachedDashboard = nil } }
    '''+cache+''' @inline(never) func read() -> Row {
        let p=dashboard
        return Row(online:p.online, headline:p.headline, subtitle:p.subtitle, names:p.providerNames,
                   usage:p.showsUsage, tokens:p.showsTokens, quota:p.drawsQuota)
    }
    }
    '''
else:
    def part(start,end): return view[view.index(start):view.index(end,view.index(start))]+'\n'
    code += '''final class HostModel {
        var devices: [MobileDevice] = []
        var providers: [MobileProviderOption] = []
        var state = MobileActivityState.disconnected
        private var model: HostModel { self }
    ''' +part('    private var online:', '\n\n    var body:')+part('    private var headline:', '    // MARK: Notices')+part('    private func providerName(', '    // MARK: Usage')+'''
    @inline(never) func read() -> Row {
        let provider=state.providers.first
        return Row(online:online, headline:headline, subtitle:subtitle, names:devices.isEmpty ? [] : state.sessions.map{providerName($0.providerID)},
                   usage:provider.map{!$0.windows.isEmpty || $0.todayTokens != nil} ?? false,
                   tokens:provider.map{$0.todayTokens != nil && ["ready", "partial"].contains($0.localState)} ?? false,
                   quota:provider.map{!$0.windows.isEmpty && (IslandReading.drawsQuota($0.state) || $0.state == "stale")} ?? false)
    }
    }
    '''
args.output.mkdir(parents=True,exist_ok=True)
main=args.output/'main.swift'
main.write_text(code+(host/'driver.swift').read_text())
shared=args.model_checkout/'Sources/CodeRimShared'
cmd=['xcrun','swiftc','-O','-target',args.arch+'-apple-macosx14.0',str(shared/'MobileModels.swift'),str(shared/'MobileRelayClient.swift'),str(main),'-o',str(args.output/'driver')]
if args.archive:cmd+=['-DCODERIM_RUST_MOBILE_FROM_SOURCE','-I',str(args.checkout/'Rust/bridge/include'),str(args.archive),'-framework','CoreFoundation']
subprocess.run(cmd,check=True)
