"""Render the macOS regression set twice in a new, offline, isolated source copy."""
from pathlib import Path
from collections import defaultdict
import argparse
from datetime import datetime, timedelta
import csv
import hashlib
import json
import os
import re
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
BEFORE = ROOT / "Documentation/RustRewrite/macOS-recheck/ui"
SCENES = {"A": "rust02", "B": "rust03", "D": "rust05"}


def read(name):
    with (BEFORE / (name + ".tsv")).open() as f:
        return list(csv.DictReader(f, delimiter="\t"))


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def inputs(row, side):
    path = Path(row[side + "_input"])
    if path.parts[0].startswith("swift"):
        return None
    scene = next((k for k, v in SCENES.items() if path.parts[0] == v), "A")
    name = path.name
    if name == "Information-980-en-dark.png":
        name = "information-980-680-en-dark-100.png"
    if row["filename"] == "two-usage.png" and side == "right":
        # Exercise the new seven-day destination, keeping the separate Today plate.
        name = name.replace("today-", "seven-")
    return scene, name


def prepare(work):
    root = work / "rust"
    shutil.copytree(ROOT / "rust", root, ignore=shutil.ignore_patterns(
        "target", ".build", ".DS_Store", "__pycache__", "*.app"))
    resources = (Path("Sources/CodeRim/Resources/ProviderLogos"),
                 Path("Windows/src/CodeRim.Windows/Assets/ProviderLogos"))
    for folder in resources:
        shutil.copytree(ROOT / folder, work / folder)
    engine = root / "apps/desktop/src/engine"
    native = root / "platform/macos/src/native"
    sources = {p.relative_to(work).as_posix(): sha(p) for folder in resources
               for p in (work / folder).glob("*.svg")}
    for path in root.rglob("*"):
        if path.is_file() and path.suffix in (".rs", ".toml", ".lock"):
            sources[path.relative_to(root).as_posix()] = sha(path)
    (work / "inputs.json").write_text(json.dumps(sources, sort_keys=True))
    # Substitute only the deterministic clock, synthetic logs, and test renderer.
    shutil.copyfile(HERE / "ui_flow.rs", engine / "flow/matrix.rs")
    shutil.copyfile(HERE / "ui_renderer.rs", native / "smoke/matrix.rs")
    path = engine / "flow.rs"
    text = path.read_text()
    start = text.index("    let now = Timestamp::now().to_string();", text.index("fn seed("))
    end = text.index("    Ok(paths)", start)
    path.write_text(text[:start] + '''
    let variant=std::env::var("CODERIM_UI_SCENE")?;
    let root=std::path::PathBuf::from(std::env::var_os("CODERIM_UI_FIXTURE").unwrap());
    let files:&[&str]= match variant.as_str() {
        "A"=> &["codex/sessions/live.jsonl","claude/projects/Example/claude-sample.jsonl"],
        "B"=> &["codex/sessions/live.jsonl","claude/projects/Example/claude-sample.jsonl","codex/sessions/old.jsonl"],
        "D"=> &[],
        _=>return Err("Invalid fixture".into())
    };
    fs::create_dir_all(paths.codex.join("sessions"))?;
    fs::create_dir_all(paths.claude.join("projects/Example"))?;
    for file in files { fs::copy(root.join(file),paths.home.join(file))?; }
''' + text[end:])
    for path in engine.rglob("*.rs"):
        code = path.read_text()
        code = re.sub(r"(?<![:\w])(?:jiff::)?Timestamp::now\(\)", "crate::engine::ui_clock()", code)
        path.write_text(code)
    with (engine / "mod.rs").open("a") as f:
        f.write('''
fn ui_clock() -> jiff::Timestamp {
    std::env::var("CODERIM_UI_CLOCK").unwrap().parse().unwrap()
}
''')
    path = native / "settings/providers.rs"
    code = path.read_text()
    start = code.index("        let mtm = shell.app.mtm();", code.index("impl Picker {"))
    end = code.index("        let size = host.contentView", start)
    code = code[:start] + '''
        Self::fixture(&shell.settings.window, &shell.delegate, initial, choices, ko)
    }
    pub(in super::super) fn fixture(host:&NSWindow,delegate:&Delegate,initial:Vec<String>,choices:Vec<Choice>,ko:bool)->Self {
        let mtm = host.mtm();
''' + code[end:]
    assert "search.setTarget(Some(&shell.delegate))" in code
    path.write_text(code.replace("search.setTarget(Some(&shell.delegate))", "search.setTarget(Some(delegate))"))
    shutil.copytree(BEFORE / "fixtures", work / "fixtures")
    target = work / "target"
    subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "coderim-desktop",
                    "--target-dir", target], cwd=root, check=True)
    return target / "debug/coderim-desktop"


def render(work, binary, repeat):
    views = defaultdict(set)
    images = defaultdict(set)
    for row in read("measurements"):
        if row["engine"] == "Rust":
            views[row["fixture"]].add(row["view"])
    views["B"].add("seven-980-680-en-dark-100")
    for row in read("captures"):
        for side in ("left", "right"):
            source = inputs(row, side)
            if source:
                images[source[0]].add(source[1])
    profile = "(version 1) (allow default) (deny network*) (deny file-read* file-write* "
    for folder in (".codex", ".claude", "Library/Keychains", "Library/Application Support/CodeRim",
                   "Library/Application Support/CodeRim Preview", "Library/Application Support/CodexMeter"):
        profile += "(subpath " + json.dumps(str(Path.home() / folder)) + ")"
    profile += ")"
    for key in SCENES:
        run = work / repeat / key
        for sub in ("home", "tmp", "images"):
            (run / sub).mkdir(parents=True)
        logs = work / "fixtures" / key
        now = "2026-12-28T20:11:00Z"
        if key != "D":
            now = json.loads((logs / "codex/sessions/live.jsonl").read_text().splitlines()[0])["timestamp"]
            # Queries have an exclusive upper bound. The original fixture event is the newest input.
            now = (datetime.fromisoformat(now.rstrip("Z")) + timedelta(seconds=1)).isoformat() + "Z"
        env = dict(PATH="/usr/bin:/bin", HOME=str(run / "home"), CFFIXED_USER_HOME=str(run / "home"),
                   TMPDIR=str(run / "tmp") + "/", TZ="UTC", LANG="en_US.UTF-8",
                   CODEX_HOME=str(run / "data/fixture/codex"), CLAUDE_CONFIG_DIR=str(run / "data/fixture/claude"),
                   CODERIM_MACOS_TEST_CAPTURE_DIR=str(run / "images"), CODERIM_UI_SCENE=key,
                   CODERIM_UI_VIEWS="|".join(sorted(views[key])), CODERIM_UI_IMAGES="|".join(sorted(images[key])),
                   CODERIM_UI_FIXTURE=str(logs), CODERIM_UI_CLOCK=now)
        with (run / "run.tsv").open("w") as log:
            subprocess.run(["/usr/bin/sandbox-exec", "-p", profile, binary, "--self-test-layout", run / "data"],
                           cwd=run, env=env, stdout=log, check=True)
        measured = (run / "run.tsv").read_text()
        assert not any(p in measured for p in ("/Users/", "/private/var/", "/var/folders/", str(run)))
        if key == "B":
            assert measured.count("Total 2,100 tokens") >= 4 and "Orion" in measured and "Pegasus" in measured
        if key == "A":
            assert "Total 1,200 tokens" in measured and "1,200" in measured
        for src in logs.rglob("*.jsonl"):
            assert sha(src) == sha(run / "data/fixture" / src.relative_to(logs))
        found = {p.name for p in (run / "images").glob("*.png")}
        assert images[key] == found, images[key] ^ found
        print(repeat, key, len(found), "PNGs,", len(views[key]), "measurements", flush=True)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("output", type=Path, help="New scratch directory outside the Rust sources")
    dest = args.parse_args().output.resolve()
    if (ROOT / "rust") in dest.parents:
        raise ValueError("Use a directory outside rust/")
    dest.mkdir(parents=True)
    executable = prepare(dest)
    print("Binary", sha(executable), flush=True)
    for iteration in ("first", "second"):
        render(dest, executable, iteration)
