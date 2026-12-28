"""Read the Swift and Rust ring formatters directly. Run only pure functions on fixtures."""
from pathlib import Path
import csv
import os
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[4]
NOTCH = ROOT / "Sources/CodeRim/Notch"
RUST = ROOT / "rust/platform/macos/src"
VALUES = ["0.0", "0.04", "0.4", "0.6", "1.0", "9.5", "12.5", "60.0", "99.6", "99.96", "100.0", "110.0"]


def definition(text, name):
    start = text.index(name)
    stop = text.index("\n}", start) + 2
    return text[start:stop]


def probe(folder, env, compiler, name, text):
    src = folder / name
    src.write_text(text, encoding="utf-8")
    executable = folder / src.stem
    subprocess.run([compiler, src, "-o", executable], cwd=folder, env=env, check=True)
    return subprocess.check_output([executable], cwd=folder, env=env, text=True).splitlines()


def main():
    swift = (NOTCH / "NotchUsageModel.swift").read_text()
    source = "\n".join(["import Foundation", definition(swift, "enum Percent {"),
                         definition(swift, "struct LimitWindow:"),
                         "struct ProviderSnapshot { let hasReading = true; "
                         'let headlineText = ""; let usedFraction: Double? }',
                         (NOTCH / "NotchPercentageMode.swift").read_text(), r"""
for number in [VALUES] {
    let snapshot = ProviderSnapshot(usedFraction: number / 100)
    let item = LimitWindow(id: "x", label: "x", usedFraction: number / 100)
    print(NotchPercentageMode.used.text(for: snapshot),
          NotchPercentageMode.remaining.text(for: snapshot), item.summary, separator: "\t")
}
""".replace("VALUES", ",".join(VALUES))])
    rust = (RUST / "layout.rs").read_text()
    scene = (RUST / "native/notch/scene.rs").read_text()
    assert 'format!("{value:.0}%")' in scene
    code = "\n".join(["mod ui { pub struct Ring {pub used_percent: Option<f64>}",
                       definition(rust, "pub(super) fn reading("),
                       definition(rust, "pub(super) fn percent_text("), "}", r"""
fn main() {
    for n in [VALUES] {
        let ring = ui::Ring { used_percent: Some(n) };
        println!("{}\t{}", ui::percent_text(&ring,false),ui::percent_text(&ring,true));
    }
}
""".replace("VALUES", ",".join(VALUES))])
    with tempfile.TemporaryDirectory(prefix="coderim-percent-") as scratch:
        path = Path(scratch).resolve()
        env = dict(HOME=scratch, TMPDIR=scratch, PATH=os.environ["PATH"],
                   CARGO_HOME=os.getenv("CARGO_HOME", str(Path.home() / ".cargo")),
                   RUSTUP_HOME=os.getenv("RUSTUP_HOME", str(Path.home() / ".rustup")),
                   CLANG_MODULE_CACHE_PATH=str(path / "modules"))
        s = probe(path, env, "swiftc", "swift-values.swift", source)
        r = probe(path, env, "rustc", "rust-values.rs", code)
    assert len(s) == len(r) == len(VALUES)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["입력 사용률", "Swift 사용률", "Swift 잔여율", "Swift 카드", "Rust 사용률", "Rust 잔여율"])
    for value, swift_result, rust_result in zip(VALUES, s, r):
        writer.writerow([value, *swift_result.split("\t"), *rust_result.split("\t")])


if __name__ == "__main__":
    main()
