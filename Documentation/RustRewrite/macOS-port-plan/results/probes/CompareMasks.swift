import AppKit
import CoreGraphics
import Foundation
import ImageIO

struct Bitmap {
  let img: CGImage
  let w: Int, h: Int
  var anchor: Int
  let edge: String
  var bytes: [UInt8]
  init(_ root: URL, _ name: String, _ edge: String, _ anchor: Double) {
    let input = CGImageSourceCreateWithURL(
      root.appendingPathComponent(name + ".png") as CFURL, nil)!
    img = CGImageSourceCreateImageAtIndex(input, 0, nil)!
    let picture = img
    let width = picture.width
    let height = picture.height
    w = width
    h = height
    self.edge = edge
    self.anchor = Int((anchor * 2).rounded())
    var data = [UInt8](repeating: 0, count: width * height * 4)
    data.withUnsafeMutableBytes { ptr in
      let c = CGContext(
        data: ptr.baseAddress, width: width, height: height, bitsPerComponent: 8,
        bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
      c.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
    }
    bytes = data
  }
  func pos(_ along: Int, _ across: Int) -> Int {
    let i = anchor + along
    let x: Int
    let y: Int
    switch edge {
    case "left":
      x = across
      y = i
    case "right":
      x = w - across - 1
      y = i
    case "top":
      x = i
      y = across
    default:
      x = i
      y = h - across - 1
    }
    if x < 0 || x >= w || y < 0 || y >= h { return -1 }
    return (y * w + x) * 4
  }
  func channel(_ a: Int, _ b: Int, _ k: Int = 3) -> Int {
    let i = pos(a, b)
    return i < 0 ? 0 : Int(bytes[i + k])
  }
  func depth() -> Double {
    let row = (0..<400).map { channel(0, $0) }
    guard let first = row.firstIndex(where: { $0 >= 128 }), first < 4 else { return 0 }
    let end = row[first...].firstIndex(where: { $0 < 128 }) ?? 400
    return Double(end - first) / 2
  }
  func card() -> [Double] {
    let row = (-640..<640).map { channel($0, 370) }
    let samples = row.filter { $0 >= 6 }.sorted()
    let alpha = samples.isEmpty ? 0 : samples[samples.count / 2]
    if alpha < 6 { return [-999, 0, 0] }
    let first = row.firstIndex(where: { $0 >= alpha / 2 })!
    let last = row.lastIndex(where: { $0 >= alpha / 2 })!
    return [Double(first + last + 1 - 1280) / 4, Double(last - first + 1) / 2, Double(alpha) / 255]
  }
  func label(_ ring: Double) -> Double {
    let base = Int((2 * ring).rounded())
    var total = 0
    for y in (base + 62)..<(base + 102) { for x in 12..<125 { total += channel(y, x, 1) } }
    return Double(total) / 1020
  }
  func maskMetrics(_ other: Bitmap) -> [Double] {
    var count = 0
    var shared = 0
    var a = 0
    var b = 0
    var lightA = 0
    var lightB = 0
    var inkA = 0
    var inkB = 0
    for i in -450..<450 {
      for j in 0..<348 {
        let l = pos(i, j)
        let r = other.pos(i, j)
        let selectedA = l >= 0 && bytes[l + 3] >= 128
        let selectedB = r >= 0 && other.bytes[r + 3] >= 128
        if selectedA {
          a += 1
          lightA += Int(bytes[l + 1])
          inkA += max(Int(bytes[l]), Int(bytes[l + 1]), Int(bytes[l + 2]))
        }
        if selectedB {
          b += 1
          lightB += Int(other.bytes[r + 1])
          inkB += max(Int(other.bytes[r]), Int(other.bytes[r + 1]), Int(other.bytes[r + 2]))
        }
        if selectedA || selectedB { count += 1 }
        if selectedA && selectedB { shared += 1 }
      }
    }
    return [
      Double(a) / 4, Double(b) / 4, Double(shared) / Double(max(count, 1)), Double(inkA) / 1020,
      Double(inkB) / 1020,
    ]
  }
}
let root = URL(fileURLWithPath: CommandLine.arguments[1])
let sv = try String(contentsOf: root.appendingPathComponent("sw.txt"), encoding: .utf8).split(
  separator: "\n")
let rv = try String(contentsOf: root.appendingPathComponent("rs.txt"), encoding: .utf8).split(
  separator: "\n")
precondition(sv.count == rv.count)
print(
  "series,edge,size,n,camera,stage,requested_ms,trigger_interval_ms,swift_layout_ms,swift_capture_ms,rust_sample_ms,swift_done_ms,swift_depth,rust_depth,swift_area,rust_area,mask_iou,swift_lit,rust_lit,swift_card_along,swift_card_length,swift_card_alpha,rust_card_along,rust_card_length,rust_card_alpha,swift_handle_length,rust_handle_length,swift_handle_depth,rust_handle_depth,rust_target_live,rust_final_center_hit,rust_arc_pct,rust_spin_deg,rust_press,rust_frames,swift_visible,rust_visible,rust_label,rust_current_center_hit"
)
for (sl, rl) in zip(sv, rv) {
  autoreleasepool {
    let s = sl.split(separator: " ").map(String.init)
    let r = rl.split(separator: " ").map(String.init)
    let nm = s[0] + "-" + s[5] + "-" + s[6]
    precondition(nm == r[0] + "-" + r[1] + "-" + r[2])
    let sw = Bitmap(root, "sw/" + nm, s[1], Double(s[13])!)
    let rs = Bitmap(root, "rs/" + nm, s[1], Double(r[5])!)
    precondition(
      sw.w == Int(Double(s[11])! * 2) && sw.h == Int(Double(s[12])! * 2)
        && rs.w == Int(Double(r[3])! * 2) && rs.h == Int(Double(r[4])! * 2))
    var cells = Array(s[0...6])
    var measures = [s[7], s[8], s[9], s[9], s[10]].map { Double($0)! }
    measures += [sw.depth(), rs.depth()]
    measures += sw.maskMetrics(rs)
    measures += sw.card() + rs.card()
    measures += [s[16], r[8], s[17], r[9]].map { Double($0)! }
    cells += measures.map { String(format: "%.4f", $0) }
    cells +=
      [r[15], r[16]] + [r[17], r[18], r[19]].map { String(format: "%.4f", Double($0)!) } + [
        r[20], s[20], r[23], r[24], r[25],
      ]
    print(cells.joined(separator: ","))
  }
}
