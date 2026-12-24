import CryptoKit
import XCTest

@testable import Pigeon

final class MediaStoreTests: XCTestCase {
  private var directory: URL!
  private var store: MediaStore!

  override func setUpWithError() throws {
    directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("media-store-\(UUID().uuidString)", isDirectory: true)
    store = MediaStore(key: SymmetricKey(size: .bits256), directory: directory)
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: directory)
  }

  private func plaintextFile(_ bytes: Int) throws -> (URL, Data) {
    let data = Data((0..<bytes).map { UInt8(truncatingIfNeeded: $0 &* 31) })
    let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try data.write(to: url)
    addTeardownBlock { try? FileManager.default.removeItem(at: url) }
    return (url, data)
  }

  func testASavedAttachmentOpensWholeAndSegmentBySegment() throws {
    let (source, data) = try plaintextFile(MediaStore.segmentBytes * 2 + 777)

    try store.save("photo-1", from: source)

    XCTAssertTrue(store.contains("photo-1"))
    XCTAssertEqual(try store.data("photo-1"), data)
    let info = try store.info("photo-1")
    XCTAssertEqual(info.size, UInt64(data.count))
    XCTAssertEqual(info.segments, 3)
    XCTAssertEqual(try store.segment("photo-1", index: 2), data.suffix(777))
    XCTAssertEqual(
      try store.segment("photo-1", index: 1),
      data.subdata(in: MediaStore.segmentBytes..<(2 * MediaStore.segmentBytes)))
  }

  func testCleaningUpDoesNotBreakASaveInProgress() async throws {
    let (source, data) = try plaintextFile(MediaStore.segmentBytes * 8)
    let store = try XCTUnwrap(store)
    let save = Task.detached { try store.save("photo-1", from: source) }
    let partial = directory.appendingPathComponent("photo-1.media.partial")
    while !FileManager.default.fileExists(atPath: partial.path) { await Task.yield() }

    store.removeAll(except: ["photo-1"])

    try await save.value
    XCTAssertEqual(try store.data("photo-1"), data)
  }

  func testCleaningUpDeletesAPartialFileACrashLeft() throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let partial = directory.appendingPathComponent("photo-1.media.partial")
    try Data("half".utf8).write(to: partial)

    store.removeAll(except: ["photo-1"])

    XCTAssertFalse(FileManager.default.fileExists(atPath: partial.path))
  }

  func testTheFileOnDiskIsNotThePlaintext() throws {
    let (source, data) = try plaintextFile(4096)
    try store.save("file-1", from: source)

    let sealed = try Data(contentsOf: directory.appendingPathComponent("file-1.media"))

    XCTAssertNil(sealed.range(of: data.prefix(64)))
  }

  func testATamperedSegmentFailsToOpen() throws {
    let (source, _) = try plaintextFile(5000)
    try store.save("file-1", from: source)
    let url = directory.appendingPathComponent("file-1.media")
    var sealed = try Data(contentsOf: url)
    sealed[sealed.count - 1] ^= 1
    try sealed.write(to: url)

    XCTAssertThrowsError(try store.data("file-1")) { error in
      guard case MediaStoreError.authenticationFailed = error else {
        return XCTFail("unexpected \(error)")
      }
    }
  }

  func testAFileMovedUnderAnotherIDFailsToOpen() throws {
    let (source, _) = try plaintextFile(5000)
    try store.save("file-1", from: source)
    try FileManager.default.copyItem(
      at: directory.appendingPathComponent("file-1.media"),
      to: directory.appendingPathComponent("file-2.media"))

    XCTAssertThrowsError(try store.data("file-2")) { error in
      guard case MediaStoreError.authenticationFailed = error else {
        return XCTFail("unexpected \(error)")
      }
    }
  }

  func testATruncatedFileFailsToOpen() throws {
    let (source, _) = try plaintextFile(MediaStore.segmentBytes + 10)
    try store.save("video-1", from: source)
    let url = directory.appendingPathComponent("video-1.media")
    let sealed = try Data(contentsOf: url)
    try sealed.prefix(sealed.count - 100).write(to: url)

    XCTAssertThrowsError(try store.data("video-1"))
  }

  func testAFailedSaveThrowsAndLeavesNoFile() throws {
    let (source, _) = try plaintextFile(100)
    try Data().write(to: directory)

    XCTAssertThrowsError(try store.save("photo-1", from: source)) { error in
      guard case MediaStoreError.writeFailed = error else {
        return XCTFail("unexpected \(error)")
      }
    }
    XCTAssertFalse(store.contains("photo-1"))
    try FileManager.default.removeItem(at: directory)
  }

  func testAnIDThatCouldNameAPathIsRefused() throws {
    let (source, _) = try plaintextFile(10)

    for id in ["../escape", "a/b", "", String(repeating: "a", count: 81)] {
      XCTAssertThrowsError(try store.save(id, from: source), id) { error in
        guard case MediaStoreError.invalidID = error else {
          return XCTFail("unexpected \(error)")
        }
      }
    }
  }

  func testPruningKeepsOnlyNamedAttachments() throws {
    let (source, _) = try plaintextFile(10)
    try store.save("keep", from: source)
    try store.save("drop", from: source)

    store.removeAll(except: ["keep"])

    XCTAssertTrue(store.contains("keep"))
    XCTAssertFalse(store.contains("drop"))
  }

  func testAnEmptyFileRoundTrips() throws {
    let (source, _) = try plaintextFile(0)
    try store.save("empty", from: source)

    XCTAssertEqual(try store.info("empty").segments, 1)
    XCTAssertEqual(try store.data("empty"), Data())
  }
}
