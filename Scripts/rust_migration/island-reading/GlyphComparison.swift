import CoreGraphics
import CryptoKit
import Foundation

private func hash(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

private func geometry(_ path: CGPath) -> String {
    var bytes = Data()
    path.applyWithBlock { item in
        let element = item.pointee
        bytes.append(UInt8(element.type.rawValue))
        switch element.type {
        case .moveToPoint, .addLineToPoint:
            let point = element.points[0]
            for coordinate in [point.x, point.y] {
                var bits = Double(coordinate).bitPattern.littleEndian
                withUnsafeBytes(of: &bits) { bytes.append(contentsOf: $0) }
            }
        case .closeSubpath: break
        default: preconditionFailure("A provider polygon contains a curve")
        }
    }
    return hash(bytes)
}

private func raster(_ path: CGPath, scale: Int) -> String {
    let width = 70 * scale
    var bytes = Data(count: width * width * 4)
    bytes.withUnsafeMutableBytes { storage in
        let context = CGContext(data: storage.baseAddress, width: width, height: width, bitsPerComponent: 8,
                                bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue)!
        context.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
        context.setFillColor(red: 0.1, green: 0.6, blue: 0.8, alpha: 0.91)
        context.addPath(path)
        context.fillPath(using: .evenOdd)
    }
    return hash(bytes)
}

func compareProviderArtwork() {
    let dimensions: [CGFloat] = [0, -5.03125, 0.001, 12, 18, 31.5, 43.67]
    var rectangles = (0..<43).map { index in
        CGRect(x: CGFloat(index * 17 % 23) - 4.25, y: CGFloat(index * 3 % 17) + 0.75,
               width: dimensions[index % dimensions.count] + CGFloat(index % 4) / 37,
               height: dimensions[(index * 3 + 2) % dimensions.count] + CGFloat(index % 5) / 91)
    }
    let list = CGRect(x: 0, y: 0, width: 22, height: 22)
    rectangles += [list, list.offsetBy(dx: 0.25, dy: 0), CGRect(x: 0, y: 0, width: 22, height: 21), list]
    for (index, rect) in rectangles.enumerated() {
        for openAI in [true, false] {
            let path = islandProviderPath(openAI: openAI, in: rect)
            let elements = geometry(path)
            for scale in 1...3 { print(index, openAI, scale, elements, raster(path, scale: scale)) }
        }
    }
}
