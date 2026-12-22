import Foundation
import LocalAuthentication
import Security
import XCTest

@testable import Pigeon

/// A Keychain that refuses to hand over a gated item without the owner, and
/// can fail or crash at any write.
private final class GatedKeychain: KeychainClient {
  struct Item {
    var data: Data
    var gated: Bool
  }

  var items: [String: Item] = [:]
  var ownerRefuses = false
  var failingWrite: Int?
  private(set) var writes = 0

  private func account(_ query: [String: Any]) -> String {
    query[kSecAttrAccount as String] as? String ?? ""
  }

  private func write(_ change: () -> OSStatus) -> OSStatus {
    writes += 1
    return writes == failingWrite ? errSecNotAvailable : change()
  }

  func copyMatching(_ query: [String: Any]) -> (OSStatus, Data?) {
    guard let item = items[account(query)] else { return (errSecItemNotFound, nil) }
    if item.gated {
      let context = query[kSecUseAuthenticationContext as String] as? LAContext
      if context?.interactionNotAllowed != false { return (errSecInteractionNotAllowed, nil) }
      if ownerRefuses { return (errSecUserCanceled, nil) }
    }
    return (errSecSuccess, item.data)
  }

  func add(_ attributes: [String: Any]) -> OSStatus {
    write {
      let name = account(attributes)
      guard items[name] == nil, let data = attributes[kSecValueData as String] as? Data else {
        return errSecDuplicateItem
      }
      items[name] = Item(data: data, gated: attributes[kSecAttrAccessControl as String] != nil)
      return errSecSuccess
    }
  }

  func update(_ query: [String: Any], attributes: [String: Any]) -> OSStatus {
    write {
      guard items[account(query)] != nil else { return errSecItemNotFound }
      if let data = attributes[kSecValueData as String] as? Data {
        items[account(query)]?.data = data
      }
      return errSecSuccess
    }
  }

  func delete(_ query: [String: Any]) -> OSStatus {
    write { items.removeValue(forKey: account(query)) == nil ? errSecItemNotFound : errSecSuccess }
  }
}

final class VaultKeychainTests: XCTestCase {
  private let key = Data(repeating: 7, count: 32)
  private let store = GatedKeychain()
  private var hasPasscode = false

  private var keychain: VaultKeychain {
    VaultKeychain(client: store) { [self] in hasPasscode }
  }

  private var onlyItem: GatedKeychain.Item? {
    store.items.count == 1 ? store.items[VaultKeychain.account] : nil
  }

  func testAKeyMadeWithoutAPasscodeIsGatedOnTheFirstUnlockAfterOneIsSet() throws {
    let made = try keychain.create()
    XCTAssertEqual(try keychain.load(reason: ""), made)
    XCTAssertEqual(onlyItem?.gated, false)

    hasPasscode = true

    XCTAssertEqual(try keychain.load(reason: ""), made)
    XCTAssertEqual(onlyItem?.gated, true)
    XCTAssertEqual(try keychain.load(reason: ""), made, "the gated key still opens the vault")
  }

  func testAnOwnerWhoRefusesStaysLockedOutAndLosesNothing() throws {
    let made = try keychain.create()
    hasPasscode = true
    store.ownerRefuses = true

    XCTAssertThrowsError(try keychain.load(reason: "")) { error in
      guard case VaultError.authenticationFailed = error else {
        return XCTFail("unexpected \(error)")
      }
    }

    store.ownerRefuses = false
    XCTAssertEqual(try keychain.load(reason: ""), made)
    XCTAssertEqual(onlyItem?.gated, true)
  }

  func testNoFailedKeychainWriteLosesTheKey() throws {
    for failing in 1...8 {
      store.items = [VaultKeychain.account: .init(data: key, gated: false)]
      hasPasscode = true
      store.failingWrite = store.writes + failing

      XCTAssertEqual(try keychain.load(reason: ""), key, "write \(failing) fails")

      store.failingWrite = nil
      XCTAssertEqual(try keychain.load(reason: ""), key, "after write \(failing) failed")
      XCTAssertEqual(try keychain.load(reason: ""), key)
      XCTAssertEqual(onlyItem?.gated, true, "a later unlock finishes the move")
    }
  }

  func testAKeyLeftOnlyInItsStagedCopyByACrashIsRecovered() throws {
    store.items = [VaultKeychain.stagedAccount: .init(data: key, gated: true)]
    hasPasscode = true

    XCTAssertEqual(try keychain.load(reason: ""), key)
    XCTAssertEqual(onlyItem?.data, key)
  }

  func testACleanSlateLeavesNoCopyOfTheOldKey() throws {
    let replacement = Data(repeating: 9, count: 32)
    hasPasscode = true
    for leftover in [VaultKeychain.account, VaultKeychain.stagedAccount] {
      store.items = [VaultKeychain.stagedAccount: .init(data: key, gated: true)]
      store.items[leftover] = .init(data: key, gated: true)

      try keychain.replace(with: replacement, reason: "")

      XCTAssertEqual(onlyItem?.data, replacement)
      XCTAssertEqual(try keychain.load(reason: ""), replacement)
    }
  }

  func testNoStoredKeyIsReportedAsMissing() throws {
    XCTAssertNil(try keychain.load(reason: ""))
  }
}
