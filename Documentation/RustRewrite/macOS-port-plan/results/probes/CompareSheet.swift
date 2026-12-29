import AppKit
import Foundation
import ImageIO

// Paired views share the notch edge and center, regardless of the panel margin.
// Draw directly from the snapshots at one native sample per output pixel.
let args = CommandLine.arguments.map { URL(fileURLWithPath: $0) }
let source = args[1]
let output = args[2]
let historical = args.count > 3
let keys = historical ? ["sw", "prior", "rs"] : ["sw", "rs"]
let labels = historical ? ["Swift", "Rust 이전", "Rust 현재"] : ["Swift", "Rust 현재"]

func sheet(
  _ key: String, _ heading: String, _ cases: [(String, String)], _ width: Int, _ height: Int,
  _ center: Int
) throws {
  let root = historical ? args[3] : source
  let gutter = 24
  let labelWidth = 224
  let top = 164
  let w = labelWidth + (width + gutter) * cases.count
  let h = top + (height + gutter) * keys.count
  let surface = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h, bitsPerSample: 8, samplesPerPixel: 4,
    hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
  let graphics = NSGraphicsContext(bitmapImageRep: surface)!
  let context = graphics.cgContext
  let ink = NSColor(srgbRed: 0.09, green: 0.16, blue: 0.22, alpha: 1)
  let accent = NSColor(srgbRed: 0.02, green: 0.39, blue: 0.36, alpha: 1)
  NSGraphicsContext.saveGraphicsState()
  NSGraphicsContext.current = graphics
  defer { NSGraphicsContext.restoreGraphicsState() }
  NSColor.white.setFill()
  NSRect(x: 0, y: 0, width: w, height: h).fill()
  func text(_ title: String, _ x: Int, _ y: Int, _ size: CGFloat, _ color: NSColor) {
    (title as NSString).draw(at: NSPoint(x: x, y: h - y - Int(size)), withAttributes: [
      .font: NSFont.systemFont(ofSize: size, weight: .semibold), .foregroundColor: color
    ])
  }
  text(heading, 22, 34, 39, ink)
  for (i, lang) in keys.enumerated() {
    let y = h - top - i * (height + gutter) - height
    text(labels[i], 22, h - y - (height + 33) / 2, 32, i == keys.count - 1 ? accent : ink)
    for (j, sample) in cases.enumerated() {
      let x = labelWidth + (width + gutter) * j
      if i == 0 { text(sample.1, x, top - 64, 27, ink) }
      let input = root.appendingPathComponent(lang + "/" + sample.0 + ".png")
      let src = CGImageSourceCreateWithURL(input as CFURL, nil)!
      let img = CGImageSourceCreateImageAtIndex(src, 0, nil)!
      let crop = img.cropping(to: CGRect(
        x: img.width - width, y: img.height/2 + center - height/2, width: width, height: height))!
      let rect = CGRect(x: x, y: y, width: width, height: height)
      NSColor(srgbRed: 0.89, green: 0.92, blue: 0.95, alpha: 1).setFill()
      rect.fill()
      context.draw(crop, in: rect)
    }
  }
  try surface.representation(using: .png, properties: [:])!.write(
    to: output.appendingPathComponent(key + ".png"))
}

try sheet("values", "측정값이 바뀌는 순간", [
  ("H-220-read-220", "90%  ·  224.4 ms"), ("I-425-clear-425", "0%  ·  428.3 ms")],
  354, 236, 11)
try sheet("cards", "카드 등장과 해제", [
  ("C-120-first-120", "등장  ·  130.1 ms"), ("C-700-first-700", "정지  ·  708.6 ms"),
  ("F-120-dismiss-120", "해제  ·  123.6 ms")], 650, 448, -224)

