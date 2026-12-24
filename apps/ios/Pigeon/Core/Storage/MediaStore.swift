import CryptoKit
import Foundation
import Synchronization

nonisolated enum MediaStoreError: Error {
  case invalidID
  case notFound
  case writeFailed
  case unreadable
  case openFailed(any Error)
  case authenticationFailed
}

/// Attachments at rest: one file per attachment, sealed under the vault key in
/// 1 MiB segments so neither saving nor uploading a video holds it in memory.
///
/// A file is a header (`PGMEDIA1`, `u32be` segment count, `u64be` size) and
/// then each segment as `u32be` length and an AES-GCM box. A segment's
/// associated data binds the attachment id, its index, the count, and the
/// size, so segments cannot be swapped between files, reordered, or cut off.
///
/// Files use `completeFileProtectionUntilFirstUserAuthentication` like the
/// encrypted store, so a running app saves media while the phone is locked.
nonisolated final class MediaStore: Sendable {
  static let segmentBytes = 1024 * 1024
  private static let magic = Data("PGMEDIA1".utf8)
  private static let headerBytes = 8 + 4 + 8
  private static let boxOverhead = 12 + 16
  private static let domain = Data("pigeon/media-segment/v1".utf8)

  let directory: URL
  private let key: SymmetricKey
  /// Files `save` is writing now, which `removeAll` leaves alone.
  private let saving = Mutex<Set<String>>([])

  init(key: SymmetricKey, directory: URL) {
    self.key = key
    self.directory = directory
  }

  func contains(_ id: String) -> Bool {
    guard let url = try? fileURL(id) else { return false }
    return FileManager.default.fileExists(atPath: url.path)
  }

  /// Seals the plaintext file at `source` as attachment `id`, replacing any
  /// earlier copy only once the new one is complete and synced.
  func save(_ id: String, from source: URL) throws {
    let destination = try fileURL(id)
    let partial = destination.appendingPathExtension("partial")
    saving.withLock { _ = $0.insert(partial.lastPathComponent) }
    defer { saving.withLock { _ = $0.remove(partial.lastPathComponent) } }
    try write(id, from: source, to: destination, through: partial)
  }

  private func write(
    _ id: String, from source: URL, to destination: URL, through partial: URL
  ) throws {
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      let input = try FileHandle(forReadingFrom: source)
      defer { try? input.close() }
      let size = try input.seekToEnd()
      try input.seek(toOffset: 0)
      let count = Self.segmentCount(size: size)
      guard
        FileManager.default.createFile(
          atPath: partial.path, contents: nil,
          attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
      else { throw MediaStoreError.writeFailed }
      let output = try FileHandle(forWritingTo: partial)
      defer { try? output.close() }
      var header = Self.magic
      Self.append(UInt32(count), to: &header)
      Self.append(size, to: &header)
      try output.write(contentsOf: header)
      for index in 0..<count {
        let segment = try input.read(upToCount: Self.segmentBytes) ?? Data()
        let box = try SecretBox.seal(
          segment, key: key,
          authenticating: associatedData(id, index: index, count: count, size: size))
        var framed = Data()
        Self.append(UInt32(box.count), to: &framed)
        framed.append(box)
        try output.write(contentsOf: framed)
      }
      try output.synchronize()
      if FileManager.default.fileExists(atPath: destination.path) {
        _ = try FileManager.default.replaceItemAt(destination, withItemAt: partial)
      } else {
        try FileManager.default.moveItem(at: partial, to: destination)
      }
    } catch {
      try? FileManager.default.removeItem(at: partial)
      throw MediaStoreError.writeFailed
    }
  }

  /// The plaintext size and segment count of attachment `id`.
  func info(_ id: String) throws -> (size: UInt64, segments: Int) {
    let handle = try reader(id)
    defer { try? handle.close() }
    return try header(handle)
  }

  /// Segment `index` of attachment `id`, opened and checked.
  func segment(_ id: String, index: Int) throws -> Data {
    let handle = try reader(id)
    defer { try? handle.close() }
    let (size, count) = try header(handle)
    guard index >= 0, index < count else { throw MediaStoreError.unreadable }
    let stride = 4 + Self.segmentBytes + Self.boxOverhead
    try handle.seek(toOffset: UInt64(Self.headerBytes + index * stride))
    return try readSegment(handle, id: id, index: index, count: count, size: size)
  }

  /// Opens attachment `id` into a plaintext file at `destination`, for a
  /// viewer that needs a file URL. The caller deletes it when done.
  func export(_ id: String, to destination: URL) throws {
    let handle = try reader(id)
    defer { try? handle.close() }
    let (size, count) = try header(handle)
    guard
      FileManager.default.createFile(
        atPath: destination.path, contents: nil,
        attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
    else { throw MediaStoreError.writeFailed }
    let output = try FileHandle(forWritingTo: destination)
    defer { try? output.close() }
    do {
      for index in 0..<count {
        try output.write(
          contentsOf: readSegment(handle, id: id, index: index, count: count, size: size))
      }
    } catch {
      try? FileManager.default.removeItem(at: destination)
      throw error
    }
  }

  /// The whole attachment in memory, for images already within the decode caps.
  func data(_ id: String) throws -> Data {
    let handle = try reader(id)
    defer { try? handle.close() }
    let (size, count) = try header(handle)
    var plaintext = Data(capacity: Int(size))
    for index in 0..<count {
      plaintext.append(try readSegment(handle, id: id, index: index, count: count, size: size))
    }
    return plaintext
  }

  func remove(_ id: String) {
    guard let url = try? fileURL(id) else { return }
    try? FileManager.default.removeItem(at: url)
  }

  /// Deletes every stored attachment whose id is not in `keep`, so media of
  /// deleted messages and chats never outlives them.
  func removeAll(except keep: Set<String>) {
    let files =
      (try? FileManager.default.contentsOfDirectory(
        at: directory, includingPropertiesForKeys: nil)) ?? []
    let current = saving.withLock(\.self)
    for file in files
    where !keep.contains(file.deletingPathExtension().lastPathComponent)
      && !current.contains(file.lastPathComponent)
    {
      try? FileManager.default.removeItem(at: file)
    }
  }

  /// Deletes every stored attachment. True when none remain.
  func wipe() -> Bool {
    guard FileManager.default.fileExists(atPath: directory.path) else { return true }
    do {
      try FileManager.default.removeItem(at: directory)
      return true
    } catch {
      return false
    }
  }

  private func fileURL(_ id: String) throws -> URL {
    guard Self.isValidID(id) else { throw MediaStoreError.invalidID }
    return directory.appendingPathComponent(id).appendingPathExtension("media")
  }

  private func reader(_ id: String) throws -> FileHandle {
    let url = try fileURL(id)
    guard FileManager.default.fileExists(atPath: url.path) else { throw MediaStoreError.notFound }
    do {
      return try FileHandle(forReadingFrom: url)
    } catch {
      throw MediaStoreError.openFailed(error)
    }
  }

  private func header(_ handle: FileHandle) throws -> (UInt64, Int) {
    guard let bytes = try? handle.read(upToCount: Self.headerBytes),
      bytes.count == Self.headerBytes, bytes.prefix(8) == Self.magic
    else { throw MediaStoreError.unreadable }
    let count = Int(Self.read(UInt32.self, from: bytes, at: 8))
    let size = Self.read(UInt64.self, from: bytes, at: 12)
    guard count == Self.segmentCount(size: size) else { throw MediaStoreError.unreadable }
    return (size, count)
  }

  private func readSegment(
    _ handle: FileHandle, id: String, index: Int, count: Int, size: UInt64
  ) throws -> Data {
    guard let prefix = try? handle.read(upToCount: 4), prefix.count == 4 else {
      throw MediaStoreError.unreadable
    }
    let length = Int(Self.read(UInt32.self, from: prefix, at: 0))
    guard length <= Self.segmentBytes + Self.boxOverhead,
      let box = try? handle.read(upToCount: length), box.count == length
    else { throw MediaStoreError.unreadable }
    do {
      return try SecretBox.open(
        box, key: key,
        authenticating: associatedData(id, index: index, count: count, size: size))
    } catch {
      throw MediaStoreError.authenticationFailed
    }
  }

  private static func append<T: FixedWidthInteger>(_ value: T, to data: inout Data) {
    Swift.withUnsafeBytes(of: value.bigEndian) { data.append(contentsOf: $0) }
  }

  private static func read<T: FixedWidthInteger>(_: T.Type, from data: Data, at offset: Int) -> T {
    var value: T = 0
    let start = data.startIndex + offset
    for byte in data[start..<(start + MemoryLayout<T>.size)] {
      value = value << 8 | T(byte)
    }
    return value
  }

  private func associatedData(_ id: String, index: Int, count: Int, size: UInt64) -> Data {
    var data = Self.domain
    data.append(UInt8(id.utf8.count))
    data.append(Data(id.utf8))
    Self.append(UInt32(index), to: &data)
    Self.append(UInt32(count), to: &data)
    Self.append(size, to: &data)
    return data
  }
}

nonisolated extension MediaStore {
  static func segmentCount(size: UInt64) -> Int {
    max(1, Int((size + UInt64(segmentBytes) - 1) / UInt64(segmentBytes)))
  }

  static func isValidID(_ id: String) -> Bool {
    (1...80).contains(id.utf8.count)
      && id.utf8.allSatisfy { byte in
        (0x30...0x39).contains(byte) || (0x61...0x7A).contains(byte)
          || (0x41...0x5A).contains(byte) || byte == 0x2D
      }
  }
}
