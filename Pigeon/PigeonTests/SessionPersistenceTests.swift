import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class SessionPersistenceTests: XCTestCase {
  private enum ExportFailure: Error {
    case injected
  }

  func testCorruptBulkStoreFailsInsteadOfStartingEmpty() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-corrupt-\(UUID().uuidString).store")
    defer { try? FileManager.default.removeItem(at: url) }
    try Data("not an encrypted store".utf8).write(to: url)
    let store = EncryptedStore(key: SymmetricKey(size: .bits256), url: url)

    XCTAssertThrowsError(try SessionPersistence().attach(store))
  }

  func testWrongKeyFailsInsteadOfReplacingStoredState() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-wrong-key-\(UUID().uuidString).store")
    defer { try? FileManager.default.removeItem(at: url) }
    let original = EncryptedStore(key: SymmetricKey(size: .bits256), url: url)
    XCTAssertTrue(original.save(PersistedState(myName: "Existing account")))

    XCTAssertThrowsError(
      try SessionPersistence().attach(
        EncryptedStore(key: SymmetricKey(size: .bits256), url: url)))
  }

  func testOlmEraContactIsDroppedAndCountedInsteadOfFailingTheLoad() throws {
    let store = freshStore()
    defer { wipeStoreFamily(store) }
    let peer = try makeCorePeer(seedByte: 90)
    let olmEra = try JSONDecoder().decode(
      PersistedContact.self, from: Data(#"{"name":"Olm peer","bundle":"AAEC"}"#.utf8))
    let current = PersistedContact(
      name: "PQ peer", contactCard: peer.card.card.encoded, relayURLs: [],
      verifiedInPerson: true)
    XCTAssertTrue(store.save(PersistedState(contacts: [olmEra, current], myName: "Alice")))

    let loaded = try SessionPersistence().attach(store)

    XCTAssertEqual(loaded.contacts.map(\.id), [peer.memberID])
    XCTAssertEqual(loaded.contacts.first?.displayName, "PQ peer")
    XCTAssertEqual(loaded.droppedLegacyContactCount, 1)
    XCTAssertEqual(loaded.myName, "Alice")
  }

  func testStoredContactCardThatNoLongerDecodesFailsTheLoad() throws {
    let store = freshStore()
    defer { wipeStoreFamily(store) }
    let damaged = PersistedContact(
      name: "Damaged", contactCard: Data([1, 2, 3]), relayURLs: [], verifiedInPerson: false)
    XCTAssertTrue(store.save(PersistedState(contacts: [damaged])))

    XCTAssertThrowsError(try SessionPersistence().attach(store))
  }

  func testAStoreSavedWithRetiredOlmFieldsStillLoadsAndDropsThemOnSave() throws {
    struct RetiredState: Encodable {
      let myName = "Alice"
      let olmAccountPickle = Data("account".utf8)
      let olmFallbackKey = Data(repeating: 3, count: 32)
    }
    let store = freshStore()
    defer { wipeStoreFamily(store) }
    XCTAssertTrue(store.save(RetiredState()))

    let loaded = try XCTUnwrap(store.load(PersistedState.self))
    XCTAssertEqual(loaded.myName, "Alice")

    let resaved = try XCTUnwrap(
      JSONSerialization.jsonObject(with: JSONEncoder().encode(loaded)) as? [String: Any])
    XCTAssertNil(resaved["olmAccountPickle"])
    XCTAssertNil(resaved["olmFallbackKey"])
  }

  func testAnOlderInstallOpensAndItsRetiredCryptoFileIsDeletedForGood() throws {
    struct OlderTransaction: Encodable {
      let bulk: PersistedState
      let crypto = ["olmAccountPickle": Data("account".utf8)]
    }
    let store = freshStore()
    defer { wipeStoreFamily(store) }
    let retired = store.companion(suffix: ".crypto")
    XCTAssertTrue(retired.save(["olmAccountPickle": Data("account".utf8)]))
    XCTAssertTrue(store.save(PersistedState(myName: "Before")))
    XCTAssertTrue(
      store.companion(suffix: ".transaction")
        .save(OlderTransaction(bulk: PersistedState(myName: "Alice"))))
    let persistence = SessionPersistence()

    XCTAssertEqual(
      try persistence.attach(store).myName, "Alice", "an interrupted older save is finished")
    XCTAssertTrue(persistence.save(snapshot(name: "Alice B")))

    XCTAssertNil(try retired.load([String: Data].self))
    XCTAssertEqual(try SessionPersistence().attach(store).myName, "Alice B")
  }

  func testBulkWriteFailureRecoversJournaledGeneration() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-transaction-\(UUID().uuidString).store")
    let key = SymmetricKey(size: .bits256)
    var failBulkWrite = false
    let io = EncryptedStoreIO(
      write: { data, destination, options in
        if failBulkWrite, destination == url { throw ExportFailure.injected }
        try data.write(to: destination, options: options)
      },
      remove: { try FileManager.default.removeItem(at: $0) })
    let faultingStore = EncryptedStore(key: key, url: url, io: io)
    defer { wipeStoreFamily(EncryptedStore(key: key, url: url)) }
    let persistence = SessionPersistence()
    _ = try persistence.attach(faultingStore)
    XCTAssertTrue(persistence.save(snapshot(name: "before")))

    failBulkWrite = true
    XCTAssertFalse(persistence.save(snapshot(name: "after")))
    failBulkWrite = false

    let recovered = try SessionPersistence().attach(EncryptedStore(key: key, url: url))
    XCTAssertEqual(recovered.myName, "after")
    XCTAssertNil(
      try EncryptedStore(key: key, url: url)
        .companion(suffix: ".transaction")
        .load(PersistedStateTransaction.self))
  }

  func testStoredContactWithoutVerificationKeyDecodesAsUnverified() throws {
    let stored = Data(#"{"name":"Early peer","contactCard":"AAEC"}"#.utf8)

    let contact = try JSONDecoder().decode(PersistedContact.self, from: stored)

    XCTAssertEqual(contact.name, "Early peer")
    XCTAssertFalse(contact.verifiedInPerson)
    XCTAssertEqual(contact.relayURLs, [])
  }

  private func snapshot(name: String) -> SessionPersistence.Snapshot {
    SessionPersistence.Snapshot(
      contacts: [], conversations: [:], ephemeralContactIDs: [],
      bluetoothChatIDs: [], myName: name)
  }
}
