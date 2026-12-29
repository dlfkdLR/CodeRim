#!/usr/bin/env python3
"""Compare 28 off-screen SwiftUI and AppKit color fields using synthetic inputs."""
import argparse
import math
import shutil
from pathlib import Path

from motion import ROOT, RUST, capture, run, write_csv


def swift(work):
    notch = ROOT / "Sources/CodeRim/Notch"

    def definition(name, start):
        text = (notch / name).read_text()
        return text[text.index(start):].split("\n}", 1)[0] + "\n}\n"

    palette = definition("NotchRingStyle.swift", "enum NotchRingGradient:")
    color = definition("NotchDesign.swift", "extension Color {\n    init(notchHex")
    arc = definition("ProviderRing.swift", "struct ProviderRingProgressArc:")
    rotation = (notch / "NotchRingStyle.swift").read_text().split("static func gradientRotation", 1)[1]
    rotation = "static func gradientRotation" + rotation.split("\n    }", 1)[0] + "\n    }"
    probe = work / "Gradient.swift"
    probe.write_text(
        "import SwiftUI\nimport AppKit\n" + color + palette +
        "enum NotchLayout { static let trackStroke: CGFloat = 15.5*44/117; "
        "static let progressStroke: CGFloat = 8*44/117 }\n"
        "enum NotchRingAppearance { " + rotation + "\n}\n" + arc + """
@main struct Probe {
    @MainActor static func main() {
        for palette in NotchRingGradient.allCases {
            for k in 0...6 {
                let date = Date(timeIntervalSinceReferenceDate: 0.5 * Double(k))
                let rotation = NotchRingAppearance.gradientRotation(at: date)
                let style = AnyShapeStyle(AngularGradient(colors: palette.colors, center: .center))
                let arc = ProviderRingProgressArc(sweep: 1, style: style, rotation: rotation)
                    .rotationEffect(.degrees(-90)).frame(width: 44, height: 44)
                let renderer = ImageRenderer(content: arc)
                renderer.scale = 2
                let rep = NSBitmapImageRep(cgImage: renderer.cgImage!)
                    .converting(to: .sRGB, renderingIntent: .default)!
                precondition(rep.bitsPerSample == 8 && (3...4).contains(rep.samplesPerPixel))
                print(palette.rawValue, k, terminator: " ")
                for degree in 0..<360 {
                    let t = Double(degree) * Double.pi/180
                    let x = Int(44 + 38.15*sin(t)), y = Int(44 - 38.15*cos(t))
                    var v = [Int](repeating: 0, count: 4)
                    rep.getPixel(&v, atX: x, y: y)
                    print(v[0], v[1], v[2], terminator: " ")
                }
                print()
            }
        }
    }
}
""")
    run("xcrun", "swiftc", "-module-cache-path", work / "modules",
        "-parse-as-library", probe, "-o", work / "Gradient")
    return work / "Gradient"


def rust(work):
    dest = work / "rust"
    shutil.copytree(RUST, dest, ignore=shutil.ignore_patterns("target", ".build", "__pycache__"))
    mac = dest / "platform/macos"
    code = (mac / "src/native/smoke/notch/replay/visual.rs").read_text()
    bitmap = code[code.index("struct Bitmap {"):code.index("fn phase(")]
    with (mac / "src/native/notch.rs").open("a") as f:
        f.write("""
pub fn run_gradient() {
    use objc2_app_kit::{NSApplication, NSBitmapImageRep, NSColorSpace, NSColorRenderingIntent};
    use objc2::rc::autoreleasepool;
    use coderim_presentation::Size;
    fn require(ok:bool, message:&str) -> Result<(),String> {
        if ok { Ok(()) } else { Err(message.into()) }
    }
""" + bitmap + """
    let mtm=MainThreadMarker::new().unwrap();
    let _app=NSApplication::sharedApplication(mtm);
    let screen=Bounds::new(0.,0.,1512.,982.);
    let display=Display{screen,area:screen,scale:2.,camera:None};
    for gradient in [RingGradient::Aurora,RingGradient::Ocean,RingGradient::Sunset,RingGradient::Spectrum] {
        let mut model=DesktopState{edge:Edge::Right,size:Size::Medium,hover:false,
            ring_style:RingStyle::Gradient,animate_gradient:true,gradient,
            remaining:false,reduce_motion:false,..DesktopState::sample()};
        model.rings[0].used_percent=Some(100.);
        model.rings.resize(3,model.rings[0].clone());
        let n=Notch::new(mtm);
        let p=Layout::on_display(display,&model,true,0);
        n.panel.setFrame_display(p.frame.into(),false);
        let mut scene=Drawing::new(p,&model,0.);
        scene.update(p,&model,None,false,false,0.);
        assert!(!scene.access.reduce,"Reference requires system Reduce Motion off");
        n.surface.ivars().replace(Some(scene));
        for step in 0..=6 {
            autoreleasepool(|_| {
                n.present_frame(step as f64/2.);
                assert!(!n.panel.isVisible());
                let bitmap=Bitmap::new(&n.surface).unwrap();
                assert!((bitmap.scale-2.).abs()<0.001);
                print!("{} {step}",gradient.title(false).to_lowercase());
                for [r,g,b] in bitmap.band(p) {print!(" {r} {g} {b}");}
                println!();
            });
        }
    }
}
""")
    for file, code in [
        ("src/native/mod.rs", "pub use notch::run_gradient;"),
        ("src/lib.rs", "pub use native::run_gradient;"),
        ("examples/gradient.rs", "fn main(){coderim_macos::run_gradient()}"),
    ]:
        with (mac / file).open("a") as f:
            f.write("\n" + code + "\n")
    run("cargo", "build", "--offline", "--locked", "-p", "coderim-macos",
        "--example", "gradient", cwd=dest)
    return dest / "target/debug/examples/gradient"


def load(path):
    rows = {}
    for row in path.read_text().splitlines():
        name, step, *channels = row.split()
        assert len(channels) == 1080 and (name, int(step)) not in rows
        rows[name, int(step)] = list(map(int, channels))
    assert len(rows) == 28
    return rows


def phase(a, b):
    loop = b * 2
    rmse, angle = min(
        (math.sqrt(sum((x - y) ** 2 for x, y in zip(a, loop[3*i:])) / 1080), i)
        for i in range(360)
    )
    return (angle if angle <= 180 else angle - 360), round(rmse, 4)


def compare(work):
    sw, rs = load(work / "swift.txt"), load(work / "rust.txt")
    assert sw.keys() == rs.keys()
    rows = []
    for (name, step), reference in sw.items():
        value = rs[name, step]
        swift_angle, _ = phase(sw[name, 0], reference)
        rust_angle, _ = phase(rs[name, 0], value)
        offset, rmse = phase(reference, value)
        assert swift_angle % 360 == step * 60 % 360
        assert abs((rust_angle - swift_angle + 180) % 360 - 180) <= 2
        assert abs(offset) <= 2 and rmse < 8, (name, step, offset, rmse)
        rows.append(dict(palette=name, seconds=step/2, swift_clockwise_deg=swift_angle,
                         rust_clockwise_deg=rust_angle, swift_to_rust_deg=offset,
                         aligned_rgb_rmse=rmse))
    write_csv(work / "gradient.csv", rows)
    print(f"PASS {len(rows)} SwiftUI/AppKit gradient samples, {work / 'gradient.csv'}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="New temporary output directory")
    workspace = parser.parse_args().work.resolve()
    workspace.mkdir()
    capture(workspace, swift(workspace), output=workspace / "swift.txt")
    capture(workspace, rust(workspace), output=workspace / "rust.txt")
    compare(workspace)
