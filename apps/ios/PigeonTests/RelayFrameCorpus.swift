import Foundation
import XCTest

@testable import Pigeon

/// The golden relay frames in `proto/relay/`, read from the repository. The
/// relay and the Rust client test against the same files.
enum RelayFrameCorpus {
  static let requestID = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff"
  static let envelopeID = "0123456789abcdef0123456789abcdef"
  static let ciphertext = Data([1, 2, 3])
  static let pushToken = Data(repeating: 0xa1, count: 32).hexEncoded
  static let nonce = Data(repeating: 0x09, count: 32)

  private static let directory = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .deletingLastPathComponent()
    .appendingPathComponent("proto/relay")

  static func names(_ protocolName: String) throws -> Set<String> {
    let files = try FileManager.default.contentsOfDirectory(
      at: directory.appendingPathComponent(protocolName), includingPropertiesForKeys: nil)
    let frames = files.filter { $0.pathExtension == "json" }
    return Set(frames.map { $0.deletingPathExtension().lastPathComponent })
  }

  static func data(_ protocolName: String, _ name: String) throws -> Data {
    try Data(
      contentsOf: directory.appendingPathComponent(protocolName)
        .appendingPathComponent("\(name).json"))
  }

  static func object(_ protocolName: String, _ name: String) throws -> NSDictionary {
    try XCTUnwrap(
      JSONSerialization.jsonObject(with: data(protocolName, name)) as? NSDictionary, name)
  }

  static func dictionary(_ protocolName: String, _ name: String) throws -> [String: Any] {
    try XCTUnwrap(object(protocolName, name) as? [String: Any], name)
  }

  static func object(encoded frame: Data) throws -> NSDictionary {
    try XCTUnwrap(JSONSerialization.jsonObject(with: frame) as? NSDictionary)
  }

  static func object(frame: [String: Any]) throws -> NSDictionary {
    try object(encoded: JSONSerialization.data(withJSONObject: frame))
  }
}
