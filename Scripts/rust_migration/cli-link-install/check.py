#!/usr/bin/env python3
"""Compare the public and Rust CLI installers in one private temporary directory."""
import argparse
import hashlib
import errno
import json
import os
from pathlib import Path
import re
import shutil
import stat
import statistics
import subprocess
import tempfile
import unicodedata
from urllib.parse import quote

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PUBLIC = "14c332b30fd35cd266b40a4f9384b4b065b63707"
PRODUCT = "Sources/CodeRim/Services/CLIInstaller.swift"
TEMP_NAME = re.compile(r"\.coderim-cli-[0-9A-Fa-f-]{36}")


def build(out, arch, archive=None, ref=None):
    out.mkdir()
    if ref or not archive:
        source = subprocess.check_output(["git", "show", (ref or PUBLIC) + ":" + PRODUCT], cwd=ROOT)
    else:
        source = (ROOT / PRODUCT).read_bytes()
    host = out / "CLIInstaller.swift"
    host.write_bytes(source)
    cmd = ["swiftc", "-O", "-whole-module-optimization", "-warnings-as-errors", "-swift-version", "6",
           "-module-name", "CodeRim", "-target", arch + "-apple-macos14.0", host, HERE/"main.swift"]
    if archive:
        cmd += ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT/"Rust/bridge/include", archive]
    exe = out / "cli-test"
    subprocess.run([*cmd, "-o", exe], check=True)
    return exe


class Driver:
    def __init__(self, path):
        self.process = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def call(self, arg):
        self.process.stdin.write(json.dumps(arg) + "\n")
        self.process.stdin.flush()
        raw = self.process.stdout.readline()
        if not raw:
            raise RuntimeError("CLI fixture driver exited before returning an outcome")
        return json.loads(TEMP_NAME.sub(".coderim-cli-TEMP", raw))

    def close(self):
        self.process.stdin.close()
        if self.process.wait() != 0:
            raise RuntimeError("CLI fixture driver exited unsuccessfully")


def write(path, data=b"#!/bin/sh\nexit 0\n", mode=0o755):
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_bytes(data)
    path.chmod(mode)


def snapshot(root):
    rows = []
    def visit(path):
        for child in sorted(os.scandir(path), key=lambda c: c.name):
            p = Path(child.path)
            rel = str(p.relative_to(root))
            attrs = p.lstat()
            mode = stat.S_IMODE(attrs.st_mode)
            if p.is_symlink():
                rows.append([rel, "link", os.readlink(os.fsencode(p)).hex(), mode])
            elif p.is_dir():
                rows.append([rel, "dir", mode])
                if mode & 0o500:
                    visit(p)
            elif p.is_file():
                rows.append([rel, "file", hashlib.sha256(p.read_bytes()).hexdigest(), mode])
            else:
                rows.append([rel, "other", attrs.st_mode])
    visit(root)
    return rows


def clear(root):
    if not root.exists():
        return
    # Only our own disposable blocked directory and immutable link need relaxation.
    for rel in ["bin", "bin/coderim", "bin/codexmeter"]:
        p = root/rel
        if p.is_symlink():
            os.chflags(p, 0, follow_symlinks=False)
        elif p.is_dir():
            p.chmod(0o755)
    shutil.rmtree(root)


def configure(root, kind, primary, legacy):
    root.mkdir()
    bundle = "CodeRim.app"
    if kind == "unicode-bin":
        bundle = "Archives/Ångström 한글.app"
    elif kind == "kelvin":
        bundle = "K/CodeRim.app"
    elif kind == "unicode-app":
        bundle = "Å/各한글.app"
    elif kind == "renamed":
        bundle = "Other/Relocated.app"
    app, directory = root/bundle, root/"bin"
    file = app/"Contents/Helpers/CodeRimCLI"
    write(file)
    if kind == "missing-helper":
        file.unlink()
    elif kind == "not-executable":
        file.chmod(0o644)
    elif kind == "directory-helper":
        file.unlink();file.mkdir()
    elif kind == "symbolic-helper":
        file.rename(file.with_name("real-program"));file.symlink_to(file.with_name("real-program"))
    if kind == "unicode-bin":
        directory = root/"UTF-8 µ/bín 한"
    if kind == "bin-not-directory":
        write(directory,b"keep\n",0o600)
    elif kind == "parent-not-directory":
        write(directory,b"keep-parent\n",0o600);directory /= "nested"
    elif kind != "new-directory":
        directory.mkdir(exist_ok=True,parents=True)
    if kind in ("bin-not-directory","parent-not-directory","new-directory"):
        return app,directory
    def entry(name, choice):
        path=directory/name
        if choice == "none":return
        if choice == "regular":write(path,b"third-party content\n",0o600);return
        if choice == "directory":path.mkdir();write(path/"keep",b"other\n",0o644);return
        if choice == "fifo":os.mkfifo(path);return
        old=app.parent/"CodexMeter.app/Contents/Helpers"
        targets={"current":str(file),"old-helper":str(app/"Contents/Helpers/CodexMeterCLI"),
                 "old-app":str(old/"CodeRimCLI"),"old-both":str(old/"CodexMeterCLI"),
                 "foreign":str(root/"Other.app/Contents/Helpers/CodeRimCLI"),
                 "different-parent":str(root/"Somewhere/CodexMeter.app/Contents/Helpers/CodexMeterCLI"),
                 "relative":"../"+str(file.relative_to(root)),"dot":str(file.parent)+"/./CodeRimCLI",
                 "trailing":str(file)+"/","case":str(file).swapcase(),"unicode-nfc":unicodedata.normalize("NFC",str(file)),
                 "unicode-nfd-old":unicodedata.normalize("NFD",str(app/"Contents/Helpers/CodexMeterCLI")),
                 "unicode-kelvin":str(file).replace("K","K"),
                 "invalid":os.fsencode(root)+b"/bad-\xff/CodeRimCLI"}
        target = targets.get(choice)
        if choice == "physical-alias":
            target = str(file)
        elif isinstance(target, str) and target.startswith("/private/tmp/"):
            # Foundation returns /tmp for the standardized sandbox paths.
            target = target.removeprefix("/private")
        os.symlink(target,path)
    entry("coderim",primary);entry("codexmeter",legacy)
    if kind == "readonly":directory.chmod(0o555)
    elif kind == "immutable":os.chflags(directory/"coderim",stat.UF_IMMUTABLE,follow_symlinks=False)
    elif kind == "app-alias":(root/"App Alias").symlink_to(app);app=root/"App Alias"
    elif kind == "bin-alias":(root/"Bin Alias").symlink_to(directory);directory=root/"Bin Alias"
    return app,directory


def request(root, app, directory, kind, mode, repeat=1):
    a,b,form=str(app),str(directory),"file"
    if kind == "dot-url": a=str(app.parent)+"/./"+app.name;b=str(directory.parent)+"/./"+directory.name
    if kind == "relative-url":a=str(app.relative_to(root));b=str(directory.relative_to(root));form="relative"
    if kind == "encoded-url":a=app.as_uri()+"?key=1#sample";b=directory.as_uri()+"?key=1#sample";form="literal"
    if kind == "other-scheme":a="fixture://local"+quote(str(app));b="fixture://local"+quote(str(directory));form="literal"
    if kind == "nul":a=app.as_uri()+"%00more";b=directory.as_uri();form="literal"
    return dict(base=str(root),app=a,bin=b,mode=mode,form=form,iterations=repeat)


def scenarios():
    choices=["none","regular","directory","fifo","current","old-helper","old-app","old-both","foreign","different-parent","relative","dot","trailing","case","invalid","physical-alias"]
    cases=[("normal",a,b) for a in choices for b in ["none","current","old-helper","old-both","regular","foreign"]]
    for k in ["missing-helper","not-executable","directory-helper","symbolic-helper","new-directory","bin-not-directory","parent-not-directory",
              "app-alias","bin-alias","renamed","readonly","dot-url","relative-url","encoded-url","other-scheme","nul"]:
        cases.extend((k,a,b) for a,b in [("none","none"),("old-both","old-helper"),("regular","old-helper")])
    for k in ["kelvin","unicode-app","unicode-bin"]:
        cases.extend((k,a,b) for a,b in [("unicode-kelvin","unicode-nfc"),("unicode-nfd-old","old-both"),("old-helper","invalid")])
    cases.append(("immutable","old-helper","old-both"))
    return cases


def compare(drivers, root):
    records=[]
    for kind,a,b in scenarios():
        for first in ["repair","install"]:
            expected=None
            for side,driver in drivers.items():
                clear(root);app,bin_dir=configure(root,kind,a,b);frame=[]
                for mode in [first,first, "install" if first=="repair" else "repair"]:
                    outcome=driver.call(request(root,app,bin_dir,kind,mode));outcome.pop("nanos")
                    frame.append([outcome,snapshot(root)])
                if expected is None:expected=frame
                elif frame != expected:
                    raise ValueError(f"{kind} {a}/{b} {first}/{side} differed: {expected} != {frame}")
            first_out = expected[0][0]
            if kind == "immutable":
                assert first_out["error"]["domain"] == "NSPOSIXErrorDomain" and first_out["error"]["code"] == errno.EPERM, first_out
            if kind == "normal" and a == "old-helper" and b == "old-both" and first == "repair":
                assert first_out == {"repairs": 2} and expected[1][0] == {"repairs": 0}, expected
            if kind == "normal" and a == "current" and b == "none" and first == "install":
                assert first_out.get("path", "").endswith("/bin/coderim"), first_out
            def normalized(obj):
                value = json.dumps(obj, sort_keys=True)
                for spelling in [str(root), str(root).removeprefix("/private")]:
                    for form, label in [(spelling, "$FIXTURE"), (spelling.swapcase(), "$CASE_FIXTURE")]:
                        value = value.replace(form, label).replace(os.fsencode(form).hex(), label + "_HEX")
                return value
            records.append([kind,a,b,first,hashlib.sha256(normalized(expected).encode()).hexdigest(),expected[0][0]])
    return records


def bench(drivers,root):
    out={}
    for label,a,b,mode in [("no installed links","none","none","repair"),("current primary","current","none","repair"),
          ("two opted-in links","current","current","repair"),("unrelated commands","foreign","regular","repair"),
          ("repeat explicit install","current","old-helper","install")]:
        samples={k:[] for k in drivers}
        for i in range(9):
            sides=list(drivers);sides=sides[i%len(sides):]+sides[:i%len(sides)]
            for side in sides:
                clear(root);app,bin_dir=configure(root,"normal",a,b)
                drivers[side].call(request(root,app,bin_dir,"normal",mode))
                res=drivers[side].call(request(root,app,bin_dir,"normal",mode,250))
                if "error" in res:raise RuntimeError(res)
                samples[side].append(res["nanos"]/250)
        out[label]={"unit":"ns per call","rounds":9,"callsPerRound":250,"samples":samples,
                    "medians":{k:statistics.median(v) for k,v in samples.items()}}
    return out


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("--arch",default="arm64");p.add_argument("--archive",type=Path,required=True)
    p.add_argument("--benchmark",action="store_true");args=p.parse_args()
    with tempfile.TemporaryDirectory(dir="/private/tmp",prefix="coderim-cli-links-") as d:
        work=Path(d); binpaths={"public":build(work/"public",args.arch),"candidate":build(work/"candidate",args.arch,args.archive)}
        ds={k:Driver(v) for k,v in binpaths.items()};fixture=work/"fixture"
        try:
            obs=compare(ds,fixture);out={"cases":len(obs),"steps":3*len(obs),"digest":hashlib.sha256(json.dumps([r[4] for r in obs]).encode()).hexdigest()}
            if args.benchmark:out["benchmark"]=bench(ds,fixture)
            print(json.dumps(out))
        finally:
            for driver in ds.values():driver.close()
            clear(fixture)
