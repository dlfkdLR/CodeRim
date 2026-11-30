#!/usr/bin/env python3
"""Replay store publications through the exact registration, order and apply methods."""
import argparse
from pathlib import Path
import platform
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def compile_driver(folder, arch, archive=None, revision=None):
    folder.mkdir(exist_ok=True)
    def source(name):
        path = Path("Sources/CodeRim/Notch") / name
        return subprocess.check_output(["git","show",f"{revision}:{path}"], cwd=ROOT, text=True) if revision else (ROOT / path).read_text()
    order = folder / "ProviderOrder.swift"
    order.write_text(source("ProviderOrder.swift"))
    store = source("NotchUsageStore.swift")
    ordering = store[store.index("    @Published var order:"):store.index("    /// Whether any provider")]
    apply = store[store.index("    private func apply("):store.index("    private func finishRefresh(")]
    host = folder / "NotchUsageStore.swift"
    host.write_text("""import Combine
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif
final class NotchUsageStore {
    let providers: [any NotchProvider]
    @Published var snapshots: [ProviderSnapshot] = []
    var localTokenReadings: [String:LocalReading] = [:]
    init(_ providers: [any NotchProvider]) { self.providers = providers }
""" + ordering + apply + """
    func publish(_ fresh: ProviderSnapshot?, for key: String) { apply(fresh, providerID: key) }
    func providerIDs() -> [String] { orderedProviders.map { $0.id } }
}""")
    binary=folder/"refresh"
    flags=["-D","CODERIM_RUST_ACCOUNTING","-I",ROOT/"Rust/bridge/include",archive,"-lsqlite3","-framework","CoreGraphics"] if archive else []
    subprocess.run(["swiftc","-O","-whole-module-optimization","-warnings-as-errors","-target",arch+"-apple-macosx14.0",
                    order,host,HERE/"main.swift",*flags,"-o",binary],check=True)
    return binary


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive",required=True,type=Path)
    parser.add_argument("--arch",default=platform.machine(),choices=["arm64","x86_64"])
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-provider-refresh-") as temp:
        root=Path(temp)
        public=compile_driver(root/"public",args.arch,revision=RELEASE)
        candidate=compile_driver(root/"candidate",args.arch,args.archive.resolve())
        expected=subprocess.check_output([public])
        actual=subprocess.check_output([candidate])
        if actual!=expected:
            raise ValueError(f"Published snapshot stream differs: {expected!r} and {actual!r}")
        print(args.arch,actual.decode().strip())


if __name__=="__main__":
    main()
