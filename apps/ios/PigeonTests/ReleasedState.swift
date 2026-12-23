import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// What a released app left on a phone after chatting over a real relay. The
/// people are made up, and nothing else uses their keys.
struct ReleasedState: Decodable {
  let file: String
  let key: Data
  let seed: Data
  let bob: Data
  let carol: Data
  let mallory: Data
  let dave: Data
  let erin: Data
  let birds: Data
  let owls: Data
  let queuedID: String
  let myID: Data
  let safetyNumber: String
  private(set) var files: [String: Data]

  static func load(_ url: URL) throws -> ReleasedState {
    try JSONDecoder().decode(ReleasedState.self, from: Data(contentsOf: url))
  }

  /// The state version `version` left, from this bundle's fixtures.
  static func fixture(_ version: String) throws -> ReleasedState {
    let bundle = Bundle(for: EngineUpgradeTests.self)
    func url(_ kind: String) throws -> URL {
      try XCTUnwrap(bundle.url(forResource: "app-\(version)", withExtension: kind))
    }
    var state = try load(url("json"))
    state.files[state.file + ".core"] = try Data(contentsOf: url("core"))
    return state
  }

  /// Puts the files back where the released app kept them.
  func install() throws {
    wipeStoreFamily(try store(io: .live()))
    for (name, bytes) in files {
      let url = try directory().appendingPathComponent(name)
      try FileManager.default.createDirectory(
        at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
      try bytes.write(to: url)
    }
  }

  func store(io: EncryptedStoreIO) throws -> EncryptedStore {
    EncryptedStore(
      key: SymmetricKey(data: key), url: try directory().appendingPathComponent(file), io: io)
  }

  /// Every file and folder this state's app has on disk.
  func filesOnDisk() throws -> Set<String> {
    Set(
      try FileManager.default.contentsOfDirectory(atPath: try directory().path)
        .filter { $0.hasPrefix(file) })
  }

  private func directory() throws -> URL {
    try FileManager.default.url(
      for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
  }
}

/// Fails every write from the `kill`th on, as if the process had died there.
final class PowerCut {
  private var writes = 0
  private let kill: Int
  private let landing: Bool
  private(set) var happened = false

  /// `landing` says whether the last write reached the disk.
  init(at kill: Int, landing: Bool) {
    self.kill = kill
    self.landing = landing
  }

  var io: EncryptedStoreIO {
    EncryptedStoreIO(
      write: { data, target, options in
        try self.cut { try data.write(to: target, options: options) }
      },
      remove: { target in try self.cut { try FileManager.default.removeItem(at: target) } })
  }

  private func cut(_ change: () throws -> Void) throws {
    writes += 1
    if writes == kill, landing { try change() }
    guard writes < kill else {
      happened = true
      throw CocoaError(.fileWriteUnknown)
    }
    try change()
  }
}
