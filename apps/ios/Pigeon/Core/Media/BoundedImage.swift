import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// How large an image Pigeon agrees to decode. Every received image is a
/// claim from a peer, so its header is checked against a cap before a single
/// pixel is decoded.
nonisolated enum ImageDecodeLimit: Sendable {
  /// A pointer's thumbnail: at most 1,024 px a side.
  case thumbnail
  /// A full photo: at most 50 megapixels and 16,384 px a side.
  case full

  func allows(width: Int, height: Int) -> Bool {
    guard width > 0, height > 0 else { return false }
    switch self {
    case .thumbnail:
      return width <= 1024 && height <= 1024
    case .full:
      return width <= 16_384 && height <= 16_384 && width * height <= 50_000_000
    }
  }
}

/// Image decoding and encoding through ImageIO, bounded by `ImageDecodeLimit`.
/// Anything over the cap or malformed decodes to `nil`, and the app shows it
/// as a file.
nonisolated enum BoundedImage {
  static func decode(_ data: Data, limit: ImageDecodeLimit, maxPixelSize: Int?) -> CGImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, sourceOptions) else {
      return nil
    }
    return decode(source, limit: limit, maxPixelSize: maxPixelSize)
  }

  static func decode(url: URL, limit: ImageDecodeLimit, maxPixelSize: Int?) -> CGImage? {
    guard let source = CGImageSourceCreateWithURL(url as CFURL, sourceOptions) else { return nil }
    return decode(source, limit: limit, maxPixelSize: maxPixelSize)
  }

  /// The pixel size an image's header claims, if it is within `limit`.
  static func size(url: URL, limit: ImageDecodeLimit) -> (width: Int, height: Int)? {
    guard let source = CGImageSourceCreateWithURL(url as CFURL, sourceOptions),
      let size = pixelSize(source), limit.allows(width: size.width, height: size.height)
    else { return nil }
    return size
  }

  /// JPEG bytes with no metadata: no EXIF, GPS, TIFF maker fields, or IPTC.
  static func jpeg(_ image: CGImage, quality: Double) -> Data? {
    let output = NSMutableData()
    guard
      let destination = CGImageDestinationCreateWithData(
        output, UTType.jpeg.identifier as CFString, 1, nil)
    else { return nil }
    CGImageDestinationAddImage(
      destination, image,
      [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
    guard CGImageDestinationFinalize(destination) else { return nil }
    return output as Data
  }

  /// A JPEG thumbnail at most 320 px on its long edge and `maxBytes` long,
  /// lowering quality and then size until it fits; empty when nothing fits.
  static func thumbnail(_ image: CGImage, maxBytes: Int) -> Data {
    var edge = min(320, max(image.width, image.height))
    while edge >= 40 {
      if let scaled = scaled(image, maxEdge: edge) {
        for quality in [0.7, 0.5, 0.35] {
          if let data = jpeg(scaled, quality: quality), data.count <= maxBytes { return data }
        }
      }
      edge = edge * 3 / 4
    }
    return Data()
  }

  /// Re-encodes a thumbnail to fit `maxBytes`, for fitting a message's
  /// pointers into 64 KiB.
  static func shrinkThumbnail(_ thumbnail: Data, maxBytes: Int) -> Data {
    guard let image = decode(thumbnail, limit: .thumbnail, maxPixelSize: nil) else {
      return Data()
    }
    return Self.thumbnail(image, maxBytes: maxBytes)
  }

  static func scaled(_ image: CGImage, maxEdge: Int) -> CGImage? {
    let longEdge = max(image.width, image.height)
    guard longEdge > maxEdge else { return image }
    let scale = Double(maxEdge) / Double(longEdge)
    let width = max(1, Int((Double(image.width) * scale).rounded()))
    let height = max(1, Int((Double(image.height) * scale).rounded()))
    guard
      let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return nil }
    context.interpolationQuality = .high
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    return context.makeImage()
  }

  private static let sourceOptions = [kCGImageSourceShouldCache: false] as CFDictionary

  private static func decode(
    _ source: CGImageSource, limit: ImageDecodeLimit, maxPixelSize: Int?
  ) -> CGImage? {
    guard CGImageSourceGetCount(source) >= 1, let size = pixelSize(source),
      limit.allows(width: size.width, height: size.height)
    else { return nil }
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: min(maxPixelSize ?? .max, max(size.width, size.height)),
    ]
    return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
  }

  private static func pixelSize(_ source: CGImageSource) -> (width: Int, height: Int)? {
    guard
      let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let width = (properties[kCGImagePropertyPixelWidth] as? NSNumber)?.intValue,
      let height = (properties[kCGImagePropertyPixelHeight] as? NSNumber)?.intValue
    else { return nil }
    return (width, height)
  }
}

/// Fits a message's attachment pointers into the core's 64 KiB limit by
/// shrinking every thumbnail together, then dropping them.
nonisolated enum ThumbnailBudget {
  static let maximumPointersBytes = 64 * 1024
  static let maximumThumbnailBytes = 16 * 1024

  /// `baseBytes[i]` is pointer `i` encoded with no thumbnail. `shrink`
  /// re-encodes a thumbnail to at most the given bytes.
  static func fit(
    thumbnails: [Data], baseBytes: [Int], limit: Int, shrink: (Data, Int) -> Data
  ) -> [Data] {
    var current = thumbnails
    var cap = maximumThumbnailBytes
    while total(current, baseBytes: baseBytes) > limit {
      cap /= 2
      guard cap >= 512 else { return current.map { _ in Data() } }
      current = current.map { $0.count > cap ? shrink($0, cap) : $0 }
    }
    return current
  }

  static func total(_ thumbnails: [Data], baseBytes: [Int]) -> Int {
    zip(thumbnails, baseBytes).reduce(0) { sum, pair in
      sum + pair.1 + fieldBytes(pair.0.count)
    }
  }

  /// A protobuf bytes field: one tag byte, the varint length, the bytes.
  private static func fieldBytes(_ length: Int) -> Int {
    guard length > 0 else { return 0 }
    var varint = 1
    var rest = length >> 7
    while rest > 0 {
      varint += 1
      rest >>= 7
    }
    return 1 + varint + length
  }
}
