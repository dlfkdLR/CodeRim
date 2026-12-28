import AppKit
// Compare visible pixels in the two off-screen AppKit runs. No window-server screenshots.
import Foundation
import ImageIO

let tsv = try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
let out = URL(fileURLWithPath: CommandLine.arguments[2])
struct Source {
  let image: CGImage
  let width: Int
  let height: Int
  let label: String
  let path: String
  init(_ path: String, _ label: String, _ crop: String, _ scale: Int = 2) {
    let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil)!
    let raster = CGImageSourceCreateImageAtIndex(source, 0, nil)!
    let coords = crop.split(separator: ",").map { Int($0)! }
    precondition(raster.width % scale == 0 && raster.height % scale == 0)
    let x = coords[0]
    let y = coords[1]
    let width = coords.count > 2 ? coords[2] : raster.width / scale - x
    let height = coords.count > 3 ? coords[3] : raster.height / scale - y
    precondition(
      x >= 0 && y >= 0 && (x + width) * scale <= raster.width
        && (y + height) * scale <= raster.height)
    self.image = raster.cropping(
      to: CGRect(x: x * scale, y: y * scale, width: width * scale, height: height * scale))!
    self.width = width
    self.height = height
    self.path = path
    self.label = label
  }
}
func rgba(_ image: CGImage) -> [UInt32] {
  var buffer = [UInt32](repeating: 0, count: image.width * image.height)
  buffer.withUnsafeMutableBytes { pixels in
    let context = CGContext(
      data: pixels.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8,
      bytesPerRow: 4 * image.width, space: CGColorSpace(name: CGColorSpace.sRGB)!,
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
  }
  return buffer
}

func compare(_ a: CGImage, _ b: CGImage) -> Int {
  precondition(a.width == b.width && a.height == b.height)
  let first = rgba(a)
  let second = rgba(b)
  var changed = 0
  for i in first.indices where first[i] != second[i] {
    changed += 1
  }
  return changed
}

for row in tsv.split(separator: "\n") {
  autoreleasepool {
    let f = row.components(separatedBy: "\t")
    let sources = [Source(f[3], f[2], f[4], Int(f[9])!), Source(f[6], f[5], f[7])]
    let scale = Int(f[8])!
    let gutter = 10
    let header = 44
    let width = sources[0].width + sources[1].width + gutter
    let h = max(sources[0].height, sources[1].height)
    let fullheight = h + header
    let bmp = NSBitmapImageRep(
      bitmapDataPlanes: nil, pixelsWide: width * scale, pixelsHigh: fullheight * scale,
      bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
      colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: bmp)!
    NSGraphicsContext.current = context
    let ctx = context.cgContext
    ctx.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    ctx.interpolationQuality = scale == 2 ? .none : .high
    NSColor(srgbRed: 0.10, green: 0.12, blue: 0.15, alpha: 1).setFill()
    NSRect(x: 0, y: 0, width: width, height: fullheight).fill()
    var x = 0
    for s in sources {
      let y = h - s.height
      let box = CGRect(x: x, y: y, width: s.width, height: s.height)
      (s.path.contains("light") ? NSColor(white: 0.96, alpha: 1) : NSColor(white: 0.12, alpha: 1))
        .setFill()
      box.fill()
      ctx.draw(s.image, in: box)
      let title: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 14, weight: .semibold), .foregroundColor: NSColor.white,
      ]
      let descriptor: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 12, weight: .regular),
        .foregroundColor: NSColor(srgbRed: 0.77, green: 0.81, blue: 0.86, alpha: 1),
      ]
      let suffix = f[1] as NSString
      let size = suffix.size(withAttributes: descriptor)
      let labelWidth = (s.label as NSString).size(withAttributes: title).width
      precondition(
        labelWidth + size.width + 42 < CGFloat(s.width),
        "\(labelWidth) + \(size.width) in \(s.width) \(f[0])")
      (s.label as NSString).draw(at: NSPoint(x: x + 14, y: h + 14), withAttributes: title)
      suffix.draw(
        at: NSPoint(x: CGFloat(x + s.width - 14) - size.width, y: CGFloat(h + 14)),
        withAttributes: descriptor)
      x += s.width + gutter
    }
    NSGraphicsContext.current = nil
    let data = bmp.representation(using: .png, properties: [:])!
    try! data.write(to: out.appendingPathComponent(f[0] + ".png"))
    var differing = compare(sources[1].image, Source(f[11], f[5], f[7]).image)
    if f[10] != "-" { differing += compare(sources[0].image, Source(f[10], f[2], f[4]).image) }
    let reference = Source(f[12], "", "0,0", scale).image
    let generated = CGImageSourceCreateImageAtIndex(
      CGImageSourceCreateWithData(data as CFData, nil)!, 0, nil)!
    let box = CGRect(
      x: (sources[0].width + gutter) * scale, y: header * scale,
      width: sources[1].width * scale, height: sources[1].height * scale)
    let previous = compare(generated.cropping(to: box)!, reference.cropping(to: box)!)
    print(f[0], bmp.pixelsWide, bmp.pixelsHigh, differing, previous, separator: "\t")
  }
}
