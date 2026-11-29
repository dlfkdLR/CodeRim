import CoreGraphics
import Foundation
import ImageIO

let url = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
guard let source = CGImageSourceCreateWithURL(url, nil),
  let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
  let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)
else { fatalError("Could not load menu screenshot") }

var pixels = Data(count: image.width * image.height * 4)
pixels.withUnsafeMutableBytes { bytes in
  let format = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
  guard
    let context = CGContext(
      data: bytes.baseAddress, width: image.width, height: image.height,
      bitsPerComponent: 8, bytesPerRow: image.width * 4,
      space: colorSpace, bitmapInfo: format)
  else { fatalError("RGBA allocation failed") }
  context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
}
let header = Data("\(image.width) \(image.height)\n".utf8)
FileHandle.standardOutput.write(header + pixels)
