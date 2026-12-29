"""SwiftUI와 Rust의 노치 스프링을 같은 시간축에서 비교한다. macOS에서 실행한다."""

import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
SWIFT = ROOT / "Sources/CodeRim/Notch/NotchMotion.swift"
RUST = ROOT / "rust/crates/presentation/src/notch/motion.rs"
CURVES = {"unfold": "FOLD", "contents": "CELL", "glide": "GLIDE", "reading": "READING"}
LAST_MS = 1500


def swift_probe():
    source = SWIFT.read_text(encoding="utf-8")
    cases = []
    for name, key in CURVES.items():
        args = re.search(
            rf"static let {name}\s*=\s*Animation\.spring\("
            r"response:\s*([\d.]+),\s*dampingFraction:\s*([\d.]+)\)",
            source,
        )
        if not args:
            raise ValueError(f"{name} 스프링 선언을 찾을 수 없습니다")
        cases.append(f'("{key}", {args[1]}, {args[2]})')
    return f"""
import SwiftUI
for (name, response, damping) in [{", ".join(cases)}] {{
    let spring = Spring(response: response, dampingRatio: damping)
    for ms in 0...{LAST_MS} {{
        let value: Double = spring.value(target: 1.0, time: Double(ms) / 1000)
        print(name, ms, value)
    }}
}}
"""


def rust_probe():
    cases = ", ".join(f'("{name}", {name})' for name in CURVES.values())
    return f"""
#[allow(dead_code)]
#[path = {json.dumps(str(RUST), ensure_ascii=False)}]
mod motion;
use motion::*;
fn main() {{
    for (name, curve) in [{cases}] {{
        let mut progress = Motion::at(0.);
        progress.set(0., 1., curve, 0., false);
        for ms in 0..={LAST_MS} {{
            let value = progress.value(f64::from(ms) / 1000.);
            println!("{{name}} {{ms}} {{value}}");
        }}
    }}
}}
"""


def samples(folder, extension, compiler, code):
    source = folder / f"probe.{extension}"
    program = folder / f"runner-{extension}"
    source.write_text(code, encoding="utf-8")
    subprocess.run([*compiler, source, "-o", program], check=True)
    rows = subprocess.check_output([program], text=True).splitlines()
    result = {key: [] for key in CURVES.values()}
    for line in rows:
        name, ms, value = line.split()
        if len(result[name]) != int(ms):
            raise ValueError(f"{name} 표본 순서가 다릅니다")
        result[name].append(float(value))
    if any(len(values) != LAST_MS + 1 for values in result.values()):
        raise ValueError("표본 수가 다릅니다")
    return result


def main():
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        swift = samples(folder, "swift", ["xcrun", "swiftc", "-j", "2"], swift_probe())
        rust = samples(folder, "rs", ["rustc", "--edition", "2024"], rust_probe())
    print("곡선  Swift 80ms  Rust 80ms  Swift 최대값@ms  Rust 최대값@ms  최대 절대차@ms")
    for key in CURVES.values():
        s, r = swift[key], rust[key]
        delta = [abs(a - b) for a, b in zip(s, r)]
        print(key, f"{s[80]:.7f}", f"{r[80]:.7f}",
              *(f"{max(v):.8f}@{v.index(max(v))}" for v in (s, r, delta)))


if __name__ == "__main__":
    main()
