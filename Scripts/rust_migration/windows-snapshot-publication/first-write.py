"""Observe the real first-publish and replace paths under parallel writes in disposable directories."""
import argparse
import hashlib
import json
import platform
import shutil
import subprocess
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--reference-source', required=True, type=Path)
parser.add_argument('--library', required=True, type=Path)
parser.add_argument('--output', required=True, type=Path)
args = parser.parse_args()
current = here.parents[2]
report = {'arch':platform.machine(),'platform':platform.system(),'sources':{}}
sha = lambda b:hashlib.sha256(b).hexdigest()

def once(text, old, new):
    if text.count(old) != 1:
        raise ValueError('Unexpected snapshot source: '+old[:50])
    return text.replace(old,new)

def instrument(text, candidate):
    text=once(text, 'public static class CompanionFile\n{', '''public static class CompanionFile
{
    internal static Action<string, int, bool, bool>? Diagnostic { get; set; }''')
    # Observe the first exception before the released bounded retry filter or cleanup.
    anchor='try { File.Move(temporary, path, true); return; }'
    text=once(text,anchor,'''try {
                try { File.Move(temporary, path, true); return; }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) {
                    Diagnostic?.Invoke("move", ex.HResult & 0xffff, File.Exists(temporary), File.Exists(path));
                    throw;
                }
            }''')
    if candidate:
        text=once(text,'return ReOpenFile(writer.SafeFileHandle, deleteAccess, FileShare.ReadWrite | FileShare.Delete, 0);',
                  '''var lease = ReOpenFile(writer.SafeFileHandle, deleteAccess, FileShare.ReadWrite | FileShare.Delete, 0);
        Diagnostic?.Invoke("lease", lease.IsInvalid ? Marshal.GetLastPInvokeError() : 0, true, false);
        return lease;''')
        text=once(text,'[DllImport("kernel32.dll", ExactSpelling = true)]','[DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]')
        text=once(text, 'catch (UnauthorizedAccessException)\n        {','catch (UnauthorizedAccessException)\n        {\n            Diagnostic?.Invoke("fallback", 5, true, false);')
    return text

with tempfile.TemporaryDirectory(prefix='coderim-first-publish-',dir=Path(tempfile.gettempdir()).resolve()) as folder:
    tmp=Path(folder)
    for side,source in [('public',args.reference_source.resolve()),('candidate',current)]:
        work=tmp/side;work.mkdir()
        for rel in ('Windows/src/CodeRim.Core','Windows/src/CodeRim.UsageCore','Sources/CodeRim/Resources/ProviderScripts'):
            shutil.copytree(source/rel,work/rel,ignore=shutil.ignore_patterns('obj','bin'))
        for name in ('Directory.Build.props','Directory.Build.targets'):
            if (source/'Windows'/name).exists():shutil.copy2(source/'Windows'/name,work/'Windows'/name)
        if side=='candidate':
            (work/'Rust').mkdir()
            shutil.copy2(source/'Rust/THIRD-PARTY-NOTICES.txt',work/'Rust')
        path=work/'Windows/src/CodeRim.Core/Services/CompanionFile.cs';sourceHash=sha(path.read_bytes())
        path.write_text(instrument(path.read_text(encoding='utf-8-sig'),side=='candidate'),encoding='utf8')
        project=work/'qa';project.mkdir()
        shutil.copy2(here/'first-write.fixture',project/'Program.cs')
        (project/'Probe.csproj').write_text((here/'Publication.csproj').read_text().replace('../../../Windows','../Windows'))
        out=work/'build'
        cmd=['dotnet','build',project/'Probe.csproj','-c','Release','-m:1','-p:NuGetAudit=false','--artifacts-path',out]
        if side=='candidate':cmd+=['-p:CodeRimRustAccounting=true','-p:CodeRimRustAccountingLibrary='+str(args.library.resolve())]
        subprocess.run(cmd,check=True)
        root=work/'files';root.mkdir()
        raw=subprocess.check_output(['dotnet',out/'bin/Probe/release/CodeRim.Core.Tests.dll',root])
        report['sources'][side]={'sourceSha256':sourceHash,'instrumentedSha256':sha(path.read_bytes()),'result':json.loads(raw)}
        args.output.write_text(json.dumps(report,indent=2)+'\n',encoding='utf8')
if any(any(row['failed']or row['invalidBytes'] for row in side['result']) for side in report['sources'].values()):
    raise SystemExit('At least one publication failed. See the per-attempt lease and path observations.')
