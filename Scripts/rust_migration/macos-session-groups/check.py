#!/usr/bin/env python3
"""Compare the real Notch session tree, context rows and disclosure groups with the released source."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"

def declaration(text, start):
    first = text.index(start)
    return text[first:text.index("\n}", first)+2]

def build(target, arch, archive, public):
    folder = target / ("public" if public else "candidate")
    folder.mkdir()
    def source(name):
        rel = "Sources/CodeRim/Notch/" + name + ".swift"
        if public:
            return subprocess.check_output(["git", "show", RELEASE+":"+rel], cwd=ROOT, text=True)
        return (ROOT / rel).read_text()
    palette = source("NotchDesign")
    presentation = declaration(source("TooltipCard"), "struct SessionPresentation {")
    # Layout height belongs to the preceding card-layout suite. Keep all group and row accessors.
    presentation = presentation[:presentation.index("    func height(")] + "}"
    product = "\n".join([source("AgentSession"), source("ActivitySummary"),
                         declaration(source("ClaudeSessionMonitor"), "enum ClaudeSubagentRows {"),
                         declaration(palette, "enum NotchPalette {"), declaration(palette, "extension Color {"),
                         presentation])
    (folder/"Product.swift").write_text(product)
    binary = folder/"groups"
    flags = [] if public else ["-D","CODERIM_RUST_ACCOUNTING","-I",ROOT/"Rust/bridge/include",archive,"-lsqlite3"]
    subprocess.run(["swiftc","-target",arch+"-apple-macos14.0","-swift-version","6","-O","-whole-module-optimization",
                    "-warnings-as-errors","-Xlinker","-fatal_warnings",folder/"Product.swift",HERE/"main.swift",
                    *flags,"-o",binary],check=True)
    return binary

def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--archive",required=True,type=Path)
    args.add_argument("--arch",choices=["arm64","x86_64"],default=platform.machine())
    args.add_argument("--benchmark",type=Path)
    parsed = args.parse_args()
    env = {**os.environ, "SWIFT_DETERMINISTIC_HASHING":"1"}
    with tempfile.TemporaryDirectory() as tmp:
        binaries = {mode:build(Path(tmp),parsed.arch,parsed.archive.resolve(strict=True),mode=="public")
                    for mode in ["public","candidate"]}
        rows = [subprocess.check_output([exe],env=env) for exe in binaries.values()]
        if rows[0] != rows[1]:
            for i,(a,b) in enumerate(zip(rows[0].splitlines(),rows[1].splitlines())):
                if a!=b: raise ValueError(f"Different session tree at row {i}: {a[:120]} vs {b[:120]}")
            raise ValueError("Different output length")
        print(parsed.arch,len(rows[0].splitlines()),hashlib.sha256(rows[0]).hexdigest(),flush=True)
        if parsed.benchmark:
            samples={}; checks={}
            for repeat in range(7):
                order=list(binaries) if repeat%2==0 else list(reversed(binaries))
                for mode in order:
                    for line in subprocess.check_output([binaries[mode],"bench"],env=env,text=True).splitlines():
                        name,checksum,ns=line.split()
                        if checks.setdefault(name,checksum)!=checksum: raise ValueError(name)
                        samples.setdefault(name,{}).setdefault(mode,[]).append(float(ns))
            result={k:{"samplesNs":v,"medianNs":{mode:statistics.median(xs) for mode,xs in v.items()}} for k,v in samples.items()}
            parsed.benchmark.write_text(json.dumps(result,indent=2)+"\n")

if __name__=="__main__":
    main()
