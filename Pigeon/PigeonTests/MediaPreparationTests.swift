import CoreGraphics
import ImageIO
import UniformTypeIdentifiers
import XCTest
import zlib

@testable import Pigeon

final class MediaPreparationTests: XCTestCase {
  private func workspace() throws -> URL {
    let url = try MediaPreparer.makeWorkspace()
    addTeardownBlock { try? FileManager.default.removeItem(at: url) }
    return url
  }

  private func image(width: Int, height: Int) throws -> CGImage {
    let context = try XCTUnwrap(
      CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.setFillColor(CGColor(red: 0.2, green: 0.5, blue: 0.8, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.setFillColor(CGColor(red: 0.9, green: 0.3, blue: 0.1, alpha: 1))
    context.fillEllipse(
      in: CGRect(x: width / 4, y: height / 4, width: width / 2, height: height / 2))
    return try XCTUnwrap(context.makeImage())
  }

  /// A JPEG carrying a GPS position, a capture date, and the camera model.
  private func photoWithMetadata(width: Int, height: Int) throws -> URL {
    let url = try workspace().appendingPathComponent("camera.jpg")
    let destination = try XCTUnwrap(
      CGImageDestinationCreateWithURL(url as CFURL, UTType.jpeg.identifier as CFString, 1, nil))
    let properties: [CFString: Any] = [
      kCGImagePropertyGPSDictionary: [
        kCGImagePropertyGPSLatitude: 48.8584, kCGImagePropertyGPSLatitudeRef: "N",
        kCGImagePropertyGPSLongitude: 2.2945, kCGImagePropertyGPSLongitudeRef: "E",
      ],
      kCGImagePropertyExifDictionary: [
        kCGImagePropertyExifDateTimeOriginal: "2026:12:01 09:30:00",
        kCGImagePropertyExifLensModel: "Test Lens",
      ],
      kCGImagePropertyTIFFDictionary: [
        kCGImagePropertyTIFFMake: "Pigeon Camera Co", kCGImagePropertyTIFFModel: "P1",
      ],
    ]
    CGImageDestinationAddImage(
      destination, try image(width: width, height: height), properties as CFDictionary)
    XCTAssertTrue(CGImageDestinationFinalize(destination))
    return url
  }

  private func properties(of url: URL) throws -> [CFString: Any] {
    let source = try XCTUnwrap(CGImageSourceCreateWithURL(url as CFURL, nil))
    return try XCTUnwrap(CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any])
  }

  func testAReencodedPhotoCarriesNoLocationOrCameraMetadata() throws {
    let original = try photoWithMetadata(width: 400, height: 300)
    XCTAssertNotNil(try properties(of: original)[kCGImagePropertyGPSDictionary])

    let reencoded = try MediaPreparer.reencodedPhoto(from: original, into: try workspace())
    let stripped = try properties(of: reencoded.url)

    XCTAssertEqual(reencoded.mediaType, "image/jpeg")
    XCTAssertNil(stripped[kCGImagePropertyGPSDictionary])
    let exif = stripped[kCGImagePropertyExifDictionary] as? [CFString: Any] ?? [:]
    XCTAssertNil(exif[kCGImagePropertyExifDateTimeOriginal])
    XCTAssertNil(exif[kCGImagePropertyExifLensModel])
    let tiff = stripped[kCGImagePropertyTIFFDictionary] as? [CFString: Any] ?? [:]
    XCTAssertNil(tiff[kCGImagePropertyTIFFMake])
    XCTAssertNil(tiff[kCGImagePropertyTIFFModel])
  }

  func testAPreparedPhotoKeepsItsOriginalOnlyAsTheLocationVariant() throws {
    let original = try photoWithMetadata(width: 400, height: 300)

    let prepared = try MediaPreparer.preparePhoto(at: original)
    defer { prepared.discard() }

    XCTAssertEqual(prepared.kind, .photo)
    XCTAssertNil(
      try properties(of: prepared.variant(includingLocation: false).url)[
        kCGImagePropertyGPSDictionary])
    XCTAssertNotNil(
      try properties(of: prepared.variant(includingLocation: true).url)[
        kCGImagePropertyGPSDictionary])
    XCTAssertFalse(prepared.thumbnail.isEmpty)
    XCTAssertLessThanOrEqual(prepared.thumbnail.count, 16 * 1024)
  }

  func testAPhotoIsScaledToAtMost4096PixelsOnItsLongEdge() throws {
    let original = try photoWithMetadata(width: 5000, height: 2500)

    let reencoded = try MediaPreparer.reencodedPhoto(from: original, into: try workspace())

    XCTAssertEqual(reencoded.width, 4096)
    XCTAssertEqual(reencoded.height, 2048)
  }

  func testAThumbnailFitsItsByteBudgetAndEdge() throws {
    let thumbnail = BoundedImage.thumbnail(try image(width: 3000, height: 2000), maxBytes: 4096)
    let decoded = try XCTUnwrap(
      BoundedImage.decode(thumbnail, limit: .thumbnail, maxPixelSize: nil))

    XCTAssertLessThanOrEqual(thumbnail.count, 4096)
    XCTAssertLessThanOrEqual(max(decoded.width, decoded.height), 320)
  }

  func testDecodeCapsRefuseOversizedImagesBeforeDecoding() throws {
    XCTAssertTrue(ImageDecodeLimit.thumbnail.allows(width: 1024, height: 1024))
    XCTAssertFalse(ImageDecodeLimit.thumbnail.allows(width: 1025, height: 10))
    XCTAssertTrue(ImageDecodeLimit.full.allows(width: 8000, height: 6000))
    XCTAssertFalse(ImageDecodeLimit.full.allows(width: 16_385, height: 1))
    XCTAssertFalse(ImageDecodeLimit.full.allows(width: 8000, height: 8000))
    XCTAssertFalse(ImageDecodeLimit.full.allows(width: 0, height: 10))

    let bomb = Self.pngHeader(width: 100_000, height: 100_000)
    XCTAssertNil(BoundedImage.decode(bomb, limit: .full, maxPixelSize: nil))
    let tall = Self.pngHeader(width: 2000, height: 10)
    XCTAssertNil(BoundedImage.decode(tall, limit: .thumbnail, maxPixelSize: nil))
  }

  func testMalformedImageBytesDoNotDecode() throws {
    XCTAssertNil(BoundedImage.decode(Data("not an image".utf8), limit: .full, maxPixelSize: nil))
    let jpeg = try XCTUnwrap(BoundedImage.jpeg(try image(width: 64, height: 64), quality: 0.8))
    XCTAssertNil(BoundedImage.decode(jpeg.prefix(40), limit: .thumbnail, maxPixelSize: nil))
    XCTAssertNotNil(BoundedImage.decode(jpeg, limit: .thumbnail, maxPixelSize: nil))
  }

  func testThumbnailsShrinkUntilAMessagesPointersFit() {
    let thumbnails = Array(repeating: Data(count: 16 * 1024), count: 10)
    let base = Array(repeating: 3_500, count: 10)
    var shrinks = 0

    let fitted = ThumbnailBudget.fit(
      thumbnails: thumbnails, baseBytes: base, limit: 64 * 1024
    ) { thumbnail, cap in
      shrinks += 1
      return thumbnail.prefix(cap)
    }

    XCTAssertLessThanOrEqual(ThumbnailBudget.total(fitted, baseBytes: base), 64 * 1024)
    XCTAssertGreaterThan(shrinks, 0)
    XCTAssertTrue(fitted.allSatisfy { !$0.isEmpty })
  }

  func testThumbnailsThatFitAreLeftAlone() {
    let thumbnails = [Data(count: 9000), Data(count: 12_000)]

    let fitted = ThumbnailBudget.fit(
      thumbnails: thumbnails, baseBytes: [400, 400], limit: 64 * 1024
    ) { _, _ in
      XCTFail("nothing should shrink")
      return Data()
    }

    XCTAssertEqual(fitted, thumbnails)
  }

  func testThumbnailsAreDroppedWhenNoSizeFits() {
    let fitted = ThumbnailBudget.fit(
      thumbnails: [Data(count: 2000)], baseBytes: [70_000], limit: 64 * 1024
    ) { thumbnail, cap in
      thumbnail.prefix(cap)
    }

    XCTAssertEqual(fitted, [Data()])
  }

  func testFileNamesCannotNameAPath() {
    XCTAssertEqual(MediaPreparer.sanitizedFileName("../../etc/passwd"), "Attachment....etcpasswd")
    XCTAssertEqual(MediaPreparer.sanitizedFileName("report\u{0}.pdf"), "report.pdf")
    XCTAssertEqual(MediaPreparer.sanitizedFileName(".."), "Attachment")
    XCTAssertEqual(MediaPreparer.sanitizedFileName(""), "Attachment")
    XCTAssertLessThanOrEqual(
      MediaPreparer.sanitizedFileName(String(repeating: "é", count: 300)).utf8.count, 255)
  }

  /// A PNG whose header claims `width` by `height` and whose pixel data is
  /// missing, so only a decoder that trusts the header would allocate for it.
  private static func pngHeader(width: UInt32, height: UInt32) -> Data {
    var png = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
    var ihdr = Data("IHDR".utf8)
    for value in [width, height] {
      withUnsafeBytes(of: value.bigEndian) { ihdr.append(contentsOf: $0) }
    }
    ihdr.append(contentsOf: [8, 2, 0, 0, 0])
    withUnsafeBytes(of: UInt32(13).bigEndian) { png.append(contentsOf: $0) }
    png.append(ihdr)
    let crc = ihdr.withUnsafeBytes { bytes in
      UInt32(crc32(0, bytes.bindMemory(to: Bytef.self).baseAddress, uInt(bytes.count)))
    }
    withUnsafeBytes(of: crc.bigEndian) { png.append(contentsOf: $0) }
    return png
  }
}
