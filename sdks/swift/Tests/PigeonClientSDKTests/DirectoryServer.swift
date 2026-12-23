// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CryptoKit
import Foundation
import PigeonClientSDK

/// A host's server as the signed-in user's app sees it.
protocol AccountServer: Sendable {
  func putCard(_ card: Data, account: String) async throws
  func deviceList(of account: String) async throws -> Data
}

/// Lists each account's devices and signs the lists. It checks nothing: the
/// samples for a real server are in `proto/directory/go` and
/// `sdks/python/tests/directory_server.py`.
actor DirectoryServer: AccountServer {
  static let name = "Example Accounts"

  struct Device {
    let memberId: Data
    let card: Data
    let addedVersion: UInt64
  }

  private struct Account {
    var version: UInt64 = 0
    var devices: [Device] = []
    var signed = Data()
  }

  nonisolated let key: MLDSA65.PrivateKey
  private var accounts: [String: Account] = [:]

  init() throws {
    key = try MLDSA65.PrivateKey()
  }

  nonisolated var pinned: PinnedDirectory {
    PinnedDirectory(name: Self.name, keys: [key.publicKey.rawRepresentation])
  }

  func putCard(_ card: Data, account: String) throws {
    guard let memberId = Self.memberId(in: card) else { throw CocoaError(.coderInvalidValue) }
    var stored = accounts[account] ?? Account()
    guard !stored.devices.contains(where: { $0.memberId == memberId }) else { return }
    let added = Device(memberId: memberId, card: card, addedVersion: stored.version + 1)
    stored.devices.append(added)
    try publish(stored, as: account)
  }

  func drop(_ memberId: String, account: String) throws {
    guard var stored = accounts[account] else { return }
    stored.devices.removeAll { $0.memberId.hex == memberId }
    try publish(stored, as: account)
  }

  func deviceList(of account: String) throws -> Data {
    guard let signed = accounts[account]?.signed else { throw CocoaError(.fileNoSuchFile) }
    return signed
  }

  private func publish(_ changed: Account, as account: String) throws {
    var next = changed
    next.version += 1
    next.devices.sort { $0.memberId.lexicographicallyPrecedes($1.memberId) }
    next.signed = try Self.sign(
      account: account, version: next.version, devices: next.devices, with: key)
    accounts[account] = next
  }

  /// A `SignedDeviceList` of `pigeon/wire/v1/person.proto`.
  static func sign(
    account: String, version: UInt64, devices: [Device], with key: MLDSA65.PrivateKey
  ) throws -> Data {
    let name = field(1, Data(DirectoryServer.name.utf8)) + field(2, Data(account.utf8))
    var body = field(1, name) + field(2, version) + field(3, UInt64(1_700_000_000_000))
    for device in devices {
      body += field(4, field(1, device.card) + field(2, device.addedVersion))
    }
    let signature = try key.signature(for: Data("pigeon.device-list.v1".utf8) + body)
    return field(1, body) + field(2, signature)
  }

  /// Field 8 of `ContactCard` in `pigeon/wire/v1/identity.proto`.
  private static func memberId(in card: Data) -> Data? {
    var rest = card[...]
    while let tag = readVarint(&rest), let value = readVarint(&rest) {
      guard tag & 7 == 2 else { continue }
      let bytes = rest.prefix(Int(value))
      guard tag >> 3 != 8 else { return Data(bytes) }
      rest = rest.dropFirst(bytes.count)
    }
    return nil
  }

  private static func readVarint(_ rest: inout Data) -> UInt64? {
    var value: UInt64 = 0
    var shift: UInt64 = 0
    while let byte = rest.popFirst() {
      value |= UInt64(byte & 0x7f) << shift
      if byte < 0x80 { return value }
      shift += 7
    }
    return nil
  }

  private static func field(_ number: UInt64, _ value: UInt64) -> Data {
    varint(number << 3) + varint(value)
  }

  private static func field(_ number: UInt64, _ value: Data) -> Data {
    varint(number << 3 | 2) + varint(UInt64(value.count)) + value
  }

  private static func varint(_ value: UInt64) -> Data {
    var (bytes, rest) = (Data(), value)
    while rest >= 0x80 {
      bytes.append(UInt8(rest & 0x7f) | 0x80)
      rest >>= 7
    }
    bytes.append(UInt8(rest))
    return bytes
  }
}

extension Data {
  fileprivate var hex: String { map { String(format: "%02x", $0) }.joined() }
}
